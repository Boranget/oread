//! 管理员编辑：读编辑视图、改正文段落、换封面、换漫画单页。
//!
//! 元数据编辑复用 `POST /api/library/book/meta`（那里会同时写 `content.opf` /
//! `oread.json` 与 `library.db`）。这里只放目录内容的编辑接口。

use std::path::Path;

use axum::{
    extract::{DefaultBodyLimit, Query, State},
    routing::{get, post},
    Json, Router,
};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{ensure_admin, AuthUser};
use crate::error::{AppError, AppResult};
use crate::library_store::comic;
use crate::library_store::edit::{self, EditError};
use crate::library_store::{safe_join, CoverItem, OpfMeta, Store};
use crate::state::AppState;

const MAX_BODY: usize = 16 * 1024 * 1024;
// base64 会把 10 MB 图片撑到 ~13.3 MB，给 JSON 信封留出余量后仍小于 MAX_BODY。
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const MAX_PARAGRAPHS: usize = 5000;
const MAX_PARAGRAPH_CHARS: usize = 20_000;
const MAX_TOTAL_CHARS: usize = 2_000_000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/library/book/edit", get(edit_view))
        .route(
            "/api/library/book/edit/chapter",
            get(load_chapter).post(save_chapter),
        )
        .route("/api/library/book/edit/cover", post(save_cover))
        .route(
            "/api/library/book/edit/comic/cover",
            post(save_comic_cover),
        )
        .route("/api/library/book/edit/page", post(save_page))
        .route(
            "/api/library/book/edit/chapter/create",
            post(create_chapter),
        )
        .route(
            "/api/library/book/edit/chapter/delete",
            post(delete_chapter),
        )
        .route("/api/library/book/edit/chapter/order", post(order_chapters))
        .route(
            "/api/library/book/edit/chapter/image",
            post(add_chapter_image),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

pub(super) fn edit_error(e: EditError) -> AppError {
    match e {
        EditError::NotFound(m) => AppError::NotFound(m),
        EditError::BadRequest(m) => AppError::BadRequest(m),
        EditError::Conflict(m) => AppError::Conflict(m),
        EditError::Io(e) => AppError::Io(e),
    }
}

#[derive(Deserialize)]
struct EditQ {
    #[serde(alias = "book_id")]
    book_url: String,
}

fn text_meta(meta: &OpfMeta) -> Value {
    json!({
        "title": meta.title,
        "author": meta.author,
        "language": meta.language,
        "publisher": meta.publisher,
        "pubdate": meta.pubdate,
        "description": meta.description,
        "subjects": meta.subjects,
        "series": meta.series,
        "series_index": meta.series_index,
        "isbn": meta.isbn,
    })
}

fn comic_meta(meta: &comic::ComicMeta) -> Value {
    json!({
        "title": meta.title,
        "author": meta.author,
        "language": meta.language,
        "publisher": meta.publisher,
        "pubdate": meta.pubdate,
        "description": meta.description,
        "subjects": meta.subjects,
        "series": meta.series,
        "series_index": meta.series_index,
        "isbn": meta.isbn,
        "cover": meta.cover,
    })
}

/// 漫画封面视图：文件就在书根目录，MIME 由扩展名推导。
async fn comic_cover_view(dir: &Path, cover: Option<&str>) -> Value {
    let Some(href) = cover.map(str::trim).filter(|href| !href.is_empty()) else {
        return Value::Null;
    };
    let Ok(path) = safe_join(dir, href) else {
        return Value::Null;
    };
    let data_url = async {
        let data = tokio::fs::read(path).await.ok()?;
        (data.len() <= 4 * 1024 * 1024).then(|| {
            format!(
                "data:{};base64,{}",
                comic::page_mime(href),
                base64::engine::general_purpose::STANDARD.encode(data)
            )
        })
    }
    .await;
    json!({
        "href": href,
        "media_type": comic::page_mime(href),
        "data_url": data_url,
    })
}

async fn cover_view(dir: &Path, cover: &Option<CoverItem>) -> Value {
    let Some(cover) = cover else {
        return Value::Null;
    };
    let data_url = async {
        let path = safe_join(&dir.join("OEBPS"), &cover.href).ok()?;
        let data = tokio::fs::read(path).await.ok()?;
        (data.len() <= 4 * 1024 * 1024).then(|| {
            format!(
                "data:{};base64,{}",
                cover.media_type,
                base64::engine::general_purpose::STANDARD.encode(data)
            )
        })
    }
    .await;
    json!({
        "href": cover.href,
        "media_type": cover.media_type,
        "data_url": data_url,
    })
}

async fn chapter_cached(dir: &Path, href: &str) -> bool {
    let Ok(path) = safe_join(&dir.join("OEBPS"), href) else {
        return false;
    };
    tokio::fs::metadata(path)
        .await
        .map(|m| m.is_file())
        .unwrap_or(false)
}

async fn chapter_view(dir: &Path, c: &crate::library_store::ChapterItem) -> Value {
    json!({
        "id": c.id,
        "title": c.title,
        "url": c.url,
        "href": c.href,
        "is_volume": c.is_volume,
        "cached": chapter_cached(dir, &c.href).await,
    })
}

async fn text_chapters_view(dir: &Path, meta: &crate::library_store::OpfMeta) -> Vec<Value> {
    let mut chapters = Vec::with_capacity(meta.chapters.len());
    for c in &meta.chapters {
        chapters.push(chapter_view(dir, c).await);
    }
    chapters
}

/// 编辑视图：目录里的权威元数据 + 章节目录（含漫画页数）。
async fn edit_view(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<EditQ>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let book_url = q.book_url.trim();
    if book_url.is_empty() {
        return Err(AppError::BadRequest("book_url 不能为空".into()));
    }
    let store = s.store();
    if let Some(opened) = store.open_book(book_url).await? {
        let chapters = text_chapters_view(&opened.dir, &opened.meta).await;
        return Ok(Json(json!({
            "ok": true,
            "kind": "text",
            "book_url": book_url,
            "book_id": Store::book_id(book_url),
            "tier": opened.tier.as_str(),
            "revision": opened.meta.revision,
            "meta": text_meta(&opened.meta),
            "cover": cover_view(&opened.dir, &opened.meta.cover).await,
            "chapters": chapters,
        })));
    }
    if let Some(opened) = store.open_comic(book_url).await? {
        let chapters: Vec<Value> = opened
            .meta
            .chapters
            .iter()
            .map(|c| {
                json!({
                    "id": c.id,
                    "title": c.title,
                    "url": c.url,
                    "is_volume": c.is_volume,
                    "pages": c.pages,
                    "cached": !c.pages.is_empty(),
                })
            })
            .collect();
        return Ok(Json(json!({
            "ok": true,
            "kind": "comic",
            "book_url": book_url,
            "book_id": Store::book_id(book_url),
            "tier": opened.tier.as_str(),
            "revision": opened.meta.revision,
            "meta": comic_meta(&opened.meta),
            "cover": comic_cover_view(&opened.dir, opened.meta.cover.as_deref()).await,
            "chapters": chapters,
        })));
    }
    Err(AppError::NotFound(
        "书目录不存在或尚未缓存；请先打开一次书，或刷新目录".into(),
    ))
}

#[derive(Deserialize)]
struct ChapterQ {
    #[serde(alias = "book_id")]
    book_url: String,
    chapter_url: String,
}

/// 读一章的段落，供编辑器回显。
async fn load_chapter(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<ChapterQ>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let book_url = q.book_url.trim();
    let chapter_url = q.chapter_url.trim();
    if book_url.is_empty() || chapter_url.is_empty() {
        return Err(AppError::BadRequest(
            "book_url 与 chapter_url 不能为空".into(),
        ));
    }
    let Some((meta, item, html, paragraphs, unsupported)) =
        edit::chapter_document(&s.store(), book_url, chapter_url)
            .await
            .map_err(edit_error)?
    else {
        return Err(AppError::NotFound(
            "本章尚未缓存；请先打开一次，或等整本下载完成".into(),
        ));
    };
    Ok(Json(json!({
        "ok": true,
        "revision": meta.revision,
        "title": item.title,
        "html": html,
        "paragraphs": paragraphs,
        "editable": unsupported.is_empty(),
        "unsupported": unsupported,
    })))
}

#[derive(Deserialize)]
struct ChapterBody {
    #[serde(alias = "book_id")]
    book_url: String,
    chapter_url: String,
    revision: u64,
    /// 旧版纯文本段落；`html` 为空时使用。
    #[serde(default)]
    paragraphs: Vec<String>,
    /// TipTap 输出的正文 HTML。服务端重新解析成语义块后落盘，不直接写客户端 HTML。
    #[serde(default)]
    html: Option<String>,
}

fn check_paragraphs(paragraphs: &[String]) -> AppResult<()> {
    if paragraphs.len() > MAX_PARAGRAPHS {
        return Err(AppError::BadRequest(format!(
            "段落过多（最多 {MAX_PARAGRAPHS} 段）"
        )));
    }
    let mut total = 0usize;
    for p in paragraphs {
        let chars = p.chars().count();
        if chars > MAX_PARAGRAPH_CHARS {
            return Err(AppError::BadRequest(format!(
                "单段过长（最多 {MAX_PARAGRAPH_CHARS} 字）"
            )));
        }
        total = total.saturating_add(chars);
    }
    if total > MAX_TOTAL_CHARS {
        return Err(AppError::BadRequest("本章正文过长".into()));
    }
    Ok(())
}

fn check_blocks(blocks: &[boranlib_ebook::html::Block]) -> AppResult<()> {
    use boranlib_ebook::html::Block;

    if blocks.len() > MAX_PARAGRAPHS {
        return Err(AppError::BadRequest(format!(
            "段落过多（最多 {MAX_PARAGRAPHS} 段）"
        )));
    }
    let mut total = 0usize;
    let mut add = |text: &str| -> AppResult<()> {
        let chars = text.chars().count();
        if chars > MAX_PARAGRAPH_CHARS {
            return Err(AppError::BadRequest(format!(
                "单段过长（最多 {MAX_PARAGRAPH_CHARS} 字）"
            )));
        }
        total = total.saturating_add(chars);
        Ok(())
    };
    for b in blocks {
        match b {
            Block::Heading(_, t) | Block::Paragraph(t) | Block::Code(t) => add(t)?,
            // 块编辑器产不出表格/公式；出现在保存请求里说明客户端绕过只读或粘贴了
            // 外部 HTML，直接拒绝，避免“打开一次就拍平”的数据损坏。
            Block::Math { .. } => {
                return Err(AppError::BadRequest(
                    "正文包含公式，富文本编辑器会丢失 MathML；请用「高级文件」修改".into(),
                ))
            }
            Block::Table(_) => {
                return Err(AppError::BadRequest(
                    "正文包含表格，富文本编辑器会丢失行列结构；请用「高级文件」修改".into(),
                ))
            }
            Block::List(items) => {
                for item in items {
                    add(&item.text)?;
                }
            }
            Block::Divider | Block::Image { .. } => {}
        }
    }
    if total > MAX_TOTAL_CHARS {
        return Err(AppError::BadRequest("本章正文过长".into()));
    }
    Ok(())
}

/// 保存一章正文。`revision` 不匹配返回 409。
async fn save_chapter(
    State(s): State<AppState>,
    u: AuthUser,
    Json(q): Json<ChapterBody>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let book_url = q.book_url.trim();
    let chapter_url = q.chapter_url.trim();
    if book_url.is_empty() || chapter_url.is_empty() {
        return Err(AppError::BadRequest(
            "book_url 与 chapter_url 不能为空".into(),
        ));
    }
    let meta = if let Some(html) = q.html.as_deref() {
        if html.chars().count() > MAX_TOTAL_CHARS * 2 {
            return Err(AppError::BadRequest("本章正文过长".into()));
        }
        // 原始标签白名单：ruby/SVG/表格/公式等会被 to_blocks 拍平，必须先拦下，
        // 否则客户端只提交“看起来是段落”的内容也能把原结构改没。
        let lossy = boranlib_ebook::html::lossy_features(html);
        if !lossy.is_empty() {
            return Err(AppError::BadRequest(format!(
                "正文包含富文本编辑器无法保存的结构（{}）；请用「高级文件」修改",
                lossy.join("、")
            )));
        }
        let blocks = boranlib_ebook::html::to_blocks(html);
        check_blocks(&blocks)?;
        edit::save_chapter_blocks(&s.store(), book_url, chapter_url, q.revision, &blocks)
            .await
            .map_err(edit_error)?
    } else {
        check_paragraphs(&q.paragraphs)?;
        edit::save_chapter(&s.store(), book_url, chapter_url, q.revision, &q.paragraphs)
            .await
            .map_err(edit_error)?
    };
    refresh_usage(&s, book_url).await;
    Ok(Json(json!({ "ok": true, "revision": meta.revision })))
}

#[derive(Deserialize)]
struct CreateChapterBody {
    #[serde(alias = "book_id")]
    book_url: String,
    revision: u64,
    title: String,
    /// 插入到这一章之后；空表示追加到末尾。
    #[serde(default)]
    after: Option<String>,
}

/// 新建章节：追加或插到指定章节之后。
async fn create_chapter(
    State(s): State<AppState>,
    u: AuthUser,
    Json(q): Json<CreateChapterBody>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let book_url = q.book_url.trim();
    if book_url.is_empty() {
        return Err(AppError::BadRequest("book_url 不能为空".into()));
    }
    let (meta, item, index_map) = edit::create_chapter(
        &s.store(),
        book_url,
        q.revision,
        &q.title,
        q.after.as_deref(),
    )
    .await
    .map_err(edit_error)?;
    let opened = s
        .store()
        .open_book(book_url)
        .await?
        .ok_or_else(|| AppError::NotFound("书目录尚未建立".into()))?;
    let chapters = text_chapters_view(&opened.dir, &meta).await;
    remap_user_chapters(&s, book_url, &index_map, meta.chapters.len()).await;
    refresh_usage(&s, book_url).await;
    Ok(Json(json!({
        "ok": true,
        "revision": meta.revision,
        "chapters": chapters,
        "chapter": chapter_view(&opened.dir, &item).await,
        "ref": item.url.clone().unwrap_or_else(|| format!("local:{book_url}#{}", item.id)),
    })))
}

#[derive(Deserialize)]
struct DeleteChapterBody {
    #[serde(alias = "book_id")]
    book_url: String,
    chapter_url: String,
    revision: u64,
}

/// 删除章节：移除 OPF/nav 条目和正文文件。
async fn delete_chapter(
    State(s): State<AppState>,
    u: AuthUser,
    Json(q): Json<DeleteChapterBody>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let book_url = q.book_url.trim();
    let chapter_url = q.chapter_url.trim();
    if book_url.is_empty() || chapter_url.is_empty() {
        return Err(AppError::BadRequest(
            "book_url 与 chapter_url 不能为空".into(),
        ));
    }
    let (meta, item, index_map) =
        edit::delete_chapter(&s.store(), book_url, q.revision, chapter_url)
            .await
            .map_err(edit_error)?;
    let opened = s
        .store()
        .open_book(book_url)
        .await?
        .ok_or_else(|| AppError::NotFound("书目录尚未建立".into()))?;
    let chapters = text_chapters_view(&opened.dir, &meta).await;
    remap_user_chapters(&s, book_url, &index_map, meta.chapters.len()).await;
    refresh_usage(&s, book_url).await;
    Ok(Json(json!({
        "ok": true,
        "revision": meta.revision,
        "chapters": chapters,
        "deleted": item.id,
    })))
}

#[derive(Deserialize)]
struct OrderChaptersBody {
    #[serde(alias = "book_id")]
    book_url: String,
    revision: u64,
    chapter_refs: Vec<String>,
}

/// 重排章节：入参必须是完整的章节引用列表。
async fn order_chapters(
    State(s): State<AppState>,
    u: AuthUser,
    Json(q): Json<OrderChaptersBody>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let book_url = q.book_url.trim();
    if book_url.is_empty() {
        return Err(AppError::BadRequest("book_url 不能为空".into()));
    }
    let (meta, index_map) =
        edit::reorder_chapters(&s.store(), book_url, q.revision, &q.chapter_refs)
            .await
            .map_err(edit_error)?;
    let opened = s
        .store()
        .open_book(book_url)
        .await?
        .ok_or_else(|| AppError::NotFound("书目录尚未建立".into()))?;
    let chapters = text_chapters_view(&opened.dir, &meta).await;
    remap_user_chapters(&s, book_url, &index_map, meta.chapters.len()).await;
    Ok(Json(json!({
        "ok": true,
        "revision": meta.revision,
        "chapters": chapters,
    })))
}

#[derive(Deserialize)]
struct ChapterImageBody {
    #[serde(alias = "book_id")]
    book_url: String,
    chapter_url: String,
    revision: u64,
    data: String,
}

/// 上传一张正文插图：写 `OEBPS/images/`、登记 OPF，返回相对章节的 `src`。
async fn add_chapter_image(
    State(s): State<AppState>,
    u: AuthUser,
    Json(q): Json<ChapterImageBody>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let book_url = q.book_url.trim();
    let chapter_url = q.chapter_url.trim();
    if book_url.is_empty() || chapter_url.is_empty() {
        return Err(AppError::BadRequest(
            "book_url 与 chapter_url 不能为空".into(),
        ));
    }
    let data = decode_image(&q.data)?;
    let (meta, item, src) =
        edit::add_chapter_image(&s.store(), book_url, chapter_url, q.revision, &data)
            .await
            .map_err(edit_error)?;
    refresh_usage(&s, book_url).await;
    let url = comic::local_image_url_v(
        &Store::book_id(book_url),
        &format!("OEBPS/{}", item.href),
        meta.revision,
    );
    Ok(Json(json!({
        "ok": true,
        "revision": meta.revision,
        "href": item.href,
        "src": src,
        "mime": item.media_type,
        "url": url,
    })))
}

// ---------------------------------------------------------------------------
// 章节结构变化后的用户进度/书签重映射
// ---------------------------------------------------------------------------

/// 把旧章号映射成新章号；被删章节回退到最接近的合法章，避免进度越界。
fn map_chapter_index(old: i64, map: &[Option<usize>], fallback: i64) -> (i64, bool) {
    if old < 0 || old as usize >= map.len() {
        return (fallback, true);
    }
    match map[old as usize] {
        Some(new) => (new as i64, new as i64 != old),
        None => (fallback, true),
    }
}

/// 章节新建/删除/重排后，逐个用户库同步章号引用。
///
/// 书签指向被删章节时直接删除；阅读进度则夹到合法范围。失败只记日志：
/// 书目录已经改完，不能因为某个用户库被锁就把管理员操作回滚成 500。
async fn remap_user_chapters(s: &AppState, book_url: &str, map: &[Option<usize>], new_len: usize) {
    let users: Vec<i64> = match sqlx::query_scalar("SELECT id FROM users")
        .fetch_all(&s.shared)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(book = %book_url, error = %e, "list users for chapter remap failed");
            return;
        }
    };
    let fallback = new_len.saturating_sub(1) as i64;
    for uid in users {
        let pool = match crate::auth::get_user_pool(s, uid).await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(user = uid, error = %e, "open user db for chapter remap failed");
                continue;
            }
        };
        if let Err(e) = remap_user_db(&pool, book_url, map, fallback).await {
            tracing::warn!(user = uid, book = %book_url, error = %e, "chapter remap failed");
        }
    }
}

async fn remap_user_db(
    pool: &sqlx::SqlitePool,
    book_url: &str,
    map: &[Option<usize>],
    fallback: i64,
) -> sqlx::Result<()> {
    // 阅读进度：每本书一行。
    let progress: Option<(i64, f64)> =
        sqlx::query_as("SELECT chapter_index, position FROM reading_progress WHERE book_id = ?1")
            .bind(book_url)
            .fetch_optional(pool)
            .await?;
    if let Some((old, pos)) = progress {
        let (new, changed) = map_chapter_index(old, map, fallback);
        if changed {
            // 被删章节没有“章内位置”可继承，重新从章首开始。
            let pos = if old >= 0 && (old as usize) < map.len() && map[old as usize].is_some() {
                pos
            } else {
                0.0
            };
            sqlx::query(
                "UPDATE reading_progress SET chapter_index = ?1, position = ?2 WHERE book_id = ?3",
            )
            .bind(new)
            .bind(pos)
            .bind(book_url)
            .execute(pool)
            .await?;
        }
    }

    // 书签：指向已删章节的删除，其余改号。
    let bookmarks: Vec<(i64, i64)> =
        sqlx::query_as("SELECT id, chapter_index FROM bookmarks WHERE book_id = ?1")
            .bind(book_url)
            .fetch_all(pool)
            .await?;
    for (id, old) in bookmarks {
        if old < 0 || old as usize >= map.len() {
            continue;
        }
        match map[old as usize] {
            None => {
                sqlx::query("DELETE FROM bookmarks WHERE id = ?1")
                    .bind(id)
                    .execute(pool)
                    .await?;
            }
            Some(new) if new as i64 != old => {
                sqlx::query("UPDATE bookmarks SET chapter_index = ?1 WHERE id = ?2")
                    .bind(new as i64)
                    .bind(id)
                    .execute(pool)
                    .await?;
            }
            Some(_) => {}
        }
    }

    // 兼容 Legado 的最近阅读章节字段（部分导入数据仍会读它）。
    let dur: Option<i64> =
        sqlx::query_scalar("SELECT dur_chapter_index FROM book_meta WHERE book_url = ?1")
            .bind(book_url)
            .fetch_optional(pool)
            .await?;
    if let Some(old) = dur {
        let (new, changed) = map_chapter_index(old, map, fallback);
        if changed {
            sqlx::query("UPDATE book_meta SET dur_chapter_index = ?1 WHERE book_url = ?2")
                .bind(new)
                .bind(book_url)
                .execute(pool)
                .await?;
        }
    }
    Ok(())
}

/// 编辑改了章节/图片后，用目录重算馆藏列表的冗余统计（失败只记日志）。
pub(super) async fn refresh_usage(s: &AppState, book_url: &str) {
    if let Err(e) =
        crate::library_store::usage::refresh_rollup(&s.library, &s.store(), book_url).await
    {
        tracing::warn!(book = %book_url, error = %e, "refresh book usage rollup failed");
    }
}

fn decode_image(data: &str) -> AppResult<Vec<u8>> {
    let raw = data
        .split_once(";base64,")
        .map(|(_, b)| b)
        .unwrap_or(data)
        .trim();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw)
        .map_err(|_| AppError::BadRequest("图片 base64 解码失败".into()))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(AppError::BadRequest(format!(
            "图片超过上限（最多 {} MB）",
            MAX_IMAGE_BYTES / (1024 * 1024)
        )));
    }
    Ok(bytes)
}

#[derive(Deserialize)]
struct CoverBody {
    #[serde(alias = "book_id")]
    book_url: String,
    revision: u64,
    #[serde(default)]
    mime: String,
    #[serde(default)]
    data: String,
    /// 网络图片直链：服务端下载后写入书目录（与 base64 二选一）。
    #[serde(default, alias = "cover_url")]
    url: String,
}

/// 从网络下载封面（编辑路径；注入 `ImageFetcher` 便于测试）。
async fn fetch_remote_cover(
    images: &dyn crate::image_fetch::ImageFetcher,
    url: &str,
    book_url: &str,
) -> AppResult<(String, Vec<u8>)> {
    let source = crate::entities::BookSource::default();
    let img = images
        .fetch(&source, url, Some(book_url), MAX_IMAGE_BYTES)
        .await
        .map_err(|e| AppError::BadRequest(format!("封面下载失败：{e}")))?;
    Ok((img.mime, img.data))
}

/// 换文字书封面：直接写书目录，封面地址由 OPF 派生。
async fn save_cover(
    State(s): State<AppState>,
    u: AuthUser,
    Json(q): Json<CoverBody>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let book_url = q.book_url.trim();
    if book_url.is_empty() {
        return Err(AppError::BadRequest("book_url 不能为空".into()));
    }
    let (mime, data) = if !q.url.trim().is_empty() {
        fetch_remote_cover(s.images.as_ref(), q.url.trim(), book_url).await?
    } else {
        if q.data.trim().is_empty() {
            return Err(AppError::BadRequest("请上传图片或填写图片网络地址".into()));
        }
        (q.mime, decode_image(&q.data)?)
    };
    let (meta, cover) = edit::replace_cover(&s.store(), book_url, q.revision, &mime, &data)
        .await
        .map_err(edit_error)?;
    // 封面是全局内容：列表/阅读器都从 OPF 的 cover href + revision 派生地址。
    // URL 带修订号：换封面后图片缓存与 ETag 自动失效。
    let local = comic::local_image_url_v(
        &Store::book_id(book_url),
        &format!("OEBPS/{}", cover.href),
        meta.revision,
    );
    Ok(Json(json!({
        "ok": true,
        "revision": meta.revision,
        "cover": {
            "href": cover.href,
            "media_type": cover.media_type,
            "url": local,
        },
    })))
}

#[derive(Deserialize)]
struct ComicCoverBody {
    #[serde(alias = "book_id")]
    book_url: String,
    revision: u64,
    href: String,
}

/// 选漫画封面：只能是章节里的真实页，或根目录的独立封面页。
async fn save_comic_cover(
    State(s): State<AppState>,
    u: AuthUser,
    Json(q): Json<ComicCoverBody>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let book_url = q.book_url.trim();
    if book_url.is_empty() {
        return Err(AppError::BadRequest("book_url 不能为空".into()));
    }
    let (meta, href) = edit::set_comic_cover(&s.store(), book_url, q.revision, &q.href)
        .await
        .map_err(edit_error)?;
    let local = comic::local_image_url_v(&Store::book_id(book_url), &href, meta.revision);
    Ok(Json(json!({
        "ok": true,
        "revision": meta.revision,
        "cover": {
            "href": href,
            "media_type": comic::page_mime(&href),
            "url": local,
        },
    })))
}

#[derive(Deserialize)]
struct PageBody {
    #[serde(alias = "book_id")]
    book_url: String,
    chapter_url: String,
    href: String,
    revision: u64,
    mime: String,
    data: String,
}

/// 换漫画单页：保持页序号，只替换文件与页表。
async fn save_page(
    State(s): State<AppState>,
    u: AuthUser,
    Json(q): Json<PageBody>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let book_url = q.book_url.trim();
    let chapter_url = q.chapter_url.trim();
    if book_url.is_empty() || chapter_url.is_empty() || q.href.trim().is_empty() {
        return Err(AppError::BadRequest(
            "book_url / chapter_url / href 不能为空".into(),
        ));
    }
    let data = decode_image(&q.data)?;
    let (meta, page) = edit::replace_page(
        &s.store(),
        book_url,
        chapter_url,
        q.href.trim(),
        q.revision,
        &q.mime,
        &data,
    )
    .await
    .map_err(edit_error)?;
    refresh_usage(&s, book_url).await;
    Ok(Json(json!({
        "ok": true,
        "revision": meta.revision,
        "page": {
            "href": page.href,
            "mime": page.mime,
            "width": page.width,
            "height": page.height,
            "bytes": page.bytes,
        },
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_fetch::MockImageFetcher;
    use std::sync::Arc;

    #[tokio::test]
    async fn fetch_remote_cover_uses_injected_fetcher() {
        let mock = Arc::new(MockImageFetcher {
            image: vec![9, 8, 7],
            mime: "image/webp".into(),
            ..Default::default()
        });
        let (mime, data) = fetch_remote_cover(
            mock.as_ref(),
            "https://img.test/cover.webp",
            "https://a.test/book",
        )
        .await
        .expect("mock cover");
        assert_eq!(mime, "image/webp");
        assert_eq!(data, vec![9, 8, 7]);
        assert_eq!(mock.fetched.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn fetch_remote_cover_reports_fetcher_error() {
        let mock = Arc::new(MockImageFetcher {
            error: Some("boom".into()),
            ..Default::default()
        });
        let err = fetch_remote_cover(
            mock.as_ref(),
            "https://img.test/cover.webp",
            "https://a.test/book",
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("封面下载失败"), "{err}");
        assert_eq!(mock.fetched.lock().unwrap().len(), 1);
    }
}
