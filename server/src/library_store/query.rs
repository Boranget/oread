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
