use axum::{
    routing::{get, post},
    Router,
};
use serde::Deserialize;

use crate::models::BookshelfItem;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/bookshelf", get(list).post(add).delete(remove))
        .route("/api/bookshelf/batch", post(batch))
        .route(
            "/api/bookshelf/progress",
            get(get_progress).post(set_progress),
        )
}

#[derive(Deserialize)]
pub struct AddQ {
    book_id: String,
    source_id: Option<String>,
    name: Option<String>,
    author: Option<String>,
    cover: Option<String>,
}
#[derive(Deserialize)]
pub struct BookIdQ {
    book_id: String,
}
#[derive(Deserialize)]
pub struct ShelfQ {
    book_id: Option<String>,
}
#[derive(Deserialize)]
pub struct ProgressQ {
    book_id: String,
    chapter_index: Option<i64>,
    position: Option<f64>,
    total_chapters: Option<i64>,
    /// 跨端阅读位置（块 + 条目 + 块内偏移）；旧客户端不传时保持 `None`。
    #[serde(default)]
    anchor: Option<crate::reading_anchor::ReadingAnchor>,
}

/// 书架列表 SQL。`position` 必须显式 `CAST(... AS REAL)`：`COALESCE(rp.position, 0)`
/// 在无进度记录时会得到 SQLite INTEGER，而结构体字段是 f64，sqlx 严格解码会报
/// `mismatched types` 把整个列表打成 500（验收 P0）。
/// 总章节数优先 `book_meta.total_chapter_num`，为 0 时回退 `book_stats.total_chapters`。
pub(crate) const SHELF_LIST_SQL: &str = "SELECT bs.book_id, COALESCE(bm.name, bs.title) as title, \
     COALESCE(bm.author, bs.author) as author, COALESCE(bm.cover_url, bs.cover) as cover, \
     bs.source_id, \
     COALESCE(rp.chapter_index, 0) as chapter_index, CAST(COALESCE(rp.position, 0) AS REAL) as position, \
     rp.anchor_block, rp.anchor_item, rp.anchor_offset, \
     COALESCE(NULLIF(bm.total_chapter_num, 0), bst.total_chapters, 0) as total_chapter_num, \
     COALESCE(NULLIF(bm.total_chapter_num, 0), bst.total_chapters, 0) as total_chapters, \
     CASE WHEN COALESCE(NULLIF(bm.total_chapter_num, 0), bst.total_chapters, 0) > 0 \
          THEN MIN(100.0, (COALESCE(rp.chapter_index, 0) \
               + MIN(1.0, MAX(0.0, CAST(COALESCE(rp.position, 0) AS REAL)))) * 100.0 \
               / COALESCE(NULLIF(bm.total_chapter_num, 0), bst.total_chapters, 0)) \
          ELSE 0.0 END as reading_progress, \
     bs.added_at, rp.updated_at as last_read_at \
     FROM bookshelf bs \
     LEFT JOIN book_meta bm ON bs.book_id = bm.book_url \
     LEFT JOIN book_stats bst ON bs.book_id = bst.book_id \
     LEFT JOIN reading_progress rp ON bs.book_id = rp.book_id \
     ORDER BY COALESCE(rp.updated_at, bs.added_at) DESC";

/// 书架去重：同一本书常从多个书源加入，`book_id` 不同但书名/作者相同。
///
/// 列表已按最近阅读/加入排序，保留首次出现（最近使用）的一条；后续重复项若带封面
/// 而保留项没有，则把封面补上。作者归一化会去掉「著 / 作者 / 编著」等后缀，
/// 避免同一作者因书源写法不同而漏判。
pub(crate) fn dedup_shelf(rows: &mut Vec<BookshelfItem>) {
    use std::collections::HashMap;
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    let mut out: Vec<BookshelfItem> = Vec::with_capacity(rows.len());
    for row in rows.drain(..) {
        let title = norm_text(row.title.as_deref().unwrap_or(""));
        if title.is_empty() {
            out.push(row);
            continue;
        }
        let key = (title, norm_author(row.author.as_deref().unwrap_or("")));
        if let Some(&idx) = seen.get(&key) {
            let kept = &mut out[idx];
            let kept_cover = kept.cover.as_deref().map(str::trim).unwrap_or("");
            let new_cover = row.cover.as_deref().map(str::trim).unwrap_or("");
            if kept_cover.is_empty() && !new_cover.is_empty() {
                kept.cover = row.cover;
            }
            continue;
        }
        seen.insert(key, out.len());
        out.push(row);
    }
    *rows = out;
}

fn norm_text(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn norm_author(s: &str) -> String {
    let mut a = norm_text(s);
    for suffix in ["作者", "编著", "主编", "著", "编", "译"] {
        if let Some(rest) = a.strip_suffix(suffix) {
            a = rest.trim_end().to_string();
            break;
        }
    }
    a
}

#[path = "bookshelf_entries.rs"]
mod entries;
pub use entries::*;
#[path = "bookshelf_batch.rs"]
mod batch;
pub use batch::*;
#[path = "bookshelf_progress.rs"]
mod progress;
pub use progress::*;

#[cfg(test)]
#[path = "bookshelf_tests.rs"]
mod tests;
