//! 正文入库：空章判定、文本落盘与内嵌插图本地化。
//!
//! 原先这些函数放在 `routes/books_store.rs`，后台 worker 只能通过
//! `crate::routes::books::*` 反向引用。抽到 service 后，HTTP 路由与 worker
//! 共用同一份入库逻辑，且不再依赖路由模块。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use sqlx::SqlitePool;

use crate::entities::{BookContent, BookImage, BookSource};
use crate::library_store::{self, ImageItem, Store};

/// 解析缓存的图片章节 JSON。兼容旧格式（纯数组）与带 `truncated` 的对象。
pub fn decode_cached_images(raw: Option<&str>) -> (Vec<BookImage>, bool) {
    let Some(raw) = raw else {
        return (Vec::new(), false);
    };
    if let Ok(v) = serde_json::from_str::<crate::web_book::ChapterImages>(raw) {
        return (v.images, v.truncated);
    }
    if let Ok(list) = serde_json::from_str::<Vec<BookImage>>(raw) {
        return (list, false);
    }
    (Vec::new(), false)
}

/// 判定抓取结果是否为空：文本章节按渲染结果判断（去掉标签/`&nbsp;` 后无可见字符）；
/// 图片章节 images 列表为空。空结果不缓存，避免把源站临时占位固化下来。
pub fn content_is_empty(c: &BookContent) -> bool {
    if c.content_type.trim() == "image" {
        decode_cached_images(c.images_json.as_deref()).0.is_empty()
    } else {
        let html = c.content.as_deref().unwrap_or("");
        // 只有插图的章节也是有效内容：`text_is_blank` 只数可见字符，会把 <img> 当成空。
        text_is_blank(html)
            && !library_store::write::markup_to_blocks(html)
                .iter()
                .any(boranlib_ebook::html::Block::is_image)
    }
}

/// 文本正文是否没有可见字符：`<p>正文</p>` 不算空，`<div class="text">   </div>`
/// （`@textNodes` 为空时回退 `@html` 的产物）算空。
pub fn text_is_blank(s: &str) -> bool {
    let mut visible = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => visible.push(ch),
            _ => {}
        }
    }
    visible.replace("&nbsp;", " ").trim().is_empty()
}

/// 把抓到的文本正文写进书目录，并增量维护缓存统计。
///
/// 书目录是正文的唯一副本：返回 `true` 表示目录已持有这一章；`false` 表示
/// 目录里还没有这本书/这一章（TOC 未同步或正文为空），本次只返回抓取结果、
/// 不落盘也不写数据库。
pub async fn save_text_prefer_dir(
    store: &Store,
    lib: &SqlitePool,
    c: &BookContent,
    source: Option<&BookSource>,
) -> anyhow::Result<bool> {
    if c.content_type.trim() == "image" {
        return Ok(false);
    }
    let book_url = c.book_url.trim();
    if book_url.is_empty() || c.url.trim().is_empty() {
        return Ok(false);
    }
    let mut blocks = library_store::write::markup_to_blocks(c.content.as_deref().unwrap_or(""));
    // 插图原图写入书目录，并把块里的远程地址改成本地相对路径。
    let images = match (source, store.find(book_url)) {
        (Some(src), Some((_, dir))) => ingest_images(src, &dir, &c.url, &mut blocks).await,
        _ => Vec::new(),
    };
    // 新馆藏严格本地：只要还有图片指向书源，整章失败、不落盘，交给任务重试。
    if crate::library::is_local_only(lib, book_url).await {
        let remote = remote_image_count(&blocks);
        if remote > 0 {
            anyhow::bail!("本章有 {remote} 张插图未能本地化");
        }
    }
    match library_store::write::save_text_chapter_tracked(store, book_url, &c.url, &blocks, &images)
        .await
    {
        Ok(Some(write)) => {
            if let Err(e) = library_store::usage::note_text_chapter(
                lib,
                book_url,
                write.was_cached,
                write.size_delta,
            )
            .await
            {
                tracing::warn!(
                    book = %book_url,
                    url = %c.url,
                    error = %e,
                    "update cached chapter stats failed"
                );
            }
            crate::cache_metrics::record_save();
            Ok(true)
        }
        Ok(None) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// 统计正文块里仍指向远端的图片。严格本地模式下 > 0 就整章失败。
fn remote_image_count(blocks: &[boranlib_ebook::html::Block]) -> usize {
    use boranlib_ebook::html::Block;
    blocks
        .iter()
        .filter(|block| match block {
            Block::Image { src, .. } => {
                let src = src.trim();
                // 只算真正的在线地址：`data:` 是内嵌图片，离线可读，不算远程。
                src.starts_with("http://") || src.starts_with("https://") || src.starts_with("//")
            }
            _ => false,
        })
        .count()
}

/// 单章最多落盘的插图数；超出部分仍保留远程地址，由图片代理按需读取。
const MAX_CHAPTER_IMAGES: usize = 30;
/// 单章插图原图总字节上限；超出部分不落盘。
const MAX_CHAPTER_IMAGE_BYTES: u64 = 64 * 1024 * 1024;
/// 单张插图原图上限，与图片代理的回源上限一致。
const MAX_INLINE_IMAGE_BYTES: usize = 8 * 1024 * 1024;

/// 把相对图片地址按章节 URL 归并为 http(s) 绝对地址。
fn abs_image_url(raw: &str, base: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let url = url::Url::parse(raw)
        .or_else(|_| url::Url::parse(base)?.join(raw))
        .ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

/// 下载正文插图原图到 `OEBPS/images/`，按内容哈希去重，并改写块里的地址。
///
/// 收常见位图（JPEG / PNG / WebP / GIF）；失败、超限或格式不支持的图保留远程地址，
/// 不阻塞正文落盘。PNG 必须收：不少书源插图就是 PNG，漏掉后入馆只读本地会加载失败。
async fn ingest_images(
    source: &BookSource,
    dir: &Path,
    chapter_url: &str,
    blocks: &mut [boranlib_ebook::html::Block],
) -> Vec<ImageItem> {
    use boranlib_ebook::html::Block;
    use futures::StreamExt;
    use sha2::{Digest, Sha256};

    let mut urls: Vec<String> = Vec::new();
    for block in blocks.iter() {
        if let Block::Image { src, .. } = block {
            if let Some(url) = abs_image_url(src, chapter_url) {
                if !urls.contains(&url) {
                    urls.push(url);
                }
            }
        }
    }
    urls.truncate(MAX_CHAPTER_IMAGES);
    if urls.is_empty() {
        return Vec::new();
    }

    let images_dir = dir.join("OEBPS").join("images");
    if let Err(e) = tokio::fs::create_dir_all(&images_dir).await {
        tracing::warn!(error = %e, "create inline image dir failed");
        return Vec::new();
    }

    let fetched: Vec<(String, Vec<u8>, &'static str, &'static str, String)> =
        futures::stream::iter(urls)
            .map(|url| {
                let source = source.clone();
                let chapter_url = chapter_url.to_string();
                async move {
                    let img = match crate::image_fetch::default_image_fetcher()
                        .fetch(&source, &url, Some(&chapter_url), MAX_INLINE_IMAGE_BYTES)
                        .await
                    {
                        Ok(v) => v,
                        Err(e) => {
                            tracing::warn!(%url, error = %e, "download inline image failed");
                            return None;
                        }
                    };
                    let (ext, mime) = match image::guess_format(&img.data) {
                        Ok(image::ImageFormat::Jpeg) => ("jpg", "image/jpeg"),
                        Ok(image::ImageFormat::Png) => ("png", "image/png"),
                        Ok(image::ImageFormat::WebP) => ("webp", "image/webp"),
                        Ok(image::ImageFormat::Gif) => ("gif", "image/gif"),
                        _ => {
                            tracing::warn!(%url, "skip inline image: unsupported format");
                            return None;
                        }
                    };
                    let mut hasher = Sha256::new();
                    hasher.update(&img.data);
                    let hash = format!("{:x}", hasher.finalize());
                    Some((url, img.data, ext, mime, hash))
                }
            })
            // 保持章节里的图片顺序，预算裁剪才有确定结果。
            .buffered(4)
            .filter_map(|v| async move { v })
            .collect()
            .await;

    // 先按预算筛，再写盘：被预算裁掉的图不会在目录里留下孤儿文件。
    let mut total = 0u64;
    let mut kept = Vec::new();
    for entry in fetched {
        let size = entry.1.len() as u64;
        if total + size > MAX_CHAPTER_IMAGE_BYTES {
            tracing::warn!(url = %entry.0, "skip inline image: chapter image budget exceeded");
            continue;
        }
        total += size;
        kept.push(entry);
    }

    let mut written: Vec<(String, ImageItem)> = Vec::new();
    let mut seen = HashSet::new();
    for (url, data, ext, mime, hash) in kept {
        let path = images_dir.join(format!("{hash}.{ext}"));
        if !path.is_file() {
            if let Err(e) = library_store::atomic_write(&path, &data).await {
                tracing::warn!(%url, error = %e, "write inline image failed");
                continue;
            }
        }
        let item = ImageItem {
            id: format!("img-{}", &hash[..16]),
            href: format!("images/{hash}.{ext}"),
            media_type: mime.to_string(),
        };
        if seen.insert(item.href.clone()) {
            written.push((url, item));
        } else {
            // 同一张图被多个地址引用：只登记一次 manifest，但每个地址都要改写。
            if let Some((_, first)) = written.iter().find(|(_, x)| x.href == item.href) {
                written.push((url, first.clone()));
            }
        }
    }
    if written.is_empty() {
        return Vec::new();
    }

    let map: HashMap<String, String> = written
        .iter()
        .map(|(url, item)| (url.clone(), format!("../{}", item.href)))
        .collect();
    for block in blocks.iter_mut() {
        if let Block::Image { src, .. } = block {
            if let Some(url) = abs_image_url(src, chapter_url) {
                if let Some(href) = map.get(&url) {
                    *src = href.clone();
                }
            }
        }
    }
    written.into_iter().map(|(_, item)| item).collect()
}
