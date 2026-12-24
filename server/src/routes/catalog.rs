//! 个人图书馆读接口。
//!
//! 内容层（`library.db`）全局共享，个人状态（阅读状态 / 分组 / 进度）在
//! `users/<uid>.db`。两个库物理分离，因此这里先把个人状态读成内存映射，
//! 再与馆藏行合并、过滤、排序、分页。个人馆藏规模有限，换来的是一套
//! 与落盘结构解耦、无需跨库 ATTACH 的读模型。

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;

use crate::auth::{AuthUser, UserDb};
use crate::error::{AppError, AppResult};
use crate::library::{self, LibraryBook};
use crate::library_query::LibraryRepo;
use crate::library_store::index::{self, IndexRow};
use crate::library_store::{comic as store_comic, meta, Store};
use crate::routes::bookshelf::progress_percent;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/library/catalog", get(catalog))
        .route("/api/library/book", get(book_detail))
        .route("/api/library/facets", get(facets))
        .route("/api/library/home", get(home))
        .route("/api/bookshelf/status", post(set_status))
}

const STATUS_WANT: &str = "want";
const STATUS_READING: &str = "reading";
const STATUS_FINISHED: &str = "finished";

fn valid_status(s: &str) -> bool {
    matches!(s, STATUS_WANT | STATUS_READING | STATUS_FINISHED)
}

fn non_empty(v: Option<&str>) -> Option<String> {
    v.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

// ---------------------------------------------------------------- 用户状态

#[derive(Default)]
struct UserState {
    status: HashMap<String, String>,
    on_shelf: HashSet<String>,
    added_at: HashMap<String, String>,
    /// book_id -> (chapter_index, position, updated_at)
    progress: HashMap<String, (i64, f64, Option<String>)>,
    /// book_id -> total_chapters（book_stats 口径）
    totals: HashMap<String, i64>,
}

async fn load_user_state(pool: &SqlitePool) -> AppResult<UserState> {
    let mut st = UserState::default();

    let statuses: Vec<(String, String)> =
        sqlx::query_as("SELECT book_id, status FROM reading_status")
            .fetch_all(pool)
            .await?;
    st.status.extend(statuses);

    let shelf: Vec<(String, String)> = sqlx::query_as("SELECT book_id, added_at FROM bookshelf")
        .fetch_all(pool)
        .await?;
    for (id, added) in shelf {
        st.added_at.insert(id.clone(), added);
        st.on_shelf.insert(id.clone());
    }

    let progress: Vec<(String, i64, f64, Option<String>)> =
        sqlx::query_as("SELECT book_id, chapter_index, position, updated_at FROM reading_progress")
            .fetch_all(pool)
            .await?;
    for (id, ci, pos, at) in progress {
        st.progress.insert(id, (ci, pos, at));
    }

    let totals: Vec<(String, i64)> =
        sqlx::query_as("SELECT book_id, total_chapters FROM book_stats")
            .fetch_all(pool)
            .await?;
    st.totals.extend(totals);

    Ok(st)
}

/// 「我的」书架状态卡：(在书架, 在读, 已读, 未读)。
///
/// 只统计仍在永久馆藏里的书，与书架页的 `catalog?shelf=1` 同口径；
/// `bookshelf` 里指向已移出馆藏或试读占位的行不参与计数。
fn shelf_counts(user: &UserState, collection_urls: &HashSet<&str>) -> (i64, i64, i64, i64) {
    let shelf_books: Vec<&String> = user
        .on_shelf
        .iter()
        .filter(|id| collection_urls.contains(id.as_str()))
        .collect();
    let shelf = shelf_books.len() as i64;
    let reading = shelf_books
        .iter()
        .filter(|id| user.status.get(id.as_str()).map(String::as_str) == Some(STATUS_READING))
        .count() as i64;
    let finished = shelf_books
        .iter()
        .filter(|id| user.status.get(id.as_str()).map(String::as_str) == Some(STATUS_FINISHED))
        .count() as i64;
    // 未读 = 在书架且没有进入在读/已读（含无状态与历史 want），与 status=none 同口径。
    let unread = shelf - reading - finished;
    (shelf, reading, finished, unread)
}

// ---------------------------------------------------------------- 馆藏行

#[derive(Debug, Clone)]
struct CatalogRow {
    book_url: String,
    name: String,
    author: Option<String>,
    kind: Option<String>,
    book_source_type: i64,
    cover_url: Option<String>,
    origin: Option<String>,
    origin_name: Option<String>,
    language: Option<String>,
    publisher: Option<String>,
    pubdate: Option<String>,
    series_name: Option<String>,
    series_index: Option<f64>,
    total_chapter_num: i64,
    cached_chapters: i64,
    collected_at: Option<i64>,
    tier: String,
}

impl CatalogRow {
    fn from_index(row: &IndexRow, db: Option<&LibraryBook>) -> Self {
        let name = if meta::is_placeholder(&row.title, &row.book_url) {
            meta::UNTITLED.to_string()
        } else {
            row.title.clone()
        };
        let book_id = Store::book_id(&row.book_url);
        let cover_url = row.cover_href.as_deref().map(|href| {
            if row.kind == "comic" {
                store_comic::local_image_url_v(&book_id, href, row.revision)
            } else {
                store_comic::local_image_url_v(&book_id, &format!("OEBPS/{href}"), row.revision)
            }
        });
        let kind = if row.kind.trim().is_empty() {
            None
        } else {
            Some(row.kind.clone())
        };
        Self {
            book_url: row.book_url.clone(),
            name,
            author: row.author.clone(),
            kind,
            book_source_type: db.map(|b| b.book_source_type).unwrap_or_else(|| {
                if row.kind == "comic" {
                    2
                } else {
                    0
                }
            }),
            cover_url,
            origin: db.and_then(|b| b.origin.clone()),
            origin_name: db.and_then(|b| b.origin_name.clone()),
            language: row.language.clone(),
            publisher: row.publisher.clone(),
            pubdate: row.pubdate.clone(),
            series_name: row.series.clone(),
            series_index: row.series_index,
            total_chapter_num: db.map(|b| b.total_chapter_num).unwrap_or(0),
            cached_chapters: db.map(|b| b.cached_chapters).unwrap_or(0),
            collected_at: db.and_then(|b| b.collected_at),
            tier: db
                .map(|b| b.tier.clone())
                .unwrap_or_else(|| row.tier.clone()),
        }
    }
}

fn row_total(row: &CatalogRow, user: &UserState) -> i64 {
    if row.total_chapter_num > 0 {
        row.total_chapter_num
    } else {
        user.totals.get(&row.book_url).copied().unwrap_or(0)
    }
}

fn row_percent(row: &CatalogRow, user: &UserState) -> f64 {
    let (ci, pos) = user
        .progress
        .get(&row.book_url)
        .map(|(ci, pos, _)| (*ci, *pos))
        .unwrap_or((0, 0.0));
    progress_percent(ci, pos, row_total(row, user))
}

fn row_json(row: &CatalogRow, user: &UserState, tags: &[String]) -> serde_json::Value {
    let (ci, pos, last_read) = user
        .progress
        .get(&row.book_url)
        .cloned()
        .unwrap_or((0, 0.0, None));
    let total = row_total(row, user);
    let status = user.status.get(&row.book_url).cloned().unwrap_or_default();
    json!({
        "book_url": row.book_url,
        "name": row.name,
        "author": row.author,
        "kind": row.kind,
        "book_source_type": row.book_source_type,
        "cover_url": row.cover_url,
        "origin": row.origin,
        "origin_name": row.origin_name,
        "language": row.language,
        "publisher": row.publisher,
        "pubdate": row.pubdate,
        "series_name": row.series_name,
        "series_index": row.series_index,
        "total_chapter_num": row.total_chapter_num,
        "cached_chapters": row.cached_chapters,
        "collected_at": row.collected_at,
        "status": status,
        "on_shelf": user.on_shelf.contains(&row.book_url),
        "added_at": user.added_at.get(&row.book_url),
        "chapter_index": ci,
        "position": pos,
        "total_chapters": total,
        "reading_progress": progress_percent(ci, pos, total),
        "last_read_at": last_read,
        "tags": tags,
    })
}

async fn tags_for(
    repo: &dyn LibraryRepo,
    urls: &[String],
) -> AppResult<HashMap<String, Vec<String>>> {
    Ok(repo.tags_by_urls(urls).await?)
}

/// 批量取馆藏状态（来源、占用、时间）；书目字段来自索引。
async fn load_status_by_urls(
    repo: &dyn LibraryRepo,
    urls: &[String],
) -> AppResult<HashMap<String, LibraryBook>> {
    Ok(repo.books_by_urls(urls).await?)
}

/// 当前馆藏的全部行：索引提供书目/排序，`library.db` 提供状态。
async fn catalog_rows(store: &Store, repo: &dyn LibraryRepo) -> AppResult<Vec<CatalogRow>> {
    let index = index::shared(store.root())
        .await
        .map_err(|e| AppError::Internal(format!("打开索引失败：{e}")))?;
    let rows = index
        .rows()
        .await
        .map_err(|e| AppError::Internal(format!("读取索引失败：{e}")))?;
    let urls = rows.iter().map(|r| r.book_url.clone()).collect::<Vec<_>>();
    let dbs = load_status_by_urls(repo, &urls).await?;
    Ok(rows
        .iter()
        .map(|r| CatalogRow::from_index(r, dbs.get(&r.book_url)))
        .collect())
}

/// 按 `book_url` 批量取行，保持入参顺序。
async fn load_rows_by_urls(
    store: &Store,
    repo: &dyn LibraryRepo,
    urls: &[String],
) -> AppResult<HashMap<String, CatalogRow>> {
    let mut out = HashMap::new();
    if urls.is_empty() {
        return Ok(out);
    }
    let dbs = load_status_by_urls(repo, urls).await?;
    let Ok(index) = index::shared(store.root()).await else {
        return Ok(out);
    };
    for url in urls {
        if let Ok(Some(row)) = index.get(url).await {
            out.insert(url.clone(), CatalogRow::from_index(&row, dbs.get(url)));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- 目录

#[derive(Deserialize)]
pub struct CatalogQ {
    /// `all`（默认）/ `want` / `reading` / `finished` / `none`
    pub status: Option<String>,
    pub author: Option<String>,
    pub series: Option<String>,
    pub tag: Option<String>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    pub q: Option<String>,
    /// `1` 只看书架内的书；缺省/空表示全部馆藏
    pub shelf: Option<String>,
    /// `recent`（默认）/ `title` / `author` / `added` / `progress` / `series`
    pub sort: Option<String>,
    pub page: Option<i64>,
    pub limit: Option<i64>,
}

fn status_matches(actual: &str, want: &str) -> bool {
    match want {
        "" | "all" => true,
        // 未读 = 没有阅读状态，或仍停留在历史「想读」；只要没进入在读/已读都算未读
        "none" | "unread" => actual.is_empty() || actual == "want",
        other => actual == other,
    }
}

async fn catalog(
    State(s): State<AppState>,
    u: AuthUser,
    db: UserDb,
    Query(q): Query<CatalogQ>,
) -> AppResult<Json<serde_json::Value>> {
    let limit = q.limit.unwrap_or(24).clamp(1, 200);
    let page = q.page.unwrap_or(1).max(1);
    let sort = q.sort.as_deref().unwrap_or("recent");
    if !matches!(
        sort,
        "recent" | "title" | "author" | "added" | "progress" | "series"
    ) {
        return Err(AppError::BadRequest(
            "sort 只能是 recent/title/author/added/progress/series".into(),
        ));
    }
    let status_filter = q.status.as_deref().unwrap_or("all");
    if !matches!(
        status_filter,
        "all" | "want" | "reading" | "finished" | "none" | "unread"
    ) {
        return Err(AppError::BadRequest(
            "status 只能是 all/want/reading/finished/none/unread".into(),
        ));
    }

    let term = non_empty(q.q.as_deref());
    let author = non_empty(q.author.as_deref());
    let series = non_empty(q.series.as_deref());
    let tag = non_empty(q.tag.as_deref());
    let publisher = non_empty(q.publisher.as_deref());
    let language = non_empty(q.language.as_deref());

    let mut rows = catalog_rows(&s.store(), &*s.library_repo).await?;
    rows.retain(|row| row.tier == "collection");
    if term.is_some()
        || author.is_some()
        || series.is_some()
        || tag.is_some()
        || publisher.is_some()
        || language.is_some()
    {
        let urls = rows.iter().map(|r| r.book_url.clone()).collect::<Vec<_>>();
        let tag_map = tags_for(&*s.library_repo, &urls).await?;
        let term_lc = term.as_deref().map(str::to_lowercase);
        rows.retain(|row| {
            if let Some(term_lc) = term_lc.as_deref() {
                let hit = row.name.to_lowercase().contains(term_lc)
                    || row
                        .author
                        .as_deref()
                        .map(|a| a.to_lowercase().contains(term_lc))
                        .unwrap_or(false)
                    || row
                        .series_name
                        .as_deref()
                        .map(|s| s.to_lowercase().contains(term_lc))
                        .unwrap_or(false)
                    || tag_map
                        .get(&row.book_url)
                        .map(|tags| tags.iter().any(|t| t.to_lowercase().contains(term_lc)))
                        .unwrap_or(false);
                if !hit {
                    return false;
                }
            }
            author
                .as_deref()
                .map(|v| row.author.as_deref() == Some(v))
                .unwrap_or(true)
                && series
                    .as_deref()
                    .map(|v| row.series_name.as_deref() == Some(v))
                    .unwrap_or(true)
                && publisher
                    .as_deref()
                    .map(|v| row.publisher.as_deref() == Some(v))
                    .unwrap_or(true)
                && language
                    .as_deref()
                    .map(|v| row.language.as_deref() == Some(v))
                    .unwrap_or(true)
                && tag
                    .as_deref()
                    .map(|v| {
                        tag_map
                            .get(&row.book_url)
                            .map(|tags| tags.iter().any(|t| t == v))
                            .unwrap_or(false)
                    })
                    .unwrap_or(true)
        });
    }

    let user = load_user_state(&db.0).await?;
    // 只读账号只允许看书架，即使直接调用馆藏接口也只返回已分配的书。
    let shelf_only = u.role == "readonly"
        || matches!(
            non_empty(q.shelf.as_deref()).as_deref(),
            Some("1" | "true" | "yes")
        );

    rows.retain(|row| {
        let status = user
            .status
            .get(&row.book_url)
            .map(String::as_str)
            .unwrap_or("");
        (!shelf_only || user.on_shelf.contains(&row.book_url))
            && status_matches(status, status_filter)
    });

    match sort {
        "title" => rows.sort_by(|a, b| {
            let ka = a.name.to_lowercase();
            let kb = b.name.to_lowercase();
            ka.cmp(&kb).then(a.book_url.cmp(&b.book_url))
        }),
        "author" => rows.sort_by(|a, b| {
            let ka = a.author.as_deref().unwrap_or("").to_lowercase();
            let kb = b.author.as_deref().unwrap_or("").to_lowercase();
            ka.cmp(&kb)
                .then(
                    a.series_index
                        .partial_cmp(&b.series_index)
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
                .then(a.book_url.cmp(&b.book_url))
        }),
        "added" => rows.sort_by(|a, b| {
            b.collected_at
                .unwrap_or(0)
                .cmp(&a.collected_at.unwrap_or(0))
                .then(a.book_url.cmp(&b.book_url))
        }),
        "progress" => rows.sort_by(|a, b| {
            row_percent(b, &user)
                .partial_cmp(&row_percent(a, &user))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.book_url.cmp(&b.book_url))
        }),
        "series" => rows.sort_by(|a, b| {
            let ka = a.series_name.as_deref().unwrap_or("").to_lowercase();
            let kb = b.series_name.as_deref().unwrap_or("").to_lowercase();
            ka.cmp(&kb)
                .then(
                    a.series_index
                        .partial_cmp(&b.series_index)
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
                .then(a.book_url.cmp(&b.book_url))
        }),
        _ => rows.sort_by(|a, b| {
            let ta = user
                .progress
                .get(&a.book_url)
                .and_then(|p| p.2.clone())
                .unwrap_or_default();
            let tb = user
                .progress
                .get(&b.book_url)
                .and_then(|p| p.2.clone())
                .unwrap_or_default();
            tb.cmp(&ta)
                .then(
                    b.collected_at
                        .unwrap_or(0)
                        .cmp(&a.collected_at.unwrap_or(0)),
                )
                .then(a.book_url.cmp(&b.book_url))
        }),
    }

    let total = rows.len() as i64;
    let pages = if total == 0 {
        0
    } else {
        (total + limit - 1) / limit
    };
    let start = ((page - 1) * limit).min(total) as usize;
    let end = (start + limit as usize).min(rows.len());
    let page_rows = &rows[start..end];
    let urls = page_rows
        .iter()
        .map(|r| r.book_url.clone())
        .collect::<Vec<_>>();
    let tag_map = tags_for(&*s.library_repo, &urls).await?;

    let items = page_rows
        .iter()
        .map(|row| {
            let tags = tag_map.get(&row.book_url).cloned().unwrap_or_default();
            row_json(row, &user, &tags)
        })
        .collect::<Vec<_>>();

    Ok(Json(json!({
        "ok": true,
        "items": items,
        "total": total,
        "page": page,
        "pages": pages,
        "limit": limit,
        "sort": sort,
        "status": status_filter,
    })))
}

// ---------------------------------------------------------------- 书详情

#[derive(Deserialize)]
pub struct BookQ {
    pub book_url: Option<String>,
    /// 兼容旧调用方的 `url` 别名
    pub url: Option<String>,
}

async fn book_detail(
    State(s): State<AppState>,
    u: AuthUser,
    db: UserDb,
    Query(q): Query<BookQ>,
) -> AppResult<Json<serde_json::Value>> {
    let book_url = non_empty(q.book_url.as_deref())
        .or_else(|| non_empty(q.url.as_deref()))
        .ok_or_else(|| AppError::BadRequest("book_url 不能为空".into()))?;
    let book: LibraryBook = library::load_book(&s.library, &book_url)
        .await?
        .ok_or_else(|| AppError::NotFound("馆藏里没有这本书".into()))?;
    let file = meta::read(&s.store(), &book_url).await?;
    let extras = library::load_metadata_extras(&s.library, &book_url).await?;

    let user = load_user_state(&db.0).await?;
    if u.role == "readonly" && !user.on_shelf.contains(&book_url) {
        return Err(AppError::Forbidden);
    }
    let (ci, pos, last_read) = user
        .progress
        .get(&book_url)
        .cloned()
        .unwrap_or((0, 0.0, None));
    let total = if book.total_chapter_num > 0 {
        book.total_chapter_num
    } else {
        user.totals.get(&book_url).copied().unwrap_or(0)
    };
    let status = user.status.get(&book_url).cloned().unwrap_or_default();

    // 目录以书目录（OPF / oread.json）为唯一权威。
    let chapters: Vec<(String, Option<String>, i64)> =
        match crate::ebook_source::load_dir_toc(&s.store(), &book_url).await {
            Ok(Some(dir_chapters)) => dir_chapters
                .into_iter()
                .take(20000)
                .map(|c| (c.url, c.title, c.index))
                .collect(),
            Ok(None) => Vec::new(),
            Err(err) => {
                tracing::warn!(book_url, error = %err, "read dir toc for detail failed");
                Vec::new()
            }
        };
    let toc = chapters
        .iter()
        .map(|(url, title, index)| {
            json!({
                "url": url,
                "title": title,
                "index": index,
            })
        })
        .collect::<Vec<_>>();

    Ok(Json(json!({
        "ok": true,
        "book": {
            "book_url": book.book_url,
            "name": file.as_ref().and_then(|f| f.real_title()).unwrap_or(meta::UNTITLED),
            "author": file.as_ref().and_then(|f| f.author.as_ref()),
            "intro": file.as_ref().and_then(|f| f.intro.as_ref()),
            "kind": file.as_ref().map(|f| f.kind),
            "book_source_type": book.book_source_type,
            "cover_url": file.as_ref().and_then(|f| f.cover_url.as_ref()),
            "language": file.as_ref().and_then(|f| f.language.as_ref()),
            "publisher": file.as_ref().and_then(|f| f.publisher.as_ref()),
            "pubdate": file.as_ref().and_then(|f| f.pubdate.as_ref()),
            "series_name": file.as_ref().and_then(|f| f.series.as_ref()),
            "series_index": file.as_ref().and_then(|f| f.series_index),
            "origin": book.origin,
            "origin_name": book.origin_name,
            "tier": book.tier,
            "collected_at": book.collected_at,
            "total_chapter_num": book.total_chapter_num,
            "cached_chapters": book.cached_chapters,
            "content_bytes": book.content_bytes,
            "image_bytes": book.image_bytes,
            "tags": extras.tags,
            "identifiers": extras
                .identifiers
                .iter()
                .map(|(scheme, value)| json!({ "scheme": scheme, "value": value }))
                .collect::<Vec<_>>(),
            "status": status,
            "on_shelf": user.on_shelf.contains(&book_url),
            "added_at": user.added_at.get(&book_url),
            "chapter_index": ci,
            "position": pos,
            "total_chapters": total,
            "reading_progress": progress_percent(ci, pos, total),
            "last_read_at": last_read,
            "toc": toc,
        }
    })))
}

// ---------------------------------------------------------------- 分面

fn facet_values(counts: HashMap<String, i64>) -> Vec<serde_json::Value> {
    let mut list: Vec<(String, i64)> = counts.into_iter().collect();
    list.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then(a.0.to_lowercase().cmp(&b.0.to_lowercase()))
    });
    list.truncate(500);
    list.into_iter()
        .map(|(value, count)| json!({ "value": value, "count": count }))
        .collect()
}

async fn facets(State(s): State<AppState>, _u: AuthUser) -> AppResult<Json<serde_json::Value>> {
    let rows = catalog_rows(&s.store(), &*s.library_repo).await?;
    let rows: Vec<CatalogRow> = rows
        .into_iter()
        .filter(|r| r.tier == "collection")
        .collect();
    let urls = rows.iter().map(|r| r.book_url.clone()).collect::<Vec<_>>();
    let tag_map = tags_for(&*s.library_repo, &urls).await?;

    let mut authors: HashMap<String, i64> = HashMap::new();
    let mut series: HashMap<String, i64> = HashMap::new();
    let mut publishers: HashMap<String, i64> = HashMap::new();
    let mut languages: HashMap<String, i64> = HashMap::new();
    let mut tags: HashMap<String, i64> = HashMap::new();
    let bump = |map: &mut HashMap<String, i64>, value: Option<&String>| {
        if let Some(v) = value.map(|v| v.trim()).filter(|v| !v.is_empty()) {
            *map.entry(v.to_string()).or_insert(0) += 1;
        }
    };
    for row in &rows {
        bump(&mut authors, row.author.as_ref());
        bump(&mut series, row.series_name.as_ref());
        bump(&mut publishers, row.publisher.as_ref());
        bump(&mut languages, row.language.as_ref());
        if let Some(list) = tag_map.get(&row.book_url) {
            for tag in list {
                bump(&mut tags, Some(tag));
            }
        }
    }

    Ok(Json(json!({
        "ok": true,
        "authors": facet_values(authors),
        "series": facet_values(series),
        "tags": facet_values(tags),
        "publishers": facet_values(publishers),
        "languages": facet_values(languages),
    })))
}

// ---------------------------------------------------------------- 首页

fn lite_json(
    row: &CatalogRow,
    user: &UserState,
    tags: &[String],
    section: &str,
) -> serde_json::Value {
    let mut v = row_json(row, user, tags);
    v["section"] = json!(section);
    v
}

async fn home(
    State(s): State<AppState>,
    _u: AuthUser,
    db: UserDb,
) -> AppResult<Json<serde_json::Value>> {
    let user = load_user_state(&db.0).await?;

    let all_rows = catalog_rows(&s.store(), &*s.library_repo).await?;
    let mut recent_rows: Vec<CatalogRow> = all_rows
        .iter()
        .filter(|r| r.tier == "collection")
        .cloned()
        .collect();
    recent_rows.sort_by(|a, b| {
        b.collected_at
            .unwrap_or(0)
            .cmp(&a.collected_at.unwrap_or(0))
            .then(a.book_url.cmp(&b.book_url))
    });
    recent_rows.truncate(12);

    // 继续阅读：有进度、且没有标记为已读的书，按最近阅读时间排序。
    let progress: Vec<(String, i64, f64, Option<String>)> = sqlx::query_as(
        "SELECT book_id, chapter_index, position, updated_at FROM reading_progress \
         ORDER BY updated_at DESC LIMIT 40",
    )
    .fetch_all(&db.0)
    .await?;
    let continue_ids: Vec<String> = progress
        .into_iter()
        .filter(|(id, ci, pos, _)| {
            (*ci > 0 || *pos > 0.0)
                && user.status.get(id).map(String::as_str) != Some(STATUS_FINISHED)
        })
        .map(|(id, _, _, _)| id)
        .take(8)
        .collect();
    let continue_rows = load_rows_by_urls(&s.store(), &*s.library_repo, &continue_ids).await?;
    let continue_items: Vec<serde_json::Value> = continue_ids
        .iter()
        .filter_map(|id| continue_rows.get(id))
        .map(|row| lite_json(row, &user, &[], "continue"))
        .collect();

    let want_ids: Vec<String> = sqlx::query_scalar(
        "SELECT book_id FROM reading_status WHERE status = 'want' \
         ORDER BY updated_at DESC LIMIT 12",
    )
    .fetch_all(&db.0)
    .await?;
    let want_rows = load_rows_by_urls(&s.store(), &*s.library_repo, &want_ids).await?;
    let want_items: Vec<serde_json::Value> = want_ids
        .iter()
        .filter_map(|id| want_rows.get(id))
        .map(|row| lite_json(row, &user, &[], "want"))
        .collect();

    let collection_total: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_books WHERE tier = 'collection'")
            .fetch_one(&s.library)
            .await?;
    let want: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM reading_status WHERE status = 'want'")
        .fetch_one(&db.0)
        .await?;
    // 书架状态卡与书架页（catalog?shelf=1）保持同一口径：只统计仍在永久馆藏里的书。
    // bookshelf / reading_status 会留下已移出馆藏或只剩试读占位的历史行，直接 COUNT
    // 会比书架页显示的条目多（例如显示 7 本、书架里只有 3 本）。
    let collection_urls: HashSet<&str> = all_rows
        .iter()
        .filter(|r| r.tier == "collection")
        .map(|r| r.book_url.as_str())
        .collect();
    let (shelf, reading, finished, unread) = shelf_counts(&user, &collection_urls);

    Ok(Json(json!({
        "ok": true,
        "stats": {
            "collection": collection_total,
            "shelf": shelf,
            "want": want,
            "unread": unread,
            "reading": reading,
            "finished": finished,
        },
        "continue": continue_items,
        "recent": recent_rows
            .iter()
            .map(|row| lite_json(row, &user, &[], "recent"))
            .collect::<Vec<_>>(),
        "want": want_items,
    })))
}

// ---------------------------------------------------------------- 阅读状态

#[derive(Deserialize)]
pub struct StatusQ {
    pub book_id: Option<String>,
    pub book_ids: Option<Vec<String>>,
    /// want / reading / finished；空串或 null 表示清除状态
    pub status: Option<String>,
}

async fn set_status(
    State(_s): State<AppState>,
    _u: AuthUser,
    db: UserDb,
    Json(q): Json<StatusQ>,
) -> AppResult<Json<serde_json::Value>> {
    let mut ids: Vec<String> = q.book_ids.unwrap_or_default();
    if let Some(id) = q.book_id.and_then(|v| non_empty(Some(&v))) {
        ids.push(id);
    }
    ids.retain(|id| !id.trim().is_empty());
    ids.dedup();
    if ids.is_empty() {
        return Err(AppError::BadRequest("book_id / book_ids 不能为空".into()));
    }
    let status = q.status.unwrap_or_default();
    let status = status.trim();
    if !status.is_empty() && !valid_status(status) {
        return Err(AppError::BadRequest(
            "status 只能是 want/reading/finished 或空".into(),
        ));
    }

    let mut updated = 0i64;
    for id in &ids {
        if status.is_empty() {
            sqlx::query("DELETE FROM reading_status WHERE book_id = ?1")
                .bind(id)
                .execute(&db.0)
                .await?;
        } else {
            sqlx::query(
                "INSERT INTO reading_status (book_id, status, updated_at) \
                 VALUES (?1, ?2, datetime('now')) \
                 ON CONFLICT(book_id) DO UPDATE SET status = excluded.status, \
                 updated_at = datetime('now')",
            )
            .bind(id)
            .bind(status)
            .execute(&db.0)
            .await?;
        }
        updated += 1;
    }

    Ok(Json(json!({
        "ok": true,
        "updated": updated,
        "status": status,
    })))
}

#[cfg(test)]
mod tests {
    use super::status_matches;

    #[test]
    fn shelf_counts_only_books_still_in_collection() {
        use super::{shelf_counts, UserState};
        use std::collections::HashSet;

        let mut user = UserState::default();
        for id in ["reading", "finished", "unread", "want", "left-collection"] {
            user.on_shelf.insert(id.to_string());
        }
        user.status.insert("reading".into(), "reading".into());
        user.status.insert("finished".into(), "finished".into());
        user.status.insert("want".into(), "want".into());
        // 已移出馆藏的书仍留在 bookshelf / reading_status，不能出现在书架状态卡。
        user.status
            .insert("left-collection".into(), "reading".into());

        let urls: HashSet<&str> = ["reading", "finished", "unread", "want"]
            .into_iter()
            .collect();
        assert_eq!(
            shelf_counts(&user, &urls),
            (4, 1, 1, 2),
            "want 与无状态都算未读；不在馆藏的行不计入"
        );
    }

    #[test]
    fn unread_includes_unset_and_legacy_want() {
        assert!(status_matches("", "none"));
        assert!(status_matches("want", "none"));
        assert!(status_matches("", "unread"));
        assert!(status_matches("want", "unread"));
        assert!(!status_matches("reading", "none"));
        assert!(!status_matches("finished", "none"));
        assert!(status_matches("reading", "all"));
        assert!(status_matches("finished", "finished"));
    }

    #[tokio::test]
    async fn tags_for_reads_through_injected_repo() {
        use super::tags_for;
        use crate::library_query::MockLibraryRepo;

        let repo = MockLibraryRepo::new()
            .with_tag("https://a/x", "科幻")
            .with_tag("https://a/x", "连载");
        let urls = vec!["https://a/x".to_string(), "https://a/y".to_string()];
        let tags = tags_for(&repo, &urls).await.expect("tags_for");
        assert_eq!(
            tags.get("https://a/x"),
            Some(&vec!["科幻".to_string(), "连载".to_string()])
        );
        assert!(
            !tags.contains_key("https://a/y"),
            "mock 未预置的 URL 不应出现"
        );
    }

    #[tokio::test]
    async fn load_status_by_urls_reads_through_injected_repo() {
        use super::load_status_by_urls;
        use crate::library_query::MockLibraryRepo;

        let repo = MockLibraryRepo::new().with_book(crate::library::LibraryBook {
            book_url: "https://a/x".into(),
            tier: "collection".into(),
            ..Default::default()
        });
        let urls = vec!["https://a/x".to_string(), "https://a/y".to_string()];
        let got = load_status_by_urls(&repo, &urls).await.expect("status");
        assert_eq!(
            got.get("https://a/x").map(|b| b.tier.as_str()),
            Some("collection")
        );
        assert!(
            !got.contains_key("https://a/y"),
            "mock 未预置的 URL 不应出现"
        );
    }

    #[tokio::test]
    async fn load_status_by_urls_surfaces_repo_error() {
        use super::load_status_by_urls;
        use crate::library_query::MockLibraryRepo;

        let repo = MockLibraryRepo::new().failing("library db down");
        let err = load_status_by_urls(&repo, &["https://a/x".to_string()])
            .await
            .unwrap_err();
        assert!(err.to_string().contains("library db down"), "{err}");
    }
}
