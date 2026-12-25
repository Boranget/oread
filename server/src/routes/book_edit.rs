//! 管理员书籍信息编辑：读目录视图、换封面、选漫画封面。
//!
//! 正文、章节结构、逐文件编辑等高级入口已下线，改正文/排版统一走修复包工作台。
//! 元数据编辑复用 `POST /api/library/book/meta`（那里会同时写 `content.opf` /
//! `oread.json` 与 `library.db`）。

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

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/library/book/edit", get(edit_view))
        .route("/api/library/book/edit/cover", post(save_cover))
        .route("/api/library/book/edit/comic/cover", post(save_comic_cover))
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

/// 书籍信息视图：目录里的权威元数据 + 封面（漫画另带章节页表，用于选封面）。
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
