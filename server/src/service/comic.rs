//! 漫画章节图片加载用例。
//!
//! SPA 的 `/api/comic/chapter` 与 `/k` 的漫画阅读页曾各写一份「打开馆藏漫画
//! 目录 -> 按 URL/序号定位章节 -> 生成本地图片 URL 与尺寸」。这里统一为
//! [`load_local_chapter`]，调用方只负责渲染字段（SPA 的 `slices`、`/k` 的页表）。

use crate::entities::BookImage;
use crate::error::{AppError, AppResult};
use crate::library_store::comic;
use crate::state::AppState;

/// 馆藏漫画目录里解析出的章节。
pub struct LocalComicChapter {
    /// 对外章节引用：优先使用边车里的 URL，缺失时用本地合成 URL。
    pub chapter_url: String,
    pub chapter_title: String,
    /// 1 起。
    pub chapter_index: i64,
    pub chapter_count: i64,
    pub images: Vec<BookImage>,
}

/// 打开馆藏漫画目录并按 URL/序号定位章节。
///
/// 返回 `Ok(None)` 表示目录不存在、章节不在目录里或页表尚未缓存，
/// 调用方继续按书源回源；分卷标题返回 `BadRequest`，避免把它当正文抓取。
pub async fn load_local_chapter(
    state: &AppState,
    book_url: &str,
    chapter_url: Option<&str>,
    index: Option<i64>,
) -> AppResult<Option<LocalComicChapter>> {
    let opened = match state.store().open_comic(book_url).await {
        Ok(Some(v)) => v,
        Ok(None) => return Ok(None),
        Err(err) => {
            tracing::warn!(book_url, error = %err, "open comic dir failed; falling back");
            return Ok(None);
        }
    };
    let chapter_url = chapter_url.map(str::trim).filter(|s| !s.is_empty());
    let pos = match chapter_url {
        Some(cu) => {
            if cu.starts_with("volume:") {
                return Err(AppError::BadRequest(
                    "该条为分卷标题，请从目录选择章节".into(),
                ));
            }
            let Some(pos) = opened.meta.chapters.iter().position(|c| {
                c.url.as_deref().map(str::trim) == Some(cu)
                    || crate::ebook_source::local_chapter_id(book_url, cu)
                        .map(|id| id == c.id)
                        .unwrap_or(false)
            }) else {
                return Ok(None);
            };
            pos
        }
        None => {
            let idx = index.unwrap_or(1).max(1) - 1;
            let Ok(idx) = usize::try_from(idx) else {
                return Ok(None);
            };
            if idx >= opened.meta.chapters.len() {
                return Ok(None);
            }
            idx
        }
    };
    let chapter = &opened.meta.chapters[pos];
    if chapter.is_volume {
        return Err(AppError::BadRequest(
            "该序号是分卷标题，请从目录选择章节".into(),
        ));
    }
    // 本地页表为空 = 这一章还没缓存到目录：回源，而不是返回空图片列表。
    if chapter.pages.is_empty() {
        return Ok(None);
    }

    let book_id = crate::library_store::Store::book_id(book_url);
    let mut images = Vec::with_capacity(chapter.pages.len());
    for (i, page) in chapter.pages.iter().enumerate() {
        let mut width = page.width.filter(|v| *v > 0);
        let mut height = page.height.filter(|v| *v > 0);
        // 边车缺尺寸时只读本地图片头补齐，切片预判与 KPW3 一屏一页都依赖它。
        if width.is_none() || height.is_none() {
            if let Some((w, h)) = comic::page_dims_async(opened.dir.join(&page.href)).await {
                width = Some(w);
                height = Some(h);
            }
        }
        images.push(BookImage {
            index: i as i64 + 1,
            url: comic::local_image_url_v(&book_id, &page.href, opened.meta.revision),
            width,
            height,
            bytes: page.bytes,
            priority: Some(if i < 3 { "high" } else { "normal" }.into()),
        });
    }

    let chapter_ref = chapter
        .url
        .clone()
        .unwrap_or_else(|| crate::ebook_source::local_chapter_url(book_url, &chapter.id));
    Ok(Some(LocalComicChapter {
        chapter_url: chapter_ref,
        chapter_title: chapter.title.clone(),
        chapter_index: pos as i64 + 1,
        chapter_count: opened.meta.chapters.len() as i64,
        images,
    }))
}
