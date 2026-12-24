//! 馆藏采购单的后台执行器：入馆后由服务端整本下载正文，不依赖前端保持页面。
//!
//! 设计要点：
//! - **低优先级**：独立通道，默认 1 个任务并发（`LIBRARY_JOB_PARALLEL`），
//!   每任务 3 章并发（`LIBRARY_JOB_CHAPTER_PARALLEL`），交互阅读不受影响。
//! - **可续跑**：每章状态落在 `library_job_items`，进程重启后 `running` 任务回到队列。
//! - **磁盘安全阀**：剩余空间低于 `LIBRARY_DISK_FLOOR_MB`（默认 1 GiB）时暂停，
//!   等空间恢复后继续；交互阅读照常可用。
//! - **可取消**：每章开始前查一次任务状态，`cancelled` 立即停止。

use std::sync::Arc;
use std::time::Duration;

use futures::stream::{self, StreamExt};
use sqlx::SqlitePool;

use crate::entities::BookChapter;
use crate::library::{self, JobRow};
use crate::state::AppState;

/// 单章内图片下载并发。与章节并发相乘后仍远低于交互阅读的优先级。
const IMAGE_PARALLEL: usize = 3;
/// 单章漫画下载到内存的上限；超过则整章失败，避免一次任务把内存吃光。
const IMAGE_CHAPTER_MAX_BYTES: usize = 256 * 1024 * 1024;

/// 下载完成、尚未写进书目录的一张漫画图。
struct FetchedImage {
    data: Vec<u8>,
    mime: String,
    width: Option<u32>,
    height: Option<u32>,
}

/// 空闲时的轮询间隔。
const IDLE_POLL: Duration = Duration::from_secs(5);
/// 磁盘不足时的重试间隔。
const DISK_WAIT: Duration = Duration::from_secs(60);
/// 临时缓存 TTL 清理周期。
const CLEANUP_EVERY: Duration = Duration::from_secs(3600);
/// 入馆 rename 失败后的重试周期。
const PROMOTE_RETRY: Duration = Duration::from_secs(60);

/// 启动后台执行器与定期清理任务。进程生命周期内常驻。
pub fn spawn(state: AppState) {
    for idx in 0..state.cfg.library_job_parallel {
        let st = state.clone();
        tokio::spawn(async move {
            worker_loop(st, idx).await;
        });
    }
    let st = state.clone();
    tokio::spawn(async move {
        cleanup_loop(st).await;
    });
    let st = state.clone();
    tokio::spawn(async move {
        promote_loop(st).await;
    });
}

async fn worker_loop(state: AppState, idx: usize) {
    loop {
        match library::next_queued_job(&state.library).await {
            Ok(Some(job)) => {
                // 书源冷却时不占着通道硬跑：把任务推到冷却结束，先处理别的书。
                if let Some(until) = cooling_until(&state, &job.source).await {
                    match library::defer_job(&state.library, &job.id, until).await {
                        Ok(true) => {
                            tracing::info!(
                                worker = idx,
                                job = %job.id,
                                source = %job.source,
                                until,
                                "library job deferred: source cooling"
                            );
                        }
                        Ok(false) => tokio::time::sleep(IDLE_POLL).await,
                        Err(e) => {
                            tracing::warn!(job = %job.id, error = %e, "defer library job failed");
                            tokio::time::sleep(IDLE_POLL).await;
                        }
                    }
                    continue;
                }
                if let Ok(true) = library::claim_job(&state.library, &job.id).await {
                    tracing::info!(
                        worker = idx,
                        job = %job.id,
                        book = %job.book_url,
                        "library job started"
                    );
                    let outcome = run_job(&state, &job).await;
                    match outcome {
                        Ok(status) => {
                            if status != library::JOB_CANCELLED {
                                if let Err(e) =
                                    library::finish_job(&state.library, &job.id, status, None).await
                                {
                                    tracing::warn!(job = %job.id, error = %e, "finish job failed");
                                }
                            }
                            tracing::info!(worker = idx, job = %job.id, status, "library job finished");
                        }
                        Err(e) => {
                            let msg = format!("{e}");
                            tracing::warn!(worker = idx, job = %job.id, error = %msg, "library job failed");
                            let _ = library::finish_job(
                                &state.library,
                                &job.id,
                                library::JOB_FAILED,
                                Some(&msg),
                            )
                            .await;
                        }
                    }
                    continue;
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e, "poll library jobs failed"),
        }
        tokio::time::sleep(IDLE_POLL).await;
    }
}

async fn cleanup_loop(state: AppState) {
    loop {
        tokio::time::sleep(CLEANUP_EVERY).await;
        match library::cleanup_temp_books(&state.library, state.cfg.library_temp_ttl_secs).await {
            Ok(r) if r.report.books > 0 => {
                let mut trashed = 0u64;
                for book_url in &r.books {
                    match state.store().move_to_trash(book_url).await {
                        Ok(true) => trashed += 1,
                        Ok(false) => {}
                        Err(e) => {
                            tracing::warn!(book = %book_url, error = %e, "trash expired book dir failed")
                        }
                    }
                }
                tracing::info!(
                    books = r.report.books,
                    trashed,
                    bytes = r.report.bytes,
                    "library temp cache cleaned"
                );
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "library temp cleanup failed"),
        }
    }
}

/// 入馆时目录 rename 可能被占用（Windows 阅读器/杀软）；标记文件在这里被重试。
async fn promote_loop(state: AppState) {
    loop {
        tokio::time::sleep(PROMOTE_RETRY).await;
        match state.store().retry_pending_promotions().await {
            Ok(0) => {}
            Ok(n) => tracing::info!(books = n, "pending library promotions completed"),
            Err(e) => tracing::warn!(error = %e, "retry pending promotions failed"),
        }
    }
}

/// 书源冷却结束时间（epoch ms）；不在冷却中返回 `None`。
async fn cooling_until(state: &AppState, source: &str) -> Option<i64> {
    if source.trim().is_empty() {
        return None;
    }
    let until: Option<i64> =
        sqlx::query_scalar("SELECT cooldown_until FROM source_health WHERE source_url = ?1")
            .bind(source)
            .fetch_optional(&state.shared)
            .await
            .ok()
            .flatten()
            .flatten();
    until.filter(|t| *t > library::now_ms())
}

async fn job_cancelled(state: &AppState, job_id: &str) -> bool {
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM library_jobs WHERE id = ?1")
            .bind(job_id)
            .fetch_optional(&state.library)
            .await
            .ok()
            .flatten();
    matches!(status.as_deref(), Some(library::JOB_CANCELLED) | None)
}

/// 剩余空间不足时等待；返回 false 表示任务已被取消。
async fn wait_for_disk(state: &AppState, job_id: &str) -> bool {
    loop {
        let free = library::free_bytes(std::path::Path::new(&state.cfg.data_dir));
        let ok = free
            .map(|f| f >= state.cfg.library_disk_floor_bytes)
            .unwrap_or(true);
        if ok {
            return true;
        }
        tracing::warn!(
            job = %job_id,
            free_bytes = free,
            floor = state.cfg.library_disk_floor_bytes,
            "library job paused: disk floor reached"
        );
        tokio::time::sleep(DISK_WAIT).await;
        if job_cancelled(state, job_id).await {
            return false;
        }
    }
}

/// 从书源端口读采购单的书源：worker 路径的唯一入口，便于测试注入。
async fn load_job_source(
    sources: &dyn crate::source_store::SourceRegistry,
    id: &str,
) -> anyhow::Result<crate::entities::BookSource> {
    sources
        .load(id)
        .await
        .map_err(|e| anyhow::anyhow!("书源不可用：{e}"))
}

/// 执行一张采购单，返回最终状态（`done` / `partial` / `cancelled`）。
async fn run_job(state: &AppState, job: &JobRow) -> anyhow::Result<&'static str> {
    let source = load_job_source(state.sources.as_ref(), &job.source).await?;
    // 入馆时可能只带了 source：把来源字段补进临时层书目，列表与后续读取才有源可用。
    // 严格本地馆藏不会被写入（见 `ensure_book_source`）。
    library::ensure_book_source(&state.library, &job.book_url, &source).await?;

    // 借书证里的书源登录态（登录态书源也能后台抓）。
    let user_pool: SqlitePool = crate::auth::get_user_pool(state, job.uid)
        .await
        .map_err(|e| anyhow::anyhow!("用户库不可用：{e}"))?;
    let key = crate::web_book::book_key(&source, &job.book_url);
    let store = crate::library_store::scope::BookScope::load(&user_pool, &key).await;

    let chapters = ensure_chapters(state, job, &user_pool).await?;
    if chapters.is_empty() {
        anyhow::bail!("目录为空，无法整本下载");
    }

    // 目录即书：只有真正落进书目录的章节才算已缓存。
    let cached = match crate::library_store::usage::cached_chapter_urls(
        &state.store(),
        &job.book_url,
    )
    .await
    {
        Ok(Some(v)) => v,
        Ok(None) => std::collections::HashSet::new(),
        Err(e) => {
            tracing::warn!(book = %job.book_url, error = %e, "scan cached chapters from dir failed");
            std::collections::HashSet::new()
        }
    };

    let pending: Vec<BookChapter> = chapters
        .iter()
        .filter(|c| !c.is_volume && !cached.contains(&c.url))
        .cloned()
        .collect();
    let total = chapters.iter().filter(|c| !c.is_volume).count() as i64;
    let skipped = total - pending.len() as i64;
    // `done` 只计本次新下载的章节，`skipped` 是开工前已缓存的章节；
    // 前端进度按 `(done + skipped) / total` 计算，两者不能重叠。
    library::update_job_progress(&state.library, &job.id, total, 0, 0, skipped).await?;

    let done = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let failed = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let concurrency = state.cfg.library_job_chapter_parallel.max(1);
    let src_ref = &source;
    let store_ref = store.store();
    let outcomes: Vec<ChapterOutcome> = stream::iter(pending.into_iter().map(|ch| {
        let done = done.clone();
        let failed = failed.clone();
        let cancelled = cancelled.clone();
        async move {
            if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                return ChapterOutcome::Cancelled;
            }
            if !wait_for_disk(state, &job.id).await {
                cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
                return ChapterOutcome::Cancelled;
            }
            if job_cancelled(state, &job.id).await {
                cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
                return ChapterOutcome::Cancelled;
            }
            match fetch_and_store(state, src_ref, store_ref, &job.book_url, &ch).await {
                Ok(()) => {
                    let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    let _ = library::set_job_item(
                        &state.library,
                        &job.id,
                        &ch.url,
                        ch.index,
                        "ok",
                        None,
                    )
                    .await;
                    let _ = library::update_job_progress(
                        &state.library,
                        &job.id,
                        total,
                        n,
                        failed.load(std::sync::atomic::Ordering::Relaxed),
                        skipped,
                    )
                    .await;
                    ChapterOutcome::Ok
                }
                Err(e) => {
                    let msg = format!("{e}");
                    let n = failed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    let _ = library::set_job_item(
                        &state.library,
                        &job.id,
                        &ch.url,
                        ch.index,
                        "failed",
                        Some(&msg),
                    )
                    .await;
                    let _ = library::update_job_progress(
                        &state.library,
                        &job.id,
                        total,
                        done.load(std::sync::atomic::Ordering::Relaxed),
                        n,
                        skipped,
                    )
                    .await;
                    ChapterOutcome::Failed
                }
            }
        }
    }))
    .buffer_unordered(concurrency)
    .collect()
    .await;

    store.flush().await;

    if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(library::JOB_CANCELLED);
    }
    let failed_n = outcomes
        .iter()
        .filter(|o| matches!(o, ChapterOutcome::Failed))
        .count();
    // 封面也是「入馆即本地」的一部分：章节全下完但封面没落盘，任务仍是 partial。
    let cover_ok = ensure_cover(state, job, &source).await;
    // 目录是权威：按书目录重算占用。
    if let Err(e) =
        crate::library_store::usage::refresh_rollup(&state.library, &state.store(), &job.book_url)
            .await
    {
        tracing::warn!(book = %job.book_url, error = %e, "refresh usage failed");
    }
    if failed_n == 0 && cover_ok {
        // 全部本地化后才清来源：失败时保留，重试任务还要用。
        clear_source_info(state, &job.book_url).await;
        Ok(library::JOB_DONE)
    } else {
        Ok(library::JOB_PARTIAL)
    }
}

/// 确保书源封面已落进书目录。返回 false 表示有封面 URL 但没下载成功。
///
/// 管理员换过的封面是权威：目录里已有封面就直接跳过，不覆盖。
async fn ensure_cover(
    state: &AppState,
    job: &JobRow,
    source: &crate::entities::BookSource,
) -> bool {
    let cover: Option<String> =
        sqlx::query_scalar("SELECT cover_url FROM library_books WHERE book_url = ?1")
            .bind(&job.book_url)
            .fetch_optional(&state.library)
            .await
            .ok()
            .flatten()
            .flatten();
    let Some(cover) = cover
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
    else {
        return true;
    };
    if has_local_cover(state, &job.book_url).await {
        return true;
    }
    match crate::library_store::write::ingest_cover(
        &state.store(),
        &job.book_url,
        Some(&cover),
        source,
    )
    .await
    {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!(
                book = %job.book_url,
                cover = %cover,
                error = %e,
                "ingest cover failed; job stays partial"
            );
            false
        }
    }
}

async fn has_local_cover(state: &AppState, book_url: &str) -> bool {
    if let Ok(Some(opened)) = state.store().open_book(book_url).await {
        if let Some(cover) = &opened.meta.cover {
            if crate::library_store::safe_join(&opened.dir.join("OEBPS"), &cover.href)
                .map(|path| path.is_file())
                .unwrap_or(false)
            {
                return true;
            }
        }
    }
    if let Ok(Some(opened)) = state.store().open_comic(book_url).await {
        if let Some(href) = opened.meta.cover.as_deref() {
            if crate::library_store::safe_join(&opened.dir, href)
                .map(|path| path.is_file())
                .unwrap_or(false)
            {
                return true;
            }
        }
    }
    false
}

/// 严格本地化完成后清掉来源字段；`book_url` 作为稳定主键保留。
async fn clear_source_info(state: &AppState, book_url: &str) {
    let result = sqlx::query(
        "UPDATE library_books SET cover_url = NULL, toc_url = NULL, \
            origin = NULL, origin_name = NULL \
         WHERE book_url = ?1 AND tier = 'collection' AND local_only = 1",
    )
    .bind(book_url)
    .execute(&state.library)
    .await;
    if let Err(e) = result {
        tracing::warn!(book = %book_url, error = %e, "clear source info failed");
    }
}

enum ChapterOutcome {
    Ok,
    Failed,
    Cancelled,
}

/// 目录：与 SPA / `/k` 共用 [`crate::service::toc::load_toc`]。
///
/// 后台不关心 TTL：只要有目录（书目录或 DB）就直接用，没有才回源；回源失败
/// 允许旧目录降级。替换规则与分卷标题只影响展示，后台不套。
async fn ensure_chapters(
    state: &AppState,
    job: &JobRow,
    user_pool: &SqlitePool,
) -> anyhow::Result<Vec<BookChapter>> {
    let (_source, chapters) = crate::service::toc::load_toc(
        state,
        user_pool,
        &job.source,
        &job.book_url,
        crate::service::toc::TocPolicy::worker(),
    )
    .await?;
    Ok(chapters)
}

/// 抓一章并落馆藏。空正文/零图按失败处理（不把空白固化进馆藏）。
async fn fetch_and_store(
    state: &AppState,
    source: &crate::entities::BookSource,
    store: &crate::web_book::BookStore,
    book_url: &str,
    chapter: &BookChapter,
) -> anyhow::Result<()> {
    if source.book_source_type == 2 {
        return fetch_comic(state, source, store, book_url, chapter).await;
    }
    let mut c =
        crate::web_book::chapter_content_book(state.fetcher.as_ref(), source, chapter, Some(store))
            .await?;
    if c.book_url.trim().is_empty() {
        c.book_url = book_url.to_string();
    }
    if c.url.trim().is_empty() {
        c.url = chapter.url.clone();
    }
    c.origin = source.book_source_url.clone();
    c.chapter_index = chapter.index;
    if crate::service::ingest::content_is_empty(&c) {
        anyhow::bail!("正文为空");
    }
    // 目录优先：正文写进书目录成功后不再往 `library_content` 写同一份。
    crate::service::ingest::save_text_prefer_dir(&state.store(), &state.library, &c, Some(source))
        .await?;
    Ok(())
}

/// 漫画章节：抓图片清单 + 下载整章图片，直接写进书目录（`oread.json` 页表）。
///
/// 书目录是唯一副本：图片下载完整后交给 `save_comic_pages`，不写任何旧缓存表。
/// 任何一张图抓取失败/超限/缺页时整章失败，不写页表，下次任务会再试；
/// 不再保留「只留清单、在线兜底」的半本地状态。
async fn fetch_comic(
    state: &AppState,
    source: &crate::entities::BookSource,
    store: &crate::web_book::BookStore,
    book_url: &str,
    chapter: &BookChapter,
) -> anyhow::Result<()> {
    let mut imgs: crate::web_book::ChapterImages =
        crate::web_book::chapter_images_book(state.fetcher.as_ref(), source, chapter, Some(store))
            .await?;
    if imgs.images.is_empty() {
        anyhow::bail!("图片列表为空");
    }

    let max_body = state.cfg.image_max_body_bytes.max(1024);
    let pages = fetch_comic_images(
        state.images.clone(),
        max_body,
        source,
        book_url,
        chapter,
        &mut imgs,
    )
    .await?;
    match crate::library_store::write::save_comic_pages(
        &state.store(),
        book_url,
        &chapter.url,
        &pages,
    )
    .await
    {
        Ok(true) => {
            // 页表已完整落盘，这一章离线可读；统计按目录重算。
            if let Err(e) = crate::library_store::usage::refresh_rollup(
                &state.library,
                &state.store(),
                book_url,
            )
            .await
            {
                tracing::warn!(book = %book_url, error = %e, "refresh comic usage failed");
            }
        }
        // 书目录还没建（TOC 未同步）：图片只在内存里，下次任务重下。
        Ok(false) => {
            tracing::warn!(book = %book_url, chapter = %chapter.url, "book dir not ready; comic pages discarded")
        }
        Err(e) => {
            tracing::warn!(book = %book_url, chapter = %chapter.url, error = %e, "write comic pages to dir failed")
        }
    }
    Ok(())
}

/// 抓取本章图片清单对应的字节（worker 路径；注入 `ImageFetcher` 便于测试）。
async fn fetch_comic_images(
    images: std::sync::Arc<dyn crate::image_fetch::ImageFetcher>,
    max_body: usize,
    source: &crate::entities::BookSource,
    book_url: &str,
    chapter: &BookChapter,
    imgs: &mut crate::web_book::ChapterImages,
) -> anyhow::Result<Vec<crate::library_store::write::ComicPageInput>> {
    let referer = chapter.url.clone();
    let outcomes: Vec<(usize, anyhow::Result<Option<FetchedImage>>)> =
        stream::iter(imgs.images.iter().cloned().enumerate().map(|(i, img)| {
            let referer = referer.clone();
            let images = images.clone();
            async move {
                if img.url.trim().is_empty() {
                    return (i, Ok(None));
                }
                match images
                    .fetch(source, &img.url, Some(&referer), max_body)
                    .await
                {
                    Ok(f) => (
                        i,
                        Ok(Some(FetchedImage {
                            data: f.data,
                            mime: f.mime,
                            width: f.width,
                            height: f.height,
                        })),
                    ),
                    Err(e) => (i, Err(e)),
                }
            }
        }))
        .buffer_unordered(IMAGE_PARALLEL)
        .collect()
        .await;

    // 按清单顺序回填，`buffer_unordered` 的完成顺序不可靠。
    let mut fetched: Vec<Option<FetchedImage>> = (0..imgs.images.len()).map(|_| None).collect();
    let mut failed = 0usize;
    let mut total_bytes = 0usize;
    for (i, outcome) in outcomes {
        match outcome {
            Ok(Some(img)) => {
                total_bytes = total_bytes.saturating_add(img.data.len());
                let im = &mut imgs.images[i];
                im.bytes = Some(img.data.len() as u64);
                if im.width.is_none() {
                    im.width = img.width;
                }
                if im.height.is_none() {
                    im.height = img.height;
                }
                fetched[i] = Some(img);
            }
            // 只有空 URL 会走到这里：源页本身没有这一页，跳过即可。
            Ok(None) => {}
            Err(e) => {
                failed += 1;
                tracing::warn!(
                    book = %book_url,
                    chapter = %chapter.url,
                    image = %imgs.images[i].url,
                    error = %e,
                    "library comic image failed"
                );
            }
        }
    }

    if failed > 0 {
        anyhow::bail!("{failed} 张图片下载失败");
    }
    if total_bytes > IMAGE_CHAPTER_MAX_BYTES {
        anyhow::bail!(
            "本章图片总大小超过 {} MiB，未写入书目录",
            IMAGE_CHAPTER_MAX_BYTES / 1024 / 1024
        );
    }
    let mut pages = Vec::with_capacity(imgs.images.len());
    for (img, fetched) in imgs.images.iter().zip(fetched) {
        if img.url.trim().is_empty() {
            continue;
        }
        let Some(fetched) = fetched else {
            // `missing == 0` 时不该发生；防御性跳过，保持整章原子。
            anyhow::bail!("图片尚未下载: {}", img.url);
        };
        pages.push(crate::library_store::write::ComicPageInput {
            data: fetched.data,
            mime: fetched.mime,
            width: fetched.width.or(img.width),
            height: fetched.height.or(img.height),
            // 入馆即本地：页表不再保留书源 URL。
            source_url: None,
        });
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::BookImage;
    use crate::image_fetch::MockImageFetcher;
    use crate::web_book::ChapterImages;
    use std::sync::Arc;

    fn source() -> crate::entities::BookSource {
        crate::entities::BookSource::default()
    }

    fn chapter() -> BookChapter {
        BookChapter {
            url: "https://a.test/c1".into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn fetch_comic_images_uses_injected_fetcher() {
        let mock = Arc::new(MockImageFetcher {
            image: vec![1, 2, 3],
            mime: "image/png".into(),
            ..Default::default()
        });
        let mut imgs = ChapterImages {
            images: vec![BookImage {
                url: "https://img.test/1.png".into(),
                ..Default::default()
            }],
            truncated: false,
        };
        let pages = match fetch_comic_images(
            mock.clone(),
            1024,
            &source(),
            "https://a.test/book",
            &chapter(),
            &mut imgs,
        )
        .await
        {
            Ok(pages) => pages,
            Err(e) => panic!("mock image pages: {e}"),
        };
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].data, vec![1, 2, 3]);
        assert_eq!(pages[0].mime, "image/png");
        assert_eq!(imgs.images[0].bytes, Some(3));
        assert_eq!(mock.fetched.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn fetch_comic_images_propagates_fetcher_error() {
        let mock = Arc::new(MockImageFetcher {
            error: Some("boom".into()),
            ..Default::default()
        });
        let mut imgs = ChapterImages {
            images: vec![BookImage {
                url: "https://img.test/1.png".into(),
                ..Default::default()
            }],
            truncated: false,
        };
        let err = match fetch_comic_images(
            mock.clone(),
            1024,
            &source(),
            "https://a.test/book",
            &chapter(),
            &mut imgs,
        )
        .await
        {
            Ok(_) => panic!("fetch_comic_images should fail"),
            Err(e) => e,
        };
        assert!(err.to_string().contains("图片下载失败"), "{err}");
        assert_eq!(mock.fetched.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn load_job_source_uses_injected_registry() {
        let registry = crate::source_store::MockSourceRegistry {
            sources: vec![crate::entities::BookSource {
                book_source_url: "https://src.test".into(),
                book_source_name: "注入源".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let source = load_job_source(&registry, "https://src.test")
            .await
            .expect("mock source");
        assert_eq!(source.book_source_name, "注入源");
        assert_eq!(
            registry.loads.lock().unwrap().as_slice(),
            ["https://src.test".to_string()]
        );
    }

    #[tokio::test]
    async fn load_job_source_maps_registry_error() {
        let registry = crate::source_store::MockSourceRegistry::default();
        let err = load_job_source(&registry, "https://missing.test")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("书源不可用"), "{err}");
    }
}
