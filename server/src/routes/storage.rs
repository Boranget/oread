//! 存储与缓存维护（仅管理员）。
//!
//! 合并采购单/临时缓存页后保留的唯一“监控入口”：显示临时层、磁盘水位与各类
//! 暂存目录的占用，并提供一个只清理过期/残留数据的按钮。这里**不碰**永久馆藏、
//! 修复备份（`.repair/history`）和回收站（`trash`）。

use std::path::Path;
use std::time::{Duration, SystemTime};

use axum::{
    extract::State,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};

use crate::auth::{ensure_admin, AuthUser};
use crate::error::AppResult;
use crate::state::AppState;

const IMPORT_STAGE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const EXPORT_FILE_TTL: Duration = Duration::from_secs(60 * 60);

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/library/storage", get(storage))
        .route("/api/library/storage/clean", post(clean))
}

#[derive(Default, Debug, Clone, Copy)]
struct Usage {
    entries: u64,
    bytes: u64,
}

async fn dir_usage(path: &Path) -> Usage {
    let mut out = Usage::default();
    let Ok(mut rd) = tokio::fs::read_dir(path).await else {
        return out;
    };
    while let Ok(Some(entry)) = rd.next_entry().await {
        out.entries += 1;
        let Ok(meta) = entry.metadata().await else {
            continue;
        };
        if meta.is_file() {
            out.bytes += meta.len();
        } else if meta.is_dir() {
            out.bytes += subtree_bytes(&entry.path()).await;
        }
    }
    out
}

async fn subtree_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            let Ok(meta) = entry.metadata().await else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

fn bucket(label: &str, usage: Usage, cleanable: bool) -> Value {
    json!({
        "label": label,
        "entries": usage.entries,
        "bytes": usage.bytes,
        "cleanable": cleanable,
    })
}

async fn storage(State(s): State<AppState>, u: AuthUser) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let store = s.store();
    let st = crate::library::stats(&s.library, &store, s.cfg.library_temp_ttl_secs).await;
    let root = store.root();
    let free = crate::library::free_bytes(Path::new(&s.cfg.data_dir));
    let floor = s.cfg.library_disk_floor_bytes;

    let imports = dir_usage(&root.join(crate::library_store::IMPORT_DIR)).await;
    let repair_jobs = dir_usage(&root.join(".repair/jobs")).await;
    let agent = dir_usage(&root.join(".repair/agent")).await;
    let exports = dir_usage(&Path::new(&s.cfg.data_dir).join("exports")).await;
    let history = dir_usage(&root.join(".repair/history")).await;
    let trash = dir_usage(&root.join(crate::library_store::TRASH_DIR)).await;

    Ok(Json(json!({
        "ok": true,
        "temp": {
            "books": st.temp_books,
            "bytes": st.temp_bytes,
            "expired_books": st.temp_expired_books,
            "ttl_days": s.cfg.library_temp_ttl_secs / 86_400,
        },
        "disk": {
            "free_bytes": free,
            "free_mb": free.map(|b| b / (1024 * 1024)),
            "floor_bytes": floor,
            "floor_mb": floor / (1024 * 1024),
            "paused": free.map(|f| f < floor).unwrap_or(false),
        },
        "cleanable": [
            bucket("导入暂存", imports, true),
            bucket("修复暂存", repair_jobs, true),
            bucket("AI 修复令牌", agent, true),
            bucket("导出残留", exports, true),
        ],
        "protected": [
            bucket("修复备份", history, false),
            bucket("回收站", trash, false),
        ],
    })))
}

/// 四个暂存目录的当前实际占用，用于计算清理前后差值。
async fn cleanable_bytes(root: &Path, data_dir: &Path) -> u64 {
    let mut total = 0;
    for dir in [
        root.join(crate::library_store::IMPORT_DIR),
        root.join(".repair/jobs"),
        root.join(".repair/agent"),
        data_dir.join("exports"),
    ] {
        total += subtree_bytes(&dir).await;
    }
    total
}

async fn clean(State(s): State<AppState>, u: AuthUser) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let store = s.store();
    let data_dir = Path::new(&s.cfg.data_dir);
    let before = cleanable_bytes(store.root(), data_dir).await;

    // 1. 过期临时缓存：先删 DB 行，再把目录移进回收站（与 /library/temp/clean 同口径）。
    let outcome =
        crate::library::cleanup_temp_books(&s.library, s.cfg.library_temp_ttl_secs).await?;
    let mut trashed = 0u64;
    for book_url in &outcome.books {
        match store.move_to_trash(book_url).await {
            Ok(true) => trashed += 1,
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(book = %book_url, error = %e, "move expired book dir to trash failed")
            }
        }
    }

    // 2. 过期导入暂存（24h）、修复暂存（24h）、AI 令牌（过期 7 天）、导出文件（1h）。
    crate::library_store::import::prune_stages(&store, IMPORT_STAGE_TTL).await;
    crate::library_store::repair::prune_jobs(&store).await;
    crate::library_store::repair::prune_agent_sessions(&store).await;
    prune_export_files(&data_dir.join("exports"), EXPORT_FILE_TTL).await;
    let after = cleanable_bytes(store.root(), data_dir).await;

    Ok(Json(json!({
        "ok": true,
        "temp_books": outcome.report.books,
        "trashed": trashed,
        "bytes_freed": before.saturating_sub(after),
    })))
}

/// 导出文件是按用户在 `<data>/exports/<uid>/` 下平铺的；只清 1 小时前的文件，
/// 不动仍可能被正在下载的响应读取的临时文件。
async fn prune_export_files(root: &Path, max_age: Duration) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            let Ok(meta) = entry.metadata().await else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let stale = meta
                .modified()
                .map(|t| SystemTime::now().duration_since(t).unwrap_or_default() > max_age)
                .unwrap_or(false);
            if stale {
                let _ = tokio::fs::remove_file(entry.path()).await;
            }
        }
    }

    // 顺手移除已经清空的用户目录，避免统计里一直显示“有目录但 0 字节”。
    if let Ok(mut rd) = tokio::fs::read_dir(root).await {
        while let Ok(Some(entry)) = rd.next_entry().await {
            let Ok(meta) = entry.metadata().await else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            let empty = match tokio::fs::read_dir(entry.path()).await {
                Ok(mut d) => d.next_entry().await.map(|v| v.is_none()).unwrap_or(false),
                Err(_) => false,
            };
            if empty {
                let _ = tokio::fs::remove_dir(entry.path()).await;
            }
        }
    }
}
