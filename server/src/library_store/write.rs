//! 写路径：把抓取结果直接写进「目录即书」的书目录。
//!
//! 纪律与 [`super`] 保持一致：
//! - 先写章节/图片文件，再 `nav.xhtml`，最后 `content.opf`；
//! - 同一本书的写入串行化（[`lock_book`]）；
//! - 写目录失败只记日志，旧 `library.db` 仍是兜底，读路径不会因此打不开书。
//!
//! 目录是权威：同步目录时**保留已有章节 id/href**（按章节 URL 匹配），
//! 新章节分配新序号，删除的章节只从 spine 移除，文件名永不复用。

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;

use sqlx::SqlitePool;

use super::comic::{self, ComicChapter, ComicMeta, ComicPage};
use super::read::{body_blocks, read_chapter_file};
use super::{lock_book, text_blocks, ChapterItem, ImageItem, OpfMeta, Store, Tier};
use crate::entities::{BookChapter, BookSource};
use boranlib_ebook::html::{table_to_text, to_blocks, Block};

/// 旧正文 HTML → 语义块。标题保留层级，图片保留图片块；空文本块丢弃。
pub fn markup_to_blocks(html: &str) -> Vec<Block> {
    to_blocks(html)
        .into_iter()
        .filter(Block::has_content)
        .collect()
}

/// 旧正文 HTML → 段落。标题块也并入段落（章节标题由 OPF 单独保存，避免重复）。
/// 会丢弃图片块；写盘路径应改用 [`markup_to_blocks`]。
pub fn markup_to_paragraphs(html: &str) -> Vec<String> {
    markup_to_blocks(html)
        .into_iter()
        .flat_map(|block| match block {
            Block::Paragraph(text) | Block::Heading(_, text) | Block::Code(text) => vec![text],
            Block::List(items) => items.into_iter().map(|i| i.text).collect(),
            Block::Table(table) => vec![table_to_text(&table)],
            Block::Math { text, .. } => vec![text],
            Block::Divider => Vec::new(),
            Block::Image { .. } => Vec::new(),
        })
        .filter(|text| !text.trim().is_empty())
        .collect()
}

fn blocks_of(xhtml: &str, title: &str) -> Vec<Block> {
    body_blocks(xhtml, title)
        .into_iter()
        .filter(Block::has_content)
        .collect()
}

/// 一本书在数据库里的元数据投影：建目录时用它初始化 OPF / `oread.json`。
#[derive(Debug, Clone)]
pub struct TocSeed {
    pub tier: Tier,
    pub is_comic: bool,
    pub opf: OpfMeta,
    pub comic: ComicMeta,
}

/// 从馆藏状态 + 已有书目录组装目录种子。书不存在时返回 `None`。
///
/// 元数据只来自书目录（`content.opf` / `oread.json`）；`library_books` 只提供
/// 层与书源类型这两个状态字段。目录还没建立时使用统一占位书名，绝不把 URL 当书名。
pub async fn seed_for(
    pool: &SqlitePool,
    store: &Store,
    book_url: &str,
) -> anyhow::Result<Option<TocSeed>> {
    let row: Option<(String, i64)> =
        sqlx::query_as("SELECT tier, book_source_type FROM library_books WHERE book_url = ?1")
            .bind(book_url)
            .fetch_optional(pool)
            .await?;
    let Some((tier, source_type)) = row else {
        return Ok(None);
    };
    let file = super::meta::read(store, book_url).await?;
    let is_comic = file
        .as_ref()
        .map(|f| f.kind == "comic")
        .unwrap_or(source_type == 2);
    let title = file
        .as_ref()
        .and_then(|f| f.real_title())
        .map(str::to_string)
        .unwrap_or_else(|| super::meta::UNTITLED.to_string());
    let language = file
        .as_ref()
        .and_then(|f| f.language.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| super::opf::DEFAULT_LANGUAGE.to_string());
    let tier = if tier == "collection" {
        Tier::Collection
    } else {
        Tier::Temp
    };

    let mut opf = OpfMeta::new(book_url, &title);
    opf.language = language.clone();
    let mut comic_meta = ComicMeta::new(book_url, &title);
    comic_meta.language = Some(language);
    if let Some(file) = &file {
        opf.author = file.author.clone();
        opf.publisher = file.publisher.clone();
        opf.pubdate = file.pubdate.clone();
        opf.description = file.intro.clone();
        opf.series = file.series.clone();
        opf.series_index = file.series_index;
        opf.subjects = file.subjects.clone();
        opf.isbn = file.isbn.clone();

        comic_meta.author = file.author.clone();
        comic_meta.publisher = file.publisher.clone();
        comic_meta.pubdate = file.pubdate.clone();
        comic_meta.description = file.intro.clone();
        comic_meta.series = file.series.clone();
        comic_meta.series_index = file.series_index;
        comic_meta.subjects = file.subjects.clone();
        comic_meta.isbn = file.isbn.clone();
    }

    Ok(Some(TocSeed {
        tier,
        is_comic,
        opf,
        comic: comic_meta,
    }))
}

/// 目录同步入口：按书源类型写 OPF（文字书）或 `oread.json`（漫画）。
pub async fn sync_toc(
    pool: &SqlitePool,
    store: &Store,
    book_url: &str,
    chapters: &[BookChapter],
) -> anyhow::Result<()> {
    let Some(seed) = seed_for(pool, store, book_url).await? else {
        return Ok(());
    };
    if seed.is_comic {
        sync_comic_toc(store, &seed, chapters).await?;
    } else {
        sync_text_toc(store, &seed, chapters).await?;
    }
    Ok(())
}

/// 封面原图上限：与正文插图一致，避免把超大图塞进 EPUB。
const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;

/// 把书源封面抓进目录，供 EPUB 导出与离线阅读使用。
///
/// 只在 OPF 还没有封面时执行：管理员换过的封面是权威，不能被书源覆盖。
/// 只收 JPEG / WebP；失败只返回错误，由调用方记日志，不影响目录同步。
pub async fn ingest_cover(
    store: &Store,
    book_url: &str,
    cover_url: Option<&str>,
    source: &BookSource,
) -> anyhow::Result<bool> {
    let Some(raw) = cover_url.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(false);
    };
    // 书源常给相对路径（`/uploads/x.jpg`、`//cdn/x.jpg`）：以书源地址为基准补齐，
    // 补不出 http(s) 就跳过，避免把 `/uploads/...` 当成绝对 URL 解析失败。
    let parsed = match url::Url::parse(raw) {
        Ok(u) => u,
        Err(_) => {
            let base = url::Url::parse(&source.book_source_url)
                .or_else(|_| url::Url::parse(book_url));
            match base.and_then(|b| b.join(raw)) {
                Ok(u) => u,
                Err(_) => return Ok(false),
            }
        }
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return Ok(false);
    }

    // 漫画目录优先：`oread.json` 的 cover 指向根目录图片，不走 EPUB 的 OPF。
    if store.open_comic(book_url).await?.is_some() {
        let img = crate::image_fetch::default_image_fetcher()
            .fetch(source, parsed.as_str(), Some(book_url), MAX_COVER_BYTES)
            .await?;
        let ext = match cover_format(&img.data) {
            Ok((ext, _)) => ext,
            Err(e) => {
                // 格式不受墨水屏链路支持时重试也没用：用第一页兜底，任务继续完成。
                tracing::warn!(book = %book_url, error = %e, "comic cover not JPEG/WebP; use first page");
                fallback_first_page_cover(store, book_url).await;
                return Ok(true);
            }
        };
        // 下载完成后再进写锁并重读：章节任务可能刚写过页表，不能用旧快照。
        let _guard = lock_book(book_url).await;
        let Some(opened) = store.open_comic(book_url).await? else {
            return Ok(false);
        };
        if let Some(cover) = opened.meta.cover.as_deref() {
            if super::safe_join(&opened.dir, cover)
                .map(|path| path.is_file())
                .unwrap_or(false)
            {
                return Ok(false);
            }
        }
        // 书源封面常常就是第一页：内容相同就直接复用那一页，不再多存一份。
        let mut matched = None;
        for page in opened.meta.chapters.iter().flat_map(|c| c.pages.iter()) {
            let Ok(path) = super::safe_join(&opened.dir, &page.href) else {
                continue;
            };
            if tokio::fs::read(&path).await.ok().as_deref() == Some(img.data.as_slice()) {
                matched = Some(page.href.clone());
                break;
            }
        }
        let href = match matched {
            Some(href) => href,
            None => {
                let href = format!("{}001.{ext}", comic::COVER_PREFIX);
                super::atomic_write(&opened.dir.join(&href), &img.data).await?;
                href
            }
        };
        let mut meta = opened.meta;
        meta.cover = Some(href);
        meta.bump();
        comic::write_meta(&opened.dir, &meta).await?;
        comic::write_comic_info(&opened.dir, &meta).await?;
        super::index::sync_book(store, book_url).await;
        return Ok(true);
    }

    let Some(opened) = store.open_book(book_url).await? else {
        return Ok(false);
    };
    if opened.meta.cover.is_some() {
        return Ok(false);
    }
    let img = crate::image_fetch::default_image_fetcher()
        .fetch(source, parsed.as_str(), Some(book_url), MAX_COVER_BYTES)
        .await?;
    if let Err(e) = cover_format(&img.data) {
        // 文字书封面格式不支持：跳过而不是让整本下载永远 partial。
        tracing::warn!(book = %book_url, error = %e, "text cover not JPEG/WebP; skipped");
        return Ok(false);
    }
    super::edit::replace_cover(store, book_url, opened.meta.revision, &img.mime, &img.data)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(true)
}

/// 封面格式不受支持时，用第一卷第一页当封面（已在本地的 JPEG/WebP）。
async fn fallback_first_page_cover(store: &Store, book_url: &str) {
    let _guard = lock_book(book_url).await;
    let Ok(Some(opened)) = store.open_comic(book_url).await else {
        return;
    };
    if opened.meta.cover.is_some() {
        return;
    }
    let Some(first) = opened
        .meta
        .chapters
        .iter()
        .find_map(|c| c.pages.first().cloned())
    else {
        return;
    };
    let mut meta = opened.meta;
    meta.cover = Some(first.href);
    meta.bump();
    if comic::write_meta(&opened.dir, &meta).await.is_ok() {
        let _ = comic::write_comic_info(&opened.dir, &meta).await;
        super::index::sync_book(store, book_url).await;
    }
}

/// 封面格式白名单：墨水屏链路只解码 JPEG/WebP，其他格式直接拒绝。
fn cover_format(data: &[u8]) -> anyhow::Result<(&'static str, &'static str)> {
    match image::guess_format(data) {
        Ok(image::ImageFormat::Jpeg) => Ok(("jpg", "image/jpeg")),
        Ok(image::ImageFormat::WebP) => Ok(("webp", "image/webp")),
        _ => anyhow::bail!("封面不是 JPEG/WebP，跳过入目录"),
    }
}

fn chapter_id(is_volume: bool, seq: u32) -> String {
    format!("{}{:04}", if is_volume { "vol-" } else { "ch-" }, seq)
}

/// 只补空字段：OPF 是权威，DB 只负责把书源刚提供的元数据带进来。
fn fill_text_meta(meta: &mut OpfMeta, seed: &OpfMeta) {
    // 目录只建了骨架时 title 还是 URL（`save_chapters` 先插了空书目行），
    // 拿到真实书名后应该补上。
    if meta.title.trim().is_empty() || meta.title == meta.book_url {
        meta.title = seed.title.clone();
    }
    if meta
        .author
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.author = seed.author.clone();
    }
    if meta
        .publisher
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.publisher = seed.publisher.clone();
    }
    if meta
        .pubdate
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.pubdate = seed.pubdate.clone();
    }
    if meta
        .description
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.description = seed.description.clone();
    }
    if meta
        .series
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.series = seed.series.clone();
        meta.series_index = seed.series_index;
    }
    if meta.isbn.as_deref().map(str::trim).unwrap_or("").is_empty() {
        meta.isbn = seed.isbn.clone();
    }
    if meta.subjects.is_empty() {
        meta.subjects = seed.subjects.clone();
    }
}

/// 章节文件名/ID 里的序号：`ch-0007`、`vol-0012`、`ch-0007-qi-dian.xhtml` 都取数字段。
fn id_seq(name: &str) -> Option<u32> {
    let rest = name
        .strip_prefix("ch-")
        .or_else(|| name.strip_prefix("vol-"))?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 4 {
        digits.parse().ok()
    } else {
        None
    }
}

/// 扫描目录里已经存在的章节文件，返回下一个可用序号。
///
/// 只看 spine 不够：被移出目录的章节文件仍留在磁盘上（文件名永不复用），
/// 新章必须跳过这些序号，否则会覆盖旧文件、打断阅读进度。
async fn next_seq_in_dir(dir: &Path, comic_layout: bool) -> io::Result<u32> {
    let mut max = 0u32;
    let mut rd = match tokio::fs::read_dir(dir).await {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(1),
        Err(e) => return Err(e),
    };
    while let Some(entry) = rd.next_entry().await? {
        let name = entry.file_name().to_string_lossy().into_owned();
        let seq = if comic_layout {
            // CBZ 扁平页名 `0001-001.jpg`：前 4+ 位是章节序号。
            name.split_once('-')
                .map(|(head, _)| head)
                .filter(|head| head.len() >= 4 && head.chars().all(|c| c.is_ascii_digit()))
                .and_then(|head| head.parse::<u32>().ok())
        } else {
            id_seq(&name)
        };
        if let Some(n) = seq {
            max = max.max(n);
        }
    }
    Ok(max + 1)
}

fn chapter_title(ch: &BookChapter, pos: usize) -> String {
    ch.title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("第 {} 章", pos + 1))
}

// ---------------------------------------------------------------------------
// 文字书
// ---------------------------------------------------------------------------

/// 把整份目录同步进 OPF spine。已有章节按 URL 复用 id/href，只更新标题与卷标记。
pub async fn sync_text_toc(
    store: &Store,
    seed: &TocSeed,
    chapters: &[BookChapter],
) -> io::Result<()> {
    let book_url = &seed.opf.book_url;
    let _guard = lock_book(book_url).await;
    let dir = store.ensure_dirs(seed.tier, book_url).await?;
    let mut meta = match store.read_opf(&dir).await {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => seed.opf.clone(),
        Err(e) => {
            tracing::warn!(book = %book_url, error = %e, "read opf failed; rebuilding from db");
            seed.opf.clone()
        }
    };
    // 目录是元数据权威：只补空字段，不覆盖管理员已经编辑过的值。
    fill_text_meta(&mut meta, &seed.opf);
    merge_text_chapters(store, &dir, &mut meta, chapters).await?;
    meta.bump();
    // 顺序固定：章节文件（上面已写）→ nav → opf。
    store.write_nav(&dir, &meta).await?;
    store.write_opf(&dir, &meta).await?;
    super::index::sync_book(store, &meta.book_url).await;
    Ok(())
}

async fn merge_text_chapters(
    store: &Store,
    dir: &Path,
    meta: &mut OpfMeta,
    incoming: &[BookChapter],
) -> io::Result<()> {
    let language = meta.language.clone();
    let old = std::mem::take(&mut meta.chapters);
    let dir_next = next_seq_in_dir(&dir.join("OEBPS").join("chapters"), false).await?;
    let mut next = super::next_chapter_seq(old.iter().map(|c| c.id.as_str())).max(dir_next);
    let mut by_url: HashMap<String, ChapterItem> = old
        .into_iter()
        .filter_map(|c| {
            let key = c.url.as_ref().map(|u| u.trim().to_string());
            key.map(|k| (k, c))
        })
        .collect();

    let mut out = Vec::with_capacity(incoming.len());
    for (pos, ch) in incoming.iter().enumerate() {
        let url = ch.url.trim();
        if url.is_empty() {
            continue;
        }
        let title = chapter_title(ch, pos);
        match by_url.remove(url) {
            Some(mut item) => {
                if item.title != title {
                    retitle_chapter(store, dir, &language, &item, &title).await?;
                    item.title = title;
                }
                item.is_volume = ch.is_volume;
                out.push(item);
            }
            None => {
                let seq = next;
                next += 1;
                let id = chapter_id(ch.is_volume, seq);
                let item = ChapterItem {
                    id: id.clone(),
                    href: format!("chapters/{id}.xhtml"),
                    title,
                    url: Some(url.to_string()),
                    is_volume: ch.is_volume,
                };
                write_new_chapter(store, dir, &language, &item).await?;
                out.push(item);
            }
        }
    }
    meta.chapters = out;
    Ok(())
}

async fn write_new_chapter(
    store: &Store,
    dir: &Path,
    language: &str,
    item: &ChapterItem,
) -> io::Result<()> {
    if item.is_volume {
        store.write_chapter(dir, language, item, &[]).await
    } else {
        store
            .write_pending_chapter(
                dir,
                language,
                item,
                &text_blocks(&["本章内容尚未缓存".to_string()]),
            )
            .await
    }
}

/// 标题变化时重写章节文件：读回已归一化的段落，用新标题重新序列化，
/// 避免旧 `<h2>` 在阅读器里变成正文。
async fn retitle_chapter(
    store: &Store,
    dir: &Path,
    language: &str,
    item: &ChapterItem,
    new_title: &str,
) -> io::Result<()> {
    let updated = ChapterItem {
        title: new_title.to_string(),
        ..item.clone()
    };
    let Some(xhtml) = read_chapter_file(dir, &item.href).await? else {
        return write_new_chapter(store, dir, language, &updated).await;
    };
    let pending = super::is_pending_html(&xhtml);
    let mut blocks = blocks_of(&xhtml, &item.title);
    if item.is_volume {
        return store.write_chapter(dir, language, &updated, &[]).await;
    }
    if pending {
        if blocks.is_empty() {
            blocks.push(Block::Paragraph("本章内容尚未缓存".to_string()));
        }
        store
            .write_pending_chapter(dir, language, &updated, &blocks)
            .await
    } else {
        store.write_chapter(dir, language, &updated, &blocks).await
    }
}

/// 写一章正文的增量信息，供调用方维护 `library_books` 冗余统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChapterWrite {
    /// 写入前这一章是否已经有可读正文（占位章/不存在都算未缓存）。
    pub was_cached: bool,
    /// 章节文件新旧字节差（新文件比旧文件大多少，负数表示变小）。
    pub size_delta: i64,
}

/// 写一章正文。目录里没有这本书/这一章时返回 `Ok(false)`，调用方继续依赖 DB。
pub async fn save_text_chapter(
    store: &Store,
    book_url: &str,
    chapter_url: &str,
    blocks: &[Block],
) -> io::Result<bool> {
    Ok(
        save_text_chapter_tracked(store, book_url, chapter_url, blocks, &[])
            .await?
            .is_some(),
    )
}

/// 同 [`save_text_chapter`]，但返回新旧文件差异，便于增量刷新缓存统计。
///
/// `images` 是本次已写入 `OEBPS/images/` 的插图；新出现的会补进 OPF manifest。
pub async fn save_text_chapter_tracked(
    store: &Store,
    book_url: &str,
    chapter_url: &str,
    blocks: &[Block],
    images: &[ImageItem],
) -> io::Result<Option<ChapterWrite>> {
    if blocks.is_empty() {
        return Ok(None);
    }
    let _guard = lock_book(book_url).await;
    let Some(opened) = store.open_book(book_url).await? else {
        return Ok(None);
    };
    let Some(idx) = opened.meta.chapter_index_by_ref(book_url, chapter_url) else {
        return Ok(None);
    };
    let item = &opened.meta.chapters[idx];
    if item.is_volume {
        return Ok(None);
    }
    // 抓取层常把章节标题也放在正文第一段；OPF 已单独保存标题，正文里去掉，
    // 避免阅读器重复显示。
    let mut blocks = blocks.to_vec();
    let first_is_title = blocks
        .first()
        .map(|b| match b {
            Block::Heading(_, text) | Block::Paragraph(text) => text.trim() == item.title.trim(),
            Block::List(_)
            | Block::Code(_)
            | Block::Image { .. }
            | Block::Table(_)
            | Block::Math { .. }
            | Block::Divider => false,
        })
        .unwrap_or(false);
    if first_is_title {
        blocks.remove(0);
    }
    if blocks.is_empty() {
        return Ok(None);
    }
    let path = opened.dir.join("OEBPS").join(&item.href);
    let old_len = tokio::fs::metadata(&path)
        .await
        .map(|m| m.len() as i64)
        .unwrap_or(0);
    let was_cached = matches!(
        crate::library_store::read::read_chapter_file(&opened.dir, &item.href).await,
        Ok(Some(xhtml)) if crate::library_store::read::parse_chapter(&xhtml, &item.title).is_some()
    );
    store
        .write_chapter(&opened.dir, &opened.meta.language, item, &blocks)
        .await?;
    // 新插图补进 manifest；已有条目（含封面同文件）不重复写。
    if !images.is_empty() {
        let mut meta = opened.meta;
        let mut changed = false;
        for img in images {
            let exists = meta.images.iter().any(|x| x.href == img.href)
                || meta
                    .cover
                    .as_ref()
                    .map(|c| c.href == img.href)
                    .unwrap_or(false);
            if !exists {
                meta.images.push(img.clone());
                changed = true;
            }
        }
        if changed {
            meta.bump();
            store.write_opf(&opened.dir, &meta).await?;
        }
    }
    let new_len = tokio::fs::metadata(&path)
        .await
        .map(|m| m.len() as i64)
        .unwrap_or(0);
    Ok(Some(ChapterWrite {
        was_cached,
        // 占位章的文件字节以前不计入 content_bytes，所以首次缓存按整份新文件计。
        size_delta: if was_cached {
            new_len - old_len
        } else {
            new_len
        },
    }))
}

// ---------------------------------------------------------------------------
// 漫画
// ---------------------------------------------------------------------------

/// 把整份目录同步进 `oread.json`。已有章节按 URL 复用 id 与已下载页表。
pub async fn sync_comic_toc(
    store: &Store,
    seed: &TocSeed,
    chapters: &[BookChapter],
) -> io::Result<()> {
    let book_url = &seed.comic.book_url;
    let _guard = lock_book(book_url).await;
    let dir = store.dir_for(seed.tier, book_url);
    tokio::fs::create_dir_all(&dir).await?;
    let mut meta = if dir.join(comic::META_FILE).is_file() {
        comic::read_meta(&dir, book_url).await?
    } else {
        seed.comic.clone()
    };
    fill_comic_meta(&mut meta, &seed.comic);

    let old = std::mem::take(&mut meta.chapters);
    let dir_next = next_seq_in_dir(&dir, true).await?;
    let mut next = super::next_chapter_seq(old.iter().map(|c| c.id.as_str())).max(dir_next);
    let mut by_url: HashMap<String, ComicChapter> = old
        .into_iter()
        .filter_map(|c| {
            let key = c.url.as_ref().map(|u| u.trim().to_string());
            key.map(|k| (k, c))
        })
        .collect();

    let mut out = Vec::with_capacity(chapters.len());
    for (pos, ch) in chapters.iter().enumerate() {
        let url = ch.url.trim();
        if url.is_empty() {
            continue;
        }
        let title = chapter_title(ch, pos);
        match by_url.remove(url) {
            Some(mut item) => {
                item.title = title;
                item.is_volume = ch.is_volume;
                out.push(item);
            }
            None => {
                let seq = next;
                next += 1;
                out.push(ComicChapter {
                    id: chapter_id(ch.is_volume, seq),
                    title,
                    url: Some(url.to_string()),
                    is_volume: ch.is_volume,
                    pages: Vec::new(),
                });
            }
        }
    }
    meta.chapters = out;
    meta.bump();
    comic::write_meta(&dir, &meta).await?;
    comic::write_comic_info(&dir, &meta).await?;
    super::index::sync_book(store, &meta.book_url).await;
    Ok(())
}

/// 漫画版「只补空字段」，口径与 [`fill_text_meta`] 一致。
fn fill_comic_meta(meta: &mut ComicMeta, seed: &ComicMeta) {
    if meta.title.trim().is_empty() || meta.title == meta.book_url {
        meta.title = seed.title.clone();
    }
    if meta
        .author
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.author = seed.author.clone();
    }
    if meta
        .language
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.language = seed.language.clone();
    }
    if meta
        .publisher
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.publisher = seed.publisher.clone();
    }
    if meta
        .pubdate
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.pubdate = seed.pubdate.clone();
    }
    if meta
        .description
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.description = seed.description.clone();
    }
    if meta
        .series
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        meta.series = seed.series.clone();
        meta.series_index = seed.series_index;
    }
    if meta.isbn.as_deref().map(str::trim).unwrap_or("").is_empty() {
        meta.isbn = seed.isbn.clone();
    }
    if meta.subjects.is_empty() {
        meta.subjects = seed.subjects.clone();
    }
}

/// 一章的图片（已解密、已落库的原始字节）。
pub struct ComicPageInput {
    pub data: Vec<u8>,
    pub mime: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub source_url: Option<String>,
}

/// 把一整章的图片写进书目录，并更新 `oread.json` / `ComicInfo.xml`。
///
/// 只在**整章图片都拿到**时调用：部分成功不写页表，读路径继续回退 DB，
/// 避免本地目录只显示半章。
pub async fn save_comic_pages(
    store: &Store,
    book_url: &str,
    chapter_url: &str,
    pages: &[ComicPageInput],
) -> io::Result<bool> {
    if pages.is_empty() {
        return Ok(false);
    }
    let _guard = lock_book(book_url).await;
    let Some(opened) = store.open_comic(book_url).await? else {
        return Ok(false);
    };
    let Some(pos) = opened.meta.chapters.iter().position(|c| {
        c.url.as_deref().map(str::trim) == Some(chapter_url.trim())
            || crate::ebook_source::local_chapter_id(book_url, chapter_url)
                .map(|id| id == c.id)
                .unwrap_or(false)
    }) else {
        return Ok(false);
    };
    let chapter = &opened.meta.chapters[pos];
    if chapter.is_volume {
        return Ok(false);
    }
    // 章节序号来自稳定 id（`ch-0007`），与页文件名绑定，插入新章不会改名。
    let no = chapter
        .id
        .rsplit_once('-')
        .and_then(|(_, n)| n.parse::<u32>().ok())
        .unwrap_or(pos as u32 + 1);

    let mut written = Vec::with_capacity(pages.len());
    for (i, page) in pages.iter().enumerate() {
        let ext = comic::ext_for_mime(&page.mime);
        let href = format!("{no:04}-{:03}.{ext}", i + 1);
        super::atomic_write(&opened.dir.join(&href), &page.data).await?;
        written.push(ComicPage {
            href,
            mime: page.mime.clone(),
            width: page.width,
            height: page.height,
            bytes: Some(page.data.len() as u64),
            source_url: page.source_url.clone(),
        });
    }

    // 页数变少时删掉旧的多余页：CBZ 阅读器会把目录里的图片全显示出来，
    // 留在磁盘上的旧页会变成幽灵页。只删本目录下的扁平文件。
    let keep: HashSet<&str> = written.iter().map(|p| p.href.as_str()).collect();
    for old in &chapter.pages {
        if keep.contains(old.href.as_str()) {
            continue;
        }
        let Ok(path) = super::safe_join(&opened.dir, &old.href) else {
            continue;
        };
        match tokio::fs::remove_file(&path).await {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!(book = %book_url, href = %old.href, error = %e, "remove stale comic page failed")
            }
        }
    }

    let mut meta = opened.meta;
    meta.chapters[pos].pages = written;
    meta.bump();
    comic::write_meta(&opened.dir, &meta).await?;
    comic::write_comic_info(&opened.dir, &meta).await?;
    super::index::sync_book(store, &meta.book_url).await;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("oread-write-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed(book_url: &str, tier: Tier) -> TocSeed {
        let mut opf = OpfMeta::new(book_url, "测试书");
        opf.author = Some("作者".into());
        let mut comic = ComicMeta::new(book_url, "测试书");
        comic.author = Some("作者".into());
        TocSeed {
            tier,
            is_comic: false,
            opf,
            comic,
        }
    }

    fn chapter(url: &str, title: &str, is_volume: bool) -> BookChapter {
        BookChapter {
            url: url.into(),
            title: Some(title.into()),
            is_volume,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn toc_sync_reuses_ids_and_appends_new_chapters() {
        let root = temp_root("toc");
        let store = Store::at(root.join("library"));
        store.create_layout().unwrap();
        let book_url = "https://x/book/toc";
        let seed = seed(book_url, Tier::Temp);

        let first = vec![chapter("https://x/c1", "第一章", false)];
        sync_text_toc(&store, &seed, &first).await.unwrap();
        let opened = store.open_book(book_url).await.unwrap().unwrap();
        let id1 = opened.meta.chapters[0].id.clone();
        let href1 = opened.meta.chapters[0].href.clone();
        assert_eq!(id1, "ch-0001");
        assert!(opened.dir.join("OEBPS").join(&href1).is_file());

        // 目录前置插入新章：旧章节 id/href 必须原样保留。
        let second = vec![
            chapter("https://x/c0", "序章", false),
            chapter("https://x/c1", "第一章（改）", false),
        ];
        sync_text_toc(&store, &seed, &second).await.unwrap();
        let opened = store.open_book(book_url).await.unwrap().unwrap();
        assert_eq!(opened.meta.chapters.len(), 2);
        assert_eq!(opened.meta.chapters[0].id, "ch-0002");
        assert_eq!(opened.meta.chapters[1].id, id1);
        assert_eq!(opened.meta.chapters[1].href, href1);
        assert_eq!(opened.meta.chapters[1].title, "第一章（改）");
        // 旧章节被重写为新标题，且仍是占位章。
        let html = store
            .read_chapter(&opened.dir, &href1)
            .await
            .unwrap()
            .unwrap();
        assert!(html.contains("第一章（改）"));
        assert!(html.contains("oread-pending"));
        // 标题重写不会把旧标题留在正文里。
        assert!(!html.contains("<p>第一章</p>"));

        // 目录缩短：只从 spine 移除，不删文件、不复用序号。
        sync_text_toc(&store, &seed, &first[..1]).await.unwrap();
        let opened = store.open_book(book_url).await.unwrap().unwrap();
        assert_eq!(opened.meta.chapters.len(), 1);
        let third = vec![
            chapter("https://x/c1", "第一章", false),
            chapter("https://x/c9", "新章", false),
        ];
        sync_text_toc(&store, &seed, &third).await.unwrap();
        let opened = store.open_book(book_url).await.unwrap().unwrap();
        assert_eq!(opened.meta.chapters[1].id, "ch-0003");
        assert!(opened.dir.join("OEBPS").join(&href1).is_file());

        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn save_text_chapter_requires_registered_chapter() {
        let root = temp_root("content");
        let store = Store::at(root.join("library"));
        store.create_layout().unwrap();
        let book_url = "https://x/book/content";
        let seed = seed(book_url, Tier::Temp);
        sync_text_toc(&store, &seed, &[chapter("https://x/c1", "第一章", false)])
            .await
            .unwrap();

        let wrote = save_text_chapter(
            &store,
            book_url,
            "https://x/c1",
            &text_blocks(&["正文一".into(), "正文二".into()]),
        )
        .await
        .unwrap();
        assert!(wrote);
        let opened = store.open_book(book_url).await.unwrap().unwrap();
        let body = super::super::read::load_chapter(&opened.dir, &opened.meta.chapters[0])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(body.text, "正文一\n正文二");

        // 未登记章节不落盘。
        assert!(!save_text_chapter(
            &store,
            book_url,
            "https://x/missing",
            &text_blocks(&["x".into()])
        )
        .await
        .unwrap());

        // 正文首段与章节标题相同：OPF 已有标题，落盘时去掉，避免重复显示。
        assert!(save_text_chapter(
            &store,
            book_url,
            "https://x/c1",
            &text_blocks(&["第一章".into(), "正文三".into()])
        )
        .await
        .unwrap());
        let opened = store.open_book(book_url).await.unwrap().unwrap();
        let body = super::super::read::load_chapter(&opened.dir, &opened.meta.chapters[0])
            .await
            .unwrap()
            .unwrap();
        assert_eq!(body.text, "正文三");
        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn comic_toc_and_pages_round_trip() {
        let root = temp_root("comic");
        let store = Store::at(root.join("library"));
        store.create_layout().unwrap();
        let book_url = "https://x/comic";
        let mut seed = seed(book_url, Tier::Temp);
        seed.is_comic = true;
        let chapters = vec![
            chapter("https://x/c1", "第一话", false),
            chapter("https://x/c2", "第二话", false),
        ];
        sync_comic_toc(&store, &seed, &chapters).await.unwrap();
        let opened = store.open_comic(book_url).await.unwrap().unwrap();
        assert_eq!(opened.meta.chapters.len(), 2);
        assert_eq!(opened.meta.chapters[0].id, "ch-0001");
        assert!(opened.dir.join(comic::META_FILE).is_file());
        assert!(opened.dir.join(comic::COMIC_INFO_FILE).is_file());

        let pages = vec![
            ComicPageInput {
                data: b"one".to_vec(),
                mime: "image/jpeg".into(),
                width: Some(100),
                height: Some(200),
                source_url: Some("https://cdn/1.jpg".into()),
            },
            ComicPageInput {
                data: b"two".to_vec(),
                mime: "image/png".into(),
                width: Some(120),
                height: Some(240),
                source_url: Some("https://cdn/2.png".into()),
            },
        ];
        assert!(save_comic_pages(&store, book_url, "https://x/c1", &pages)
            .await
            .unwrap());
        let opened = store.open_comic(book_url).await.unwrap().unwrap();
        let ch = &opened.meta.chapters[0];
        assert_eq!(ch.pages.len(), 2);
        assert_eq!(ch.pages[0].href, "0001-001.jpg");
        assert_eq!(ch.pages[1].href, "0001-002.png");
        assert_eq!(
            comic::read_page(&opened.dir, &ch.pages[1].href)
                .await
                .unwrap()
                .unwrap(),
            b"two"
        );

        // 再次同步目录：页表与章节 id 都要保留。
        sync_comic_toc(&store, &seed, &chapters).await.unwrap();
        let opened = store.open_comic(book_url).await.unwrap().unwrap();
        assert_eq!(opened.meta.chapters[0].id, "ch-0001");
        assert_eq!(opened.meta.chapters[0].pages.len(), 2);

        // 页数变少：旧的多余页文件要删掉，否则 CBZ 阅读器会显示幽灵页。
        let fewer = vec![ComicPageInput {
            data: b"one".to_vec(),
            mime: "image/jpeg".into(),
            width: Some(100),
            height: Some(200),
            source_url: None,
        }];
        assert!(save_comic_pages(&store, book_url, "https://x/c1", &fewer)
            .await
            .unwrap());
        assert!(opened.dir.join("0001-001.jpg").is_file());
        assert!(!opened.dir.join("0001-002.png").exists());
        let opened = store.open_comic(book_url).await.unwrap().unwrap();
        assert_eq!(opened.meta.chapters[0].pages.len(), 1);

        std::fs::remove_dir_all(root).ok();
    }

    async fn test_lib_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE library_books (book_url TEXT PRIMARY KEY, \
             tier TEXT NOT NULL DEFAULT 'collection', \
             book_source_type INTEGER NOT NULL DEFAULT 1)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("CREATE TABLE library_identifiers (book_url TEXT, scheme TEXT, value TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE library_tags (book_url TEXT, tag TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    #[tokio::test]
    async fn seed_for_prefers_file_title_over_placeholder() {
        let root = temp_root("seed-for");
        let store = Store::at(root.join("library"));
        store.create_layout().unwrap();
        let pool = test_lib_pool().await;
        let book_url = "https://x/book/seed-for";
        sqlx::query("INSERT INTO library_books (book_url, tier) VALUES (?1, 'collection')")
            .bind(book_url)
            .execute(&pool)
            .await
            .unwrap();

        // 没有书目录时，骨架标题是占位书名，不再退化成 URL。
        let seed = seed_for(&pool, &store, book_url).await.unwrap().unwrap();
        assert_eq!(seed.opf.title, super::super::meta::UNTITLED);
        assert!(!seed.is_comic);

        // 书目里已有真实书名时，目录同步沿用文件里的标题。
        super::super::meta::ensure(
            &store,
            book_url,
            &super::super::meta::Seed {
                title: Some("真实书名".into()),
                author: Some("作者".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let seed = seed_for(&pool, &store, book_url).await.unwrap().unwrap();
        assert_eq!(seed.opf.title, "真实书名");
        assert_eq!(seed.opf.author.as_deref(), Some("作者"));

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn markup_normalization_keeps_paragraph_order() {
        let out = markup_to_paragraphs("<h1>标题</h1><p>甲<br/>乙</p><script>x</script>");
        assert_eq!(out, vec!["标题", "甲", "乙"]);
    }
}
