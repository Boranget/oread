//! 目录（TOC）加载用例。
//!
//! 三条入口曾各复制一份「目录即书 -> DB 缓存 -> 回源」编排：
//! `routes::books_info::toc`（SPA）、`routes::kindle_shelf::ensure_chapters`（/k）
//! 与 `library_worker::ensure_chapters`（后台整本下载）。这里收敛为一份实现，
//! 用 [`TocPolicy`] 表达各入口的差异（缓存 TTL、替换规则、分卷、降级等）。

use sqlx::SqlitePool;

use crate::entities::{Book, BookChapter, BookSource};
use crate::error::{AppError, AppResult};
use crate::library_store::scope::BookScope;
use crate::routes::books::{
    book_name_of, load_any_chapters, load_book_meta, load_cached_chapters, save_book_meta,
    save_chapters, sync_total_chapter_num,
};
use crate::state::AppState;
use crate::web_book;

/// 调用方差异的显式策略。
#[derive(Debug, Clone)]
pub struct TocPolicy {
    /// 回源失败时是否用「忽略 TTL 的旧目录」兜底。
    pub fallback_to_stale: bool,
    /// 目录标题是否应用替换规则（由调用方结合请求参数与账号设置解析）。
    pub use_replace: bool,
    /// 是否补充分卷标题（`volume_title`）。
    pub enrich_volumes: bool,
    /// 目录即书命中时，用馆藏书源合成并校正漫画/正文类型（`/k`）。
    pub composite_dir_source: bool,
    /// `true` 只认 TTL 内的缓存；`false` 认任意旧目录（后台整本下载）。
    pub fresh_cache_only: bool,
    /// 回源前先抓一次详情页补 `toc_url`（`/k` 的历史行为）。
    pub fetch_info_before_toc: bool,
    /// 回源时把已存书目的书名/作者/目录地址带进解析上下文。
    pub hydrate_book_from_meta: bool,
    /// 回源时把书源地址/名称写进解析上下文。
    pub book_origin: bool,
}

impl TocPolicy {
    /// SPA 目录：保留原行为——TTL 缓存、可套替换规则、补分卷、旧目录降级。
    pub fn spa(use_replace: bool) -> Self {
        Self {
            fallback_to_stale: true,
            use_replace,
            enrich_volumes: true,
            composite_dir_source: false,
            fresh_cache_only: true,
            fetch_info_before_toc: false,
            hydrate_book_from_meta: false,
            book_origin: false,
        }
    }

    /// `/k` 目录：不套替换、不补分卷，但补总章节数与旧目录降级；
    /// 目录即书命中时合成馆藏书源，便于阅读页按类型选正文/漫画路径。
    pub fn kindle() -> Self {
        Self {
            fallback_to_stale: true,
            use_replace: false,
            enrich_volumes: false,
            composite_dir_source: true,
            fresh_cache_only: true,
            fetch_info_before_toc: true,
            hydrate_book_from_meta: false,
            book_origin: true,
        }
    }

    /// 后台整本下载：不关心 TTL，只要有目录就继续；目录本身不需要替换/分卷。
    pub fn worker() -> Self {
        Self {
            fallback_to_stale: true,
            use_replace: false,
            enrich_volumes: false,
            composite_dir_source: false,
            fresh_cache_only: false,
            fetch_info_before_toc: false,
            hydrate_book_from_meta: true,
            book_origin: true,
        }
    }
}

/// 共享目录加载入口：目录即书 -> DB 缓存 -> 回源。
///
/// 命中缓存或回源成功后统一 `sync_toc`（写入书目录/OPF）与
/// `sync_total_chapter_num`（书架进度用）；回源失败按策略降级到旧目录。
pub async fn load_toc(
    state: &AppState,
    pool: &SqlitePool,
    source_url: &str,
    book_url: &str,
    policy: TocPolicy,
) -> AppResult<(BookSource, Vec<BookChapter>)> {
    match crate::ebook_source::load_dir_toc(&state.store(), book_url).await {
        Ok(Some(chapters)) if !chapters.is_empty() => {
            let source = dir_source(state, source_url, book_url, &policy).await;
            let _ = sync_total_chapter_num(&state.library, pool, book_url, chapters.len() as i64)
                .await;
            let chapters =
                apply_output_policy(state, pool, source_url, book_url, chapters, &policy).await;
            return Ok((source, chapters));
        }
        Ok(_) => {}
        Err(err) => {
            tracing::warn!(book = %book_url, error = %err, "read toc from dir failed");
        }
    }

    let source = state.sources.load(source_url).await?;
    let cached = if policy.fresh_cache_only {
        load_cached_chapters(&state.library, book_url, state.cfg.toc_ttl_secs).await?
    } else {
        load_any_chapters(&state.library, book_url).await?
    };
    let chapters = match cached {
        Some(chapters) => {
            sync_book_toc(&state.library, &state.store(), book_url, &chapters).await;
            let _ =
                sync_total_chapter_num(&state.library, pool, book_url, chapters.len() as i64).await;
            chapters
        }
        None => fetch_and_store(state, pool, &source, book_url, &policy).await?,
    };
    let chapters =
        apply_output_policy(state, pool, source_url, book_url, chapters, &policy).await;
    Ok((source, chapters))
}

/// 目录即书命中时的书源：拿不到书源（本地馆藏）就合成「馆藏」。
async fn dir_source(
    state: &AppState,
    source_url: &str,
    book_url: &str,
    policy: &TocPolicy,
) -> BookSource {
    let comic = matches!(state.store().open_comic(book_url).await, Ok(Some(_)));
    match state.sources.load(source_url).await {
        Ok(mut source) => {
            if policy.composite_dir_source {
                source.book_source_type = if comic { 2 } else { 1 };
            }
            source
        }
        Err(_) => BookSource {
            book_source_url: source_url.to_string(),
            book_source_name: "馆藏".into(),
            book_source_type: if comic { 2 } else { 1 },
            ..Default::default()
        },
    }
}

/// 回源抓取并落库（DB 目录 + 书目录 + 总章节数）。
async fn fetch_and_store(
    state: &AppState,
    pool: &SqlitePool,
    source: &BookSource,
    book_url: &str,
    policy: &TocPolicy,
) -> AppResult<Vec<BookChapter>> {
    let meta = load_book_meta(&state.store(), &state.library, pool, book_url).await?;
    let mut book = Book {
        book_url: book_url.to_string(),
        toc_url: meta.as_ref().and_then(|m| m.toc_url.clone()),
        ..Default::default()
    };
    if policy.book_origin {
        book.origin = Some(source.book_source_url.clone());
        book.origin_name = Some(source.book_source_name.clone());
        book.book_source_type = source.book_source_type;
    }
    if policy.hydrate_book_from_meta {
        if let Some(m) = &meta {
            book.name = m.name.clone();
            book.author = m.author.clone();
        }
    }
    if policy.fetch_info_before_toc {
        // 补详情拿 tocUrl（字面量 URL 的情况也要先走 book_info）
        web_book::book_info(source, &mut book).await?;
        save_book_meta(&state.store(), &state.library, pool, &book).await?;
    }

    let key = web_book::book_key(source, &book.book_url);
    let store = BookScope::load(pool, &key).await;
    let result = web_book::chapter_list_book(
        state.fetcher.as_ref(),
        source,
        &book,
        Some(store.store()),
    )
    .await;
    store.flush().await;
    let chapters = match result {
        Ok(chapters) => chapters,
        Err(err) => {
            if policy.fallback_to_stale {
                match load_any_chapters(&state.library, book_url).await? {
                    Some(chapters) => {
                        tracing::warn!(
                            book = %book_url,
                            error = %err,
                            "toc fetch failed; serving cached toc"
                        );
                        return Ok(chapters);
                    }
                    None => return Err(AppError::from(err)),
                }
            }
            return Err(AppError::from(err));
        }
    };

    save_toc(&state.library, &state.store(), pool, book_url, &chapters).await?;
    Ok(chapters)
}

/// 目录写入口：DB 目录 + 书目录（OPF/oread.json）+ 总章节数。
///
/// 所有入口（SPA、`/k`、后台 worker、批量刷新、入馆预估）都走这里，
/// 避免「DB 有目录、目录书没有」或 `total_chapter_num` 漂移的半状态。
pub async fn save_toc(
    library: &SqlitePool,
    store: &crate::library_store::Store,
    pool: &SqlitePool,
    book_url: &str,
    chapters: &[BookChapter],
) -> AppResult<()> {
    save_chapters(library, book_url, chapters).await?;
    sync_book_toc(library, store, book_url, chapters).await;
    let _ = sync_total_chapter_num(library, pool, book_url, chapters.len() as i64).await;
    Ok(())
}

/// 把目录同步进书目录；失败只记日志，读路径仍可回退 DB。
async fn sync_book_toc(
    library: &SqlitePool,
    store: &crate::library_store::Store,
    book_url: &str,
    chapters: &[BookChapter],
) {
    if chapters.is_empty() {
        return;
    }
    if let Err(err) = crate::library_store::write::sync_toc(library, store, book_url, chapters).await
    {
        tracing::warn!(book = %book_url, error = %err, "sync toc to book dir failed");
    }
}

/// 分卷分组：分卷行用自己的标题，普通章节继承最近的前置分卷标题。
pub(crate) fn enrich_volumes(chapters: &mut [BookChapter]) {
    let mut current: Option<String> = None;
    for c in chapters.iter_mut() {
        if c.is_volume {
            current = c.title.clone();
            c.volume_title = c.title.clone();
        } else {
            c.volume_title = current.clone();
        }
    }
}

/// 替换规则与分卷标题等「展示层」处理；缓存始终保留原文。
async fn apply_output_policy(
    state: &AppState,
    pool: &SqlitePool,
    source_url: &str,
    book_url: &str,
    mut chapters: Vec<BookChapter>,
    policy: &TocPolicy,
) -> Vec<BookChapter> {
    if policy.use_replace && !chapters.is_empty() {
        let book_name = book_name_of(&state.store(), &state.library, book_url)
            .await
            .unwrap_or_default();
        let mut cleaned: Vec<String> = chapters
            .iter()
            .map(|c| c.title.clone().unwrap_or_default())
            .collect();
        crate::routes::replace::purify_titles(pool, &book_name, source_url, &mut cleaned).await;
        for (c, t) in chapters.iter_mut().zip(cleaned) {
            // 错误/空标题保持原样，避免把 None 变成空串
            if c.title
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
            {
                c.title = Some(t);
            }
        }
    }
    if policy.enrich_volumes {
        enrich_volumes(&mut chapters);
    }
    chapters
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn test_state(sources: Arc<dyn crate::source_store::SourceRegistry>) -> AppState {
        let library = sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap();
        AppState {
            shared: sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap(),
            library_repo: crate::state::default_library_repo(&library),
            library,
            cfg: crate::config::Config::from_env(),
            user_pools: Default::default(),
            fetcher: Arc::new(crate::web_book::ReqFetcher::new()),
            images: crate::image_fetch::default_image_fetcher(),
            sources,
        }
    }

    #[tokio::test]
    async fn dir_source_uses_injected_registry() {
        let registry = Arc::new(crate::source_store::MockSourceRegistry {
            sources: vec![BookSource {
                book_source_url: "https://toc-src.test".into(),
                book_source_name: "注入源".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let state = test_state(registry.clone());
        let mut policy = TocPolicy::spa(false);
        policy.composite_dir_source = false;
        let source = dir_source(
            &state,
            "https://toc-src.test",
            "https://toc-inject.test/book",
            &policy,
        )
        .await;
        assert_eq!(source.book_source_name, "注入源");
        assert_eq!(
            registry.loads.lock().unwrap().as_slice(),
            ["https://toc-src.test".to_string()]
        );
    }

    #[tokio::test]
    async fn dir_source_falls_back_when_registry_has_no_source() {
        let state = test_state(Arc::new(crate::source_store::MockSourceRegistry::default()));
        let mut policy = TocPolicy::spa(false);
        policy.composite_dir_source = false;
        let source = dir_source(
            &state,
            "https://missing.test",
            "https://toc-inject.test/book",
            &policy,
        )
        .await;
        assert_eq!(source.book_source_url, "https://missing.test");
        assert_eq!(source.book_source_name, "馆藏");
    }
}
