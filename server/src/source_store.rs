//! 书源读取：从 shared 库加载完整规则对象。
//!
//! 从 `routes/sources_core.rs` 抽出，供路由与后台 worker 共用；这样非 HTTP
//! 模块不必再反向依赖 `crate::routes`。

use sqlx::SqlitePool;

use crate::entities::BookSource;
use crate::error::{AppError, AppResult};

/// 从 `rules` / `content` 两列中取可用 JSON。
/// 历史上 upsert 只写 `rules`，而 `get_one` 读 `content`，导致详情永远为空；
/// 这里两列都尝试（优先 `content`），并配合 shared 迁移 0003 回填，兼容旧数据。
pub(crate) fn parse_source_row(
    rules: Option<String>,
    content: Option<String>,
) -> Option<BookSource> {
    for raw in [content, rules].into_iter().flatten() {
        if raw.trim().is_empty() {
            continue;
        }
        if let Ok(s) = serde_json::from_str::<BookSource>(&raw) {
            return Some(s);
        }
    }
    None
}

/// 加载所有书源（含完整规则对象）。Legado 导出用 camelCase，导入时已统一为 snake_case。
/// 类型列（`book_source_type`/`unsupported_type`）与启停列（`enabled`）都以数据库为准覆盖 JSON 里的值，
/// 这样历史存量在迁移回填后无需重写 JSON 就能被正确归类。
///
/// `enabled` 必须取列：迁移（0005 停用 unsupported）和维护脚本只 `UPDATE ... SET enabled=0`，
/// 不会重写 JSON；而 JSON 里 `enabled` 缺失时反序列化默认 `true`（见 entities 的 `default_true`）。
/// 若信任 JSON，列上已停用的源会继续进入聚合搜索（`source_total` 偏大、结果 `origin` 出现停用源）。
pub async fn load_sources(pool: &SqlitePool) -> AppResult<Vec<BookSource>> {
    #[allow(clippy::type_complexity)]
    // 行类型与 SELECT 列一一对应；抽成别名反而在列变更时不易察觉。
    let rows: Vec<(Option<String>, Option<String>, i64, bool, bool)> = sqlx::query_as(
        "SELECT rules, content, book_source_type, unsupported_type, enabled FROM book_sources",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(rules, content, ty, unsupported, enabled)| {
            parse_source_row(rules, content).map(|mut src| {
                src.book_source_type = ty;
                src.unsupported_type = unsupported;
                src.enabled = enabled;
                src
            })
        })
        .collect())
}

/// 按书源 ID（book_source_url）取完整书源。
pub async fn load_source(pool: &SqlitePool, id: &str) -> AppResult<BookSource> {
    #[allow(clippy::type_complexity)] // 行类型与 SELECT 列一一对应；抽成别名反而在列变更时不易察觉。
    let row: Option<(Option<String>, Option<String>, i64, bool, bool)> = sqlx::query_as(
        "SELECT rules, content, book_source_type, unsupported_type, enabled FROM book_sources WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let (rules, content, ty, unsupported, enabled) =
        row.ok_or_else(|| AppError::NotFound("source not found".into()))?;
    let mut src = parse_source_row(rules, content)
        .ok_or_else(|| AppError::NotFound("source not found".into()))?;
    src.book_source_type = ty;
    src.unsupported_type = unsupported;
    src.enabled = enabled;
    Ok(src)
}

// ============ 书源读取端口 ============
//
// 为什么需要端口：`routes/library.rs` 曾反向依赖 `crate::routes::sources::load_source`，
// 让下层服务依赖路由层，测试也无法注入固定书源。这里用 trait 把“读源”收成端口，
// 生产实现只转发到上面的自由函数，不复制 SQL。

use std::future::Future;
use std::pin::Pin;

pub type SourceResult<T> = Pin<Box<dyn Future<Output = AppResult<T>> + Send>>;

/// 书源读取端口：路由与 worker 只依赖这个 trait。
pub trait SourceRegistry: Send + Sync {
    fn load(&self, id: &str) -> SourceResult<BookSource>;
    fn load_all(&self) -> SourceResult<Vec<BookSource>>;
}

/// 生产实现：按 `book_sources` 表现查。
#[derive(Clone)]
pub struct DbSourceRegistry {
    pub pool: SqlitePool,
}

impl DbSourceRegistry {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

impl SourceRegistry for DbSourceRegistry {
    fn load(&self, id: &str) -> SourceResult<BookSource> {
        let pool = self.pool.clone();
        let id = id.to_string();
        Box::pin(async move { load_source(&pool, &id).await })
    }

    fn load_all(&self) -> SourceResult<Vec<BookSource>> {
        let pool = self.pool.clone();
        Box::pin(async move { load_sources(&pool).await })
    }
}

/// 测试替身：返回固定书源集合，并记录 `load` 的每次入参。
#[cfg(test)]
#[derive(Default)]
pub struct MockSourceRegistry {
    pub sources: Vec<BookSource>,
    pub loads: std::sync::Mutex<Vec<String>>,
}

#[cfg(test)]
impl SourceRegistry for MockSourceRegistry {
    fn load(&self, id: &str) -> SourceResult<BookSource> {
        self.loads.lock().unwrap().push(id.to_string());
        let found = self
            .sources
            .iter()
            .find(|s| s.book_source_url == id)
            .cloned();
        let id = id.to_string();
        Box::pin(async move {
            found.ok_or_else(|| AppError::NotFound(format!("source not found: {id}")))
        })
    }

    fn load_all(&self) -> SourceResult<Vec<BookSource>> {
        let all = self.sources.clone();
        Box::pin(async move { Ok(all) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(id: &str) -> BookSource {
        BookSource {
            book_source_url: id.to_string(),
            book_source_name: id.to_string(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn mock_source_registry_returns_seeded_source() {
        let reg = MockSourceRegistry {
            sources: vec![src("https://a.test"), src("https://b.test")],
            ..Default::default()
        };
        let got = reg.load("https://b.test").await.unwrap();
        assert_eq!(got.book_source_name, "https://b.test");
        assert_eq!(reg.load_all().await.unwrap().len(), 2);
        assert_eq!(reg.loads.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn mock_source_registry_errors_on_unknown_id() {
        let reg = MockSourceRegistry::default();
        let err = reg.load("https://missing.test").await.unwrap_err();
        assert!(matches!(err, AppError::NotFound(_)), "got {err:?}");
    }
}
