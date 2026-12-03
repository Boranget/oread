//! 一本书的跨请求状态作用域（book 变量 + cache）的持久化端口。
//!
//! `web_book` 只在抓取过程中把 `@put` / `cache.put` 的快照登记到 [`BookStore`]；
//! 本模块负责按 `book_key` 预载与落库，调用方只持有 [`BookScope`]，
//! 不再接触 `BookChange` / `take_changes` 三段式。
//!
//! 存储是用户库：`book_vars` / `book_cache` 属于书源登录态，共享会串账号。

use std::collections::HashMap;
use std::ops::Deref;

use sqlx::SqlitePool;

use crate::web_book::{self, BookStore};

/// cache 默认有效期：10 分钟（与上游 CacheManager 的内存缓存同量级）。
const BOOK_CACHE_TTL_MS: i64 = 10 * 60 * 1000;
/// 单本书变量 JSON 上限 64 KiB，超限截断并告警。
const BOOK_VARS_MAX_BYTES: usize = 64 * 1024;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 请求级的 book 状态容器 + 持久化落点。
///
/// 通过 [`Deref`] 暴露 [`BookStore`]，可直接作为 `Option<&BookStore>` 的来源
/// 传给 `web_book` 的抓取函数。
pub struct BookScope {
    pool: SqlitePool,
    store: BookStore,
}

impl BookScope {
    /// 预载单本书的持久化变量与未过期 cache。
    pub async fn load(pool: &SqlitePool, key: &str) -> Self {
        let (vars, cache) = load_seed(pool, key).await;
        let store = BookStore::new();
        store.seed(key.to_string(), vars, cache);
        Self {
            pool: pool.clone(),
            store,
        }
    }

    /// 不预载任何书：供搜索等「边跑边登记、按需落库」的共享作用域。
    pub fn shared(pool: SqlitePool) -> Self {
        Self {
            pool,
            store: BookStore::new(),
        }
    }

    /// 底层抓取容器，供 `web_book` 函数使用。
    pub fn store(&self) -> &BookStore {
        &self.store
    }

    /// 把自上次 `flush` 以来的增量落库；失败只记日志，不影响主结果。
    pub async fn flush(&self) {
        persist_book_changes(&self.pool, self.store.take_changes()).await;
    }
}

impl Deref for BookScope {
    type Target = BookStore;

    fn deref(&self) -> &Self::Target {
        &self.store
    }
}

/// 预载一本书的跨请求状态：持久化变量 + 未过期的 cache。
async fn load_seed(
    pool: &SqlitePool,
    key: &str,
) -> (HashMap<String, String>, HashMap<String, String>) {
    let vars_json: Option<String> =
        sqlx::query_scalar("SELECT vars_json FROM book_vars WHERE book_key = ?1")
            .bind(key)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    let vars = vars_json
        .and_then(|s| serde_json::from_str::<HashMap<String, String>>(&s).ok())
        .unwrap_or_default();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT cache_key, value FROM book_cache WHERE book_key = ?1 AND expires_at > ?2",
    )
    .bind(key)
    .bind(now_ms())
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    (vars, rows.into_iter().collect())
}

/// 把编排层收集到的增量落库（UPSERT 语义；失败只记日志，不影响主结果）。
async fn persist_book_changes(pool: &SqlitePool, changes: Vec<web_book::BookChange>) {
    let now = now_ms();
    for ch in changes {
        if let Some(vars) = ch.vars {
            let mut json = serde_json::to_string(&vars).unwrap_or_else(|_| "{}".into());
            if json.len() > BOOK_VARS_MAX_BYTES {
                // 超限：按键名排序后保留尽可能多的项（不产生非法 JSON）
                let mut keys: Vec<&String> = vars.keys().collect();
                keys.sort();
                let mut kept = serde_json::Map::new();
                for k in keys {
                    kept.insert(k.clone(), serde_json::Value::String(vars[k].clone()));
                    if serde_json::to_string(&kept)
                        .map(|s| s.len())
                        .unwrap_or(usize::MAX)
                        > BOOK_VARS_MAX_BYTES
                    {
                        kept.remove(k);
                        break;
                    }
                }
                json = serde_json::to_string(&kept).unwrap_or_else(|_| "{}".into());
                tracing::warn!(
                    book_key = %ch.key,
                    bytes = json.len(),
                    limit = BOOK_VARS_MAX_BYTES,
                    "book vars truncated"
                );
            }
            if let Err(e) = sqlx::query(
                "INSERT INTO book_vars (book_key, vars_json, updated_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(book_key) DO UPDATE SET vars_json = excluded.vars_json, \
                 updated_at = excluded.updated_at",
            )
            .bind(&ch.key)
            .bind(&json)
            .bind(now)
            .execute(pool)
            .await
            {
                tracing::warn!(error = %e, "save book vars failed");
            }
        }
        for (ck, cv) in ch.cache_upserts {
            if let Err(e) = sqlx::query(
                "INSERT INTO book_cache (book_key, cache_key, value, expires_at) \
                 VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT(book_key, cache_key) DO UPDATE SET value = excluded.value, \
                 expires_at = excluded.expires_at",
            )
            .bind(&ch.key)
            .bind(&ck)
            .bind(&cv)
            .bind(now + BOOK_CACHE_TTL_MS)
            .execute(pool)
            .await
            {
                tracing::warn!(error = %e, "save book cache failed");
            }
        }
        for ck in ch.cache_deletes {
            if let Err(e) =
                sqlx::query("DELETE FROM book_cache WHERE book_key = ?1 AND cache_key = ?2")
                    .bind(&ch.key)
                    .bind(&ck)
                    .execute(pool)
                    .await
            {
                tracing::warn!(error = %e, "delete book cache failed");
            }
        }
    }
}
