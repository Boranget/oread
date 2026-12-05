//! 批量查询：按 `book_url` 一次取回馆藏行与标签，避免逐本查询的 N+1。
//!
//! 这里是「多处只读调用方共用」的 SQL 唯一实现：列表页、目录页、OPDS 都走
//! 同一份批处理逻辑，占位符与结果映射保持一致。空输入直接返回空映射。

use std::collections::HashMap;

use sqlx::SqlitePool;

use crate::library::LibraryBook;

/// 按 `book_url` 批量取馆藏行。未落库的 URL 不会出现在结果里。
pub async fn load_books_by_urls(
    pool: &SqlitePool,
    urls: &[String],
) -> anyhow::Result<HashMap<String, LibraryBook>> {
    if urls.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = (1..=urls.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!("SELECT * FROM library_books WHERE book_url IN ({placeholders})");
    let mut query = sqlx::query_as::<_, LibraryBook>(&sql);
    for url in urls {
        query = query.bind(url);
    }
    let rows = query.fetch_all(pool).await?;
    Ok(rows.into_iter().map(|b| (b.book_url.clone(), b)).collect())
}

/// 按 `book_url` 批量取标签。同一本书的标签按 `tag` 升序追加。
pub async fn load_tags_by_urls(
    pool: &SqlitePool,
    urls: &[String],
) -> anyhow::Result<HashMap<String, Vec<String>>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    if urls.is_empty() {
        return Ok(out);
    }
    let placeholders = (1..=urls.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT book_url, tag FROM library_tags WHERE book_url IN ({placeholders}) ORDER BY tag"
    );
    let mut query = sqlx::query_as::<_, (String, String)>(&sql);
    for url in urls {
        query = query.bind(url);
    }
    for (book_url, tag) in query.fetch_all(pool).await? {
        out.entry(book_url).or_default().push(tag);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 端口：列表 / 目录 / OPDS 只依赖 trait，不直接绑连接池，测试可注入 fixture。

use std::future::Future;
use std::pin::Pin;

/// 批量查询端口：生产实现 [`DbLibraryRepo`]，测试实现 [`MockLibraryRepo`]。
pub trait LibraryRepo: Send + Sync {
    fn books_by_urls<'a>(
        &'a self,
        urls: &'a [String],
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<HashMap<String, LibraryBook>>> + Send + 'a>>;

    fn tags_by_urls<'a>(
        &'a self,
        urls: &'a [String],
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<HashMap<String, Vec<String>>>> + Send + 'a>>;
}

/// 生产实现：直接查馆藏库连接池。
#[derive(Clone)]
pub struct DbLibraryRepo {
    pub pool: SqlitePool,
}

impl DbLibraryRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

impl LibraryRepo for DbLibraryRepo {
    fn books_by_urls<'a>(
        &'a self,
        urls: &'a [String],
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<HashMap<String, LibraryBook>>> + Send + 'a>>
    {
        Box::pin(async move { load_books_by_urls(&self.pool, urls).await })
    }

    fn tags_by_urls<'a>(
        &'a self,
        urls: &'a [String],
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<HashMap<String, Vec<String>>>> + Send + 'a>>
    {
        Box::pin(async move { load_tags_by_urls(&self.pool, urls).await })
    }
}

/// 测试替身：只返回预置的行（按入参 URL 过滤）；`error` 非空时两个方法都直接失败。
#[cfg(test)]
pub struct MockLibraryRepo {
    pub books: HashMap<String, LibraryBook>,
    pub tags: HashMap<String, Vec<String>>,
    pub error: Option<String>,
}

#[cfg(test)]
impl Default for MockLibraryRepo {
    fn default() -> Self {
        Self {
            books: HashMap::new(),
            tags: HashMap::new(),
            error: None,
        }
    }
}

#[cfg(test)]
impl MockLibraryRepo {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_book(mut self, book: LibraryBook) -> Self {
        self.books.insert(book.book_url.clone(), book);
        self
    }

    pub fn with_tag(mut self, book_url: &str, tag: &str) -> Self {
        self.tags.entry(book_url.to_string()).or_default().push(tag.to_string());
        self
    }

    pub fn failing(mut self, message: &str) -> Self {
        self.error = Some(message.to_string());
        self
    }
}

#[cfg(test)]
impl LibraryRepo for MockLibraryRepo {
    fn books_by_urls<'a>(
        &'a self,
        urls: &'a [String],
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<HashMap<String, LibraryBook>>> + Send + 'a>>
    {
        let books = self.books.clone();
        let error = self.error.clone();
        Box::pin(async move {
            if let Some(message) = error {
                return Err(anyhow::anyhow!(message));
            }
            Ok(urls
                .iter()
                .filter_map(|url| books.get(url).map(|b| (url.clone(), b.clone())))
                .collect())
        })
    }

    fn tags_by_urls<'a>(
        &'a self,
        urls: &'a [String],
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<HashMap<String, Vec<String>>>> + Send + 'a>>
    {
        let tags = self.tags.clone();
        let error = self.error.clone();
        Box::pin(async move {
            if let Some(message) = error {
                return Err(anyhow::anyhow!(message));
            }
            Ok(urls
                .iter()
                .filter_map(|url| tags.get(url).map(|t| (url.clone(), t.clone())))
                .collect())
        })
    }
}

#[cfg(test)]
mod repo_tests {
    use super::*;

    #[tokio::test]
    async fn mock_library_repo_returns_seeded_tags_only_for_asked_urls() {
        let repo = MockLibraryRepo::new()
            .with_tag("https://a/x", "科幻")
            .with_tag("https://a/x", "连载");
        let urls = vec!["https://a/x".to_string(), "https://a/none".to_string()];
        let tags = repo.tags_by_urls(&urls).await.expect("mock tags");
        assert_eq!(
            tags.get("https://a/x").map(|v| v.as_slice()),
            Some(["科幻".to_string(), "连载".to_string()].as_slice())
        );
        assert!(tags.get("https://a/none").is_none());
    }

    #[tokio::test]
    async fn mock_library_repo_can_fail_on_demand() {
        let repo = MockLibraryRepo::new().failing("library db down");
        let urls = vec!["https://a/x".to_string()];
        let books_err = match repo.books_by_urls(&urls).await {
            Ok(_) => panic!("books_by_urls should fail"),
            Err(e) => e,
        };
        assert!(books_err.to_string().contains("library db down"));
        let tags_err = match repo.tags_by_urls(&urls).await {
            Ok(_) => panic!("tags_by_urls should fail"),
            Err(e) => e,
        };
        assert!(tags_err.to_string().contains("library db down"));
    }

    #[tokio::test]
    async fn db_library_repo_short_circuits_empty_input() {
        let pool = SqlitePool::connect("sqlite::memory:")
            .await
            .expect("in-memory sqlite");
        let repo = DbLibraryRepo::new(pool);
        let empty: Vec<String> = Vec::new();
        assert!(repo.books_by_urls(&empty).await.expect("books").is_empty());
        assert!(repo.tags_by_urls(&empty).await.expect("tags").is_empty());
    }
}
