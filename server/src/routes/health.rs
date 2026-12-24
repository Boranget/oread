//! 只读运行指标：RSS、打开的数据库数、正文缓存占用、JS 规则耗时。
//!
//! 不引入任何额外依赖：Linux 读 `/proc/self/statm`，Windows 走 kernel32 的
//! `GetProcessMemoryInfo`（std FFI），其他平台返回 `null` 并在字段中标注。

use std::collections::HashMap;

use axum::{extract::State, Json};
use serde_json::json;
use sqlx::SqlitePool;

use crate::auth::{AuthUser, UserDb};
use crate::error::AppResult;
use crate::state::AppState;

const MB: u64 = 1024 * 1024;

pub async fn simple() -> &'static str {
    "ok"
}

/// 进程 RSS（字节）
#[cfg(target_os = "linux")]
pub fn rss_bytes() -> Option<u64> {
    // statm: size resident shared text lib data dt（单位：页）
    let raw = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident: u64 = raw.split_whitespace().nth(1)?.parse().ok()?;
    Some(resident * 4096)
}

#[cfg(windows)]
pub fn rss_bytes() -> Option<u64> {
    #[repr(C)]
    #[allow(non_snake_case)]
    struct ProcessMemoryCounters {
        cb: u32,
        PageFaultCount: u32,
        PeakWorkingSetSize: usize,
        WorkingSetSize: usize,
        QuotaPeakPagedPoolUsage: usize,
        QuotaPagedPoolUsage: usize,
        QuotaPeakNonPagedPoolUsage: usize,
        QuotaNonPagedPoolUsage: usize,
        PagefileUsage: usize,
        PeakPagefileUsage: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
    }
    // GetProcessMemoryInfo 位于 psapi.dll，需单独链接
    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(
            process: isize,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    let mut c = ProcessMemoryCounters {
        cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
        PageFaultCount: 0,
        PeakWorkingSetSize: 0,
        WorkingSetSize: 0,
        QuotaPeakPagedPoolUsage: 0,
        QuotaPagedPoolUsage: 0,
        QuotaPeakNonPagedPoolUsage: 0,
        QuotaNonPagedPoolUsage: 0,
        PagefileUsage: 0,
        PeakPagefileUsage: 0,
    };
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    if ok == 0 {
        None
    } else {
        Some(c.WorkingSetSize as u64)
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn rss_bytes() -> Option<u64> {
    None
}

/// 进程累计写盘字节数；Linux 读 `/proc/self/io`，其他平台返回 `null`。
#[cfg(target_os = "linux")]
pub fn disk_write_bytes() -> Option<u64> {
    let raw = std::fs::read_to_string("/proc/self/io").ok()?;
    raw.lines()
        .find_map(|line| line.strip_prefix("write_bytes:")?.trim().parse().ok())
}

#[cfg(not(target_os = "linux"))]
pub fn disk_write_bytes() -> Option<u64> {
    None
}

/// 按书占用（前 5 本），用于定位馆藏空间被谁占住。
/// 直接读 `library_books` 的冗余统计，避免每次健康检查都扫整张正文表。
/// 书名不在库里（目录即书），由调用方按 `book_url` 从书目录/索引补。
async fn cache_usage_by_book(pool: &SqlitePool) -> Vec<(String, i64)> {
    sqlx::query_as(
        "SELECT book_url, (content_bytes + image_bytes) AS total \
         FROM library_books WHERE (content_bytes + image_bytes) > 0 \
         ORDER BY total DESC LIMIT 5",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

/// 用户库里记过的书名：书目录没有元数据时兜底（例如旧缓存只留了 OPF 占位标题）。
async fn user_book_titles(pool: &SqlitePool, urls: &[String]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if urls.is_empty() {
        return out;
    }
    let placeholders = vec!["?"; urls.len()].join(",");
    let sql = format!(
        "SELECT book_url, name FROM book_meta \
         WHERE book_url IN ({placeholders}) AND name IS NOT NULL AND trim(name) <> ''"
    );
    let mut q = sqlx::query_as::<_, (String, String)>(&sql);
    for url in urls {
        q = q.bind(url);
    }
    if let Ok(rows) = q.fetch_all(pool).await {
        for (url, name) in rows {
            if !crate::library_store::meta::is_placeholder(&name, &url) {
                out.insert(url, name);
            }
        }
    }
    out
}

fn base_metrics(state: &AppState) -> serde_json::Value {
    let rss = rss_bytes();
    let disk_write = disk_write_bytes();
    let (js_last, js_max) = crate::rule_engine::js_metrics();
    let (img_bytes, img_items, img_limit) = crate::image_cache::stats();
    let img_hits = crate::image_cache::hit_stats();
    let cache = crate::cache_metrics::stats();
    json!({
        // 当前运行的服务版本，前端设置页直接展示
        "version": env!("CARGO_PKG_VERSION"),
        "rss_bytes": rss,
        "rss_mb": rss.map(|b| (b as f64 / MB as f64 * 100.0).round() / 100.0),
        // 进程累计写盘字节（Linux；其他平台为 null）
        "disk_write_bytes": disk_write,
        "disk_write_mb": disk_write.map(|b| (b as f64 / MB as f64 * 100.0).round() / 100.0),
        "open_user_dbs": state.user_pools.lock().map(|c| c.len()).unwrap_or(0),
        // 容量上限已废弃：馆藏永久保存，只报实际占用（见下方 cache.bytes）。
        "js": {
            "enabled": state.cfg.js_enabled,
            "last_ms": js_last,
            "max_ms": js_max,
            "budget_ms": state.cfg.js_timeout_ms,
        },
        "http": {
            "concurrency": state.cfg.http_concurrency,
            "timeout_secs": state.cfg.http_timeout_secs,
            "max_body_mb": state.cfg.http_max_body_bytes / (1024 * 1024),
        },
        // 搜索调度的真实生效值（与启动日志 `search budgets resolved` 同源）：
        // 单源预算按 scope 分档（curated 8s / all 5s）；整批预算按 scope 分档；源级并发槽按 scope 分池。
        "search": {
            "per_source_secs": state.cfg.search_timeout_secs,
            "per_source_ms": state.cfg.search_timeout_secs * 1000,
            "all_per_source_secs": state.cfg.search_all_timeout_secs,
            "all_per_source_ms": state.cfg.search_all_timeout_secs * 1000,
            "total_curated_secs": state.cfg.search_curated_budget_secs,
            "total_all_secs": state.cfg.search_all_budget_secs,
            "source_slots": state.cfg.http_concurrency,
            "all_source_slots": state.cfg.search_all_slots,
            "comic_slots": (state.cfg.http_concurrency / 4).max(1),
            "comic_slots_all": (state.cfg.search_all_slots / 4).max(1),
            // 每源在飞上限：书源未声明 concurrentRate 时的默认值，1–8。
            "source_concurrency_default": state.cfg.source_concurrency_default,
            "source_concurrency_min": crate::config::SOURCE_CONCURRENCY_MIN,
            "source_concurrency_max": crate::config::SOURCE_CONCURRENCY_MAX,
            // 按源限流导致的等待次数 / 累计等待毫秒（进程生命周期内累计）。
            "source_limit_waits": crate::req::source_limit_metrics().0,
            "source_limit_wait_ms": crate::req::source_limit_metrics().1,
            // 服务端书名包含过滤：raw/kept/dropped 为进程内累计，
            // 用于判断过滤是否过狠（每响应明细见 5.2/5.6 的 title_filter 字段）。
            "title_filter": crate::title_filter::metrics(),
        },
        // 正文缓存命中/落库/淘汰计数（进程生命周期内累计，仅用于观察与调参）
        "content_cache": {
            "hits": cache.hits,
            "misses": cache.misses,
            "hit_rate": cache.hit_rate(),
            "saves": cache.saves,
            "evictions": cache.evictions,
            "evicted_rows": cache.evicted_rows,
        },
        // 图片代理进程内 LRU（与正文缓存分开，但同属缓存预算）
        "image_cache": {
            "bytes": img_bytes,
            "mb": (img_bytes as f64 / MB as f64 * 100.0).round() / 100.0,
            "items": img_items,
            "limit_mb": img_limit / (1024 * 1024),
            "hits": img_hits.hits,
            "misses": img_hits.misses,
            "hit_rate": img_hits.hit_rate(),
        },
    })
}

/// 公开健康检查：仅进程级只读指标（不含任何用户数据），部署探活可直接轮询。
pub async fn healthz(State(state): State<AppState>) -> Json<serde_json::Value> {
    let mut v = base_metrics(&state);
    if let Some(obj) = v.as_object_mut() {
        obj.insert("ok".into(), json!(true));
    }
    Json(v)
}

/// 需要登录：在公开指标上追加馆藏占用（全局共享，不设上限，只做监控）。
pub async fn healthz_user(
    State(state): State<AppState>,
    u: AuthUser,
    db: UserDb,
) -> AppResult<Json<serde_json::Value>> {
    let stats = crate::library::stats(
        &state.library,
        &state.store(),
        state.cfg.library_temp_ttl_secs,
    )
    .await;
    let books = cache_usage_by_book(&state.library).await;
    // 书名只存在书目录里（library.db 不存），批量取一次，避免逐本打开目录。
    let book_urls: Vec<String> = books.iter().map(|(url, _)| url.clone()).collect();
    let mut titles = crate::library_store::meta::titles(&state.store(), &book_urls).await;
    // 书目录缺书名时再用当前账号书库里的名字兜底，避免占用榜回退成 URL/哈希。
    let missing: Vec<String> = book_urls
        .iter()
        .filter(|url| !titles.contains_key(*url))
        .cloned()
        .collect();
    titles.extend(user_book_titles(&db.0, &missing).await);
    // 正文 + 持久化漫画图片（进程内 LRU 单独列在 image_cache_bytes）
    let bytes = stats.total_bytes;
    let mut v = base_metrics(&state);
    if let Some(obj) = v.as_object_mut() {
        obj.insert("ok".into(), json!(true));
        // 存储位置只对管理员暴露：普通读者不需要知道服务器绝对路径。
        if u.role == "admin" {
            let root = std::path::Path::new(&state.cfg.data_dir);
            let p = |path: std::path::PathBuf| path.to_string_lossy().to_string();
            obj.insert(
                "storage".into(),
                json!({
                    "data_dir": p(root.to_path_buf()),
                    "library_dir": p(root.join("library")),
                    "index_db": p(root.join("library").join("index.db")),
                    "shared_db": p(root.join("shared.db")),
                    "users_dir": p(root.join("users")),
                    "exports_dir": p(root.join("exports")),
                }),
            );
        }
        obj.insert(
            "cache".into(),
            json!({
                "bytes": bytes,
                "mb": (bytes as f64 / MB as f64 * 100.0).round() / 100.0,
                "rows": stats.content_rows,
                "image_rows": stats.image_rows,
                // 分层监控：馆藏永久保存，临时缓存按 TTL 回收
                "collection": {
                    "books": stats.collection_books,
                    "chapters": stats.collection_chapters,
                    "bytes": stats.collection_bytes,
                    "mb": (stats.collection_bytes as f64 / MB as f64 * 100.0).round() / 100.0,
                },
                "temp": {
                    "books": stats.temp_books,
                    "chapters": stats.temp_chapters,
                    "bytes": stats.temp_bytes,
                    "mb": (stats.temp_bytes as f64 / MB as f64 * 100.0).round() / 100.0,
                    "expired_books": stats.temp_expired_books,
                    "ttl_days": state.cfg.library_temp_ttl_secs / 86_400,
                },
                "books_total": stats.collection_books + stats.temp_books,
                // 图片缓存计入占用统计（进程级，所有用户共享）
                "image_cache_bytes": crate::image_cache::stats().0,
                "total_bytes": bytes + crate::image_cache::stats().0 as i64,
                // 前 5 本按占用降序，便于定位空间被谁占住
                "books": books
                    .iter()
                    .map(|(url, bytes)| json!({
                        "book_url": url,
                        "name": titles.get(url).cloned().unwrap_or_default(),
                        "bytes": bytes,
                    }))
                    .collect::<Vec<_>>(),
            }),
        );
    }
    Ok(Json(v))
}
