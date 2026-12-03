//! 正文（章节内容）加载用例。
//!
//! SPA 的 `/api/book/content` 与 `/k` 的阅读页曾各写一份「书目录 -> 本地只读
//! -> 回源 -> 落盘」编排，且 `/k` 漏掉了书籍作用域状态与可注入 fetcher。
//! 这里统一为 [`load_chapter`]：调用方只负责鉴权、展示与错误文案，抓取与落盘
//! 的差异通过 [`ChapterRequest`] 显式表达。

use sqlx::SqlitePool;

use crate::entities::{BookChapter, BookContent, BookSource};
use crate::error::AppResult;
use crate::library_store::scope::BookScope;
use crate::service::ingest::save_text_prefer_dir;
use crate::state::AppState;
use crate::web_book::{self, Fetcher};

/// 一次正文加载请求。
pub struct ChapterRequest<'a> {
    /// 书源 URL；`source` 缺失时按它懒加载（本地馆藏不需要）。
    pub source_url: &'a str,
    /// 已加载的书源；`/k` 从目录加载阶段直接传入，SPA 可按需懒加载。
    pub source: Option<&'a BookSource>,
    pub chapter: &'a BookChapter,
    /// 书籍 URL；SPA 的老客户端可能只传章节 URL。
    pub book_url: Option<&'a str>,
    pub chapter_url: &'a str,
    /// 并发合并键；`None` 表示不合并。
    pub inflight_key: Option<String>,
}

/// 加载结果：本地馆藏尚未下载完成时由调用方决定提示方式。
pub enum ChapterLoad {
    LocalOnly,
    Loaded(BookContent),
}

/// 目录命中直接返回；否则在 local-only / inflight 闸门后回源并落盘。
pub async fn load_chapter(
    state: &AppState,
    pool: &SqlitePool,
    fetcher: &dyn Fetcher,
    req: ChapterRequest<'_>,
) -> AppResult<ChapterLoad> {
    let book_url = req.book_url.map(str::trim).filter(|s| !s.is_empty());
    let dir_content = match book_url {
        Some(book_url) => {
            match crate::ebook_source::load_dir_content(
                &state.store(),
                &state.library,
                book_url,
                req.chapter_url,
            )
            .await
            {
                Ok(v) => v,
                Err(err) => {
                    tracing::warn!(
                        book_url,
                        url = %req.chapter_url,
                        error = %err,
                        "read chapter from dir failed; falling back to cache"
                    );
                    None
                }
            }
        }
        None => None,
    };
    let mut content = match dir_content {
        Some(c) => c,
        None => {
            // 新馆藏只读本地：缺章直接返回「尚未完成」，不回源抓正文。
            if let Some(book_url) = book_url {
                if crate::library::is_local_only(&state.library, book_url).await {
                    return Ok(ChapterLoad::LocalOnly);
                }
            }
            // 同键并发未命中只抓取一次：等待者拿到闸门后先重查目录。
            let _flight = match req.inflight_key.as_deref() {
                Some(key) => Some(crate::inflight::acquire(key).await),
                None => None,
            };
            let retry = match book_url {
                Some(book_url) => crate::ebook_source::load_dir_content(
                    &state.store(),
                    &state.library,
                    book_url,
                    req.chapter_url,
                )
                .await
                .unwrap_or(None),
                None => None,
            };
            match retry {
                Some(c) => c,
                None => {
                    // 真正触发抓取时才记一次 miss；并发等待者只记 hit，命中率不被稀释。
                    crate::cache_metrics::record_miss();
                    let loaded;
                    let source = match req.source {
                        Some(source) => source,
                        None => {
                            loaded = crate::routes::sources::load_source(
                                &state.shared,
                                req.source_url,
                            )
                            .await?;
                            &loaded
                        }
                    };
                    let mut c =
                        fetch_content(pool, fetcher, source, req.chapter, book_url).await?;
                    if c.book_url.trim().is_empty() {
                        if let Some(bu) = book_url {
                            c.book_url = bu.to_string();
                        }
                    }
                    if c.url.trim().is_empty() {
                        c.url = req.chapter_url.to_string();
                    }
                    // 书目录是正文唯一副本；目录里还没有这一章时只返回本次结果，不落盘。
                    save_text_prefer_dir(&state.store(), &state.library, &c, Some(source))
                        .await?;
                    c
                }
            }
        }
    };
    if content.content_type.trim().is_empty() {
        content.content_type = "text".into();
    }
    Ok(ChapterLoad::Loaded(content))
}

/// 回源抓取一章正文（文本或图片列表），并持久化书源作用域状态。
async fn fetch_content(
    pool: &SqlitePool,
    fetcher: &dyn Fetcher,
    source: &BookSource,
    chapter: &BookChapter,
    book_url: Option<&str>,
) -> AppResult<BookContent> {
    let mut chapter = chapter.clone();
    if chapter
        .book_url
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        chapter.book_url = book_url.map(str::to_string);
    }
    let store = match chapter.book_url.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(bu) => {
            let key = web_book::book_key(source, bu);
            Some(BookScope::load(pool, &key).await)
        }
        None => None,
    };
    let book_store = store.as_ref().map(BookScope::store);
    let mut c = if source.book_source_type == 2 {
        // 漫画源：只抽图片列表，content 置空以保持字段类型不变
        let imgs = web_book::chapter_images_book(fetcher, source, &chapter, book_store).await?;
        BookContent {
            book_url: chapter.book_url.clone().unwrap_or_default(),
            url: chapter.url.clone(),
            title: chapter.title.clone(),
            content: Some(String::new()),
            chapter_index: chapter.index,
            content_type: "image".into(),
            images_json: Some(serde_json::to_string(&imgs)?),
            ..Default::default()
        }
    } else {
        web_book::chapter_content_book(fetcher, source, &chapter, book_store).await?
    };
    c.origin = source.book_source_url.clone();
    if let Some(st) = &store {
        st.flush().await;
    }
    Ok(c)
}

/// 章节 URL 反查书籍 URL（`library_chapters.url` 是章节地址，`book_url` 是书籍地址）。
/// 老客户端只传 `chapter_url` 时，路由用它补齐书籍作用域。
pub async fn book_url_for_chapter(pool: &SqlitePool, chapter_url: &str) -> Option<String> {
    sqlx::query_scalar("SELECT book_url FROM library_chapters WHERE url = ?1 AND book_url <> '' LIMIT 1")
        .bind(chapter_url)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
}

/// 从目录缓存取章节标题；缺失或空串返回 `None`。
pub async fn chapter_title(pool: &SqlitePool, chapter_url: &str) -> Option<String> {
    sqlx::query_scalar("SELECT title FROM library_chapters WHERE url = ?1 LIMIT 1")
        .bind(chapter_url)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .filter(|s: &String| !s.trim().is_empty())
}

/// 付费/会员标记；章节不存在时按 `(false, false)` 处理。
pub async fn chapter_flags(pool: &SqlitePool, chapter_url: &str) -> (bool, bool) {
    sqlx::query_as("SELECT is_pay, is_vip FROM library_chapters WHERE url = ?1 LIMIT 1")
        .bind(chapter_url)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .unwrap_or((false, false))
}
