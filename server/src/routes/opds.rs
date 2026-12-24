//! OPDS 1.2 目录：给 KOReader / Moon+ Reader 等阅读器一份标准的 Atom 书单。
//!
//! 范围（Phase 4）：
//! - `GET /opds`：导航 feed（全部 / 文字书 / 漫画 / 最近入藏）；
//! - `GET /opds/books`：馆藏 acquisition feed，keyset 分页；
//! - `GET /opds/download/{epub,cbz}`：复用导出管线，逐章/逐页写临时文件后流式回传；
//! - `GET /opds/cover`：复用图片代理，把馆藏封面按书源 Referer/UA 取回。
//!
//! 认证只用 HTTP Basic（见 `auth::auth_middleware` 的 `/opds` 分支）：OPDS 阅读器
//! 普遍不支持 Bearer。Basic 通过后仍注入 `AuthUser` / `UserDb` / `LibraryDb`，
//! 因此下载与封面走的是与网页端完全相同的权限与临时文件目录。
//!
//! 只暴露 `tier=collection` 的永久馆藏；临时缓存不进入目录，避免阅读器把
//! 随时会被 TTL 回收的书当成馆藏。

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::library_query::LibraryRepo;
use axum::{
    body::Body,
    extract::{Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use serde::Deserialize;

use crate::auth::AuthUser;
use crate::ebook::format::txt::normalize_author;
use crate::ebook::xml::xml_escape;
use crate::error::{AppError, AppResult};
use crate::library::{self, LibraryBook};
use crate::library_store::index::{self, IndexRow};
use crate::library_store::{comic, meta, Store};
use crate::routes::export::{cbz_download, epub_download};
use crate::state::AppState;

const NAV_TYPE: &str = "application/atom+xml;profile=opds-catalog;kind=navigation";
const ACQ_TYPE: &str = "application/atom+xml;profile=opds-catalog;kind=acquisition";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/opds", get(navigation))
        .route("/opds/", get(navigation))
        .route("/opds/books", get(books))
        .route("/opds/download/epub", get(download_epub))
        .route("/opds/download/cbz", get(download_cbz))
        .route("/opds/cover", get(cover))
}

#[derive(Deserialize)]
pub struct BookQ {
    pub book_url: String,
}

// ---------------------------------------------------------------------------
// 导航 feed
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    All,
    Text,
    Comic,
}

impl Kind {
    fn parse(raw: Option<&str>) -> AppResult<Self> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("all") => Ok(Kind::All),
            Some("text") => Ok(Kind::Text),
            Some("comic") => Ok(Kind::Comic),
            Some(_) => Err(AppError::BadRequest("kind 只能是 all/text/comic".into())),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Kind::All => "all",
            Kind::Text => "text",
            Kind::Comic => "comic",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Kind::All => "全部馆藏",
            Kind::Text => "文字书",
            Kind::Comic => "漫画",
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Kind::All => "馆藏中全部已入馆的书籍（文字与漫画）",
            Kind::Text => "馆藏中的文字书（可下载 EPUB）",
            Kind::Comic => "馆藏中的漫画（可下载 CBZ）",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Accessed,
    Collected,
}

impl Sort {
    fn parse(raw: Option<&str>) -> AppResult<Self> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("accessed") | Some("recent") => Ok(Sort::Accessed),
            Some("collected") => Ok(Sort::Collected),
            Some(_) => Err(AppError::BadRequest(
                "sort 只能是 accessed/collected".into(),
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Sort::Accessed => "accessed",
            Sort::Collected => "collected",
        }
    }
}

async fn navigation(
    State(_s): State<AppState>,
    _u: AuthUser,
    headers: HeaderMap,
) -> AppResult<Response> {
    Ok(atom_response(
        render_navigation(&request_base(&headers)),
        NAV_TYPE,
    ))
}

fn render_navigation(base: &str) -> String {
    let now = atom_time(library::now_ms());
    let mut x = String::with_capacity(4096);
    x.push_str(XML_DECL);
    writeln!(
        x,
        r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:dc="http://purl.org/dc/terms/">
<id>urn:oread:opds</id>
<title>oread 图书馆</title>
<updated>{now}</updated>
<author><name>oread</name></author>
<link rel="self" href="{base}/opds" type="{NAV_TYPE}"/>
<link rel="start" href="{base}/opds" type="{NAV_TYPE}"/>"#
    )
    .expect("write to String");

    for (kind, sort, desc) in [
        (Kind::All, Sort::Accessed, "按最近阅读排序"),
        (Kind::Comic, Sort::Accessed, "按最近阅读排序"),
        (Kind::Text, Sort::Accessed, "按最近阅读排序"),
        (Kind::All, Sort::Collected, "按入馆时间排序"),
    ] {
        let href = books_url(base, kind, sort, 50, None);
        let id = format!("urn:oread:opds:books:{}:{}", kind.as_str(), sort.as_str());
        writeln!(
            x,
            r#"<entry>
<id>{id}</id>
<title>{}</title>
<updated>{now}</updated>
<content type="text">{}（{desc}）</content>
<link rel="subsection" href="{}" type="{ACQ_TYPE}"/>
</entry>"#,
            kind.title(),
            kind.describe(),
            xml_escape(&href)
        )
        .expect("write to String");
    }

    x.push_str("</feed>\n");
    x
}

// ---------------------------------------------------------------------------
// acquisition feed
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct BooksQ {
    pub kind: Option<String>,
    pub sort: Option<String>,
    /// keyset 游标：`<sort_ts>:<book_url>`
    pub cursor: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone)]
struct OpdsRow {
    book_url: String,
    name: String,
    author: Option<String>,
    intro: Option<String>,
    cover_url: Option<String>,
    language: Option<String>,
    publisher: Option<String>,
    pubdate: Option<String>,
    series_name: Option<String>,
    series_index: Option<f64>,
    last_accessed_at: i64,
    collected_at: Option<i64>,
    is_comic: bool,
    /// 已缓存且有正文的文本章节数（决定是否提供 EPUB）
    text_cached: i64,
    /// 已落盘的漫画图片数（决定是否提供 CBZ）
    image_cached: i64,
}

impl OpdsRow {
    fn from_index(row: &IndexRow, db: &LibraryBook) -> Self {
        let name = if meta::is_placeholder(&row.title, &row.book_url) {
            meta::UNTITLED.to_string()
        } else {
            row.title.clone()
        };
        let is_comic = row.kind == "comic";
        let cover_url = row.cover_href.as_deref().map(|href| {
            let book_id = Store::book_id(&row.book_url);
            if is_comic {
                comic::local_image_url_v(&book_id, href, row.revision)
            } else {
                comic::local_image_url_v(&book_id, &format!("OEBPS/{href}"), row.revision)
            }
        });
        Self {
            book_url: row.book_url.clone(),
            name,
            author: row.author.clone(),
            intro: row.description.clone(),
            cover_url,
            language: row.language.clone(),
            publisher: row.publisher.clone(),
            pubdate: row.pubdate.clone(),
            series_name: row.series.clone(),
            series_index: row.series_index,
            last_accessed_at: db.last_accessed_at,
            collected_at: db.collected_at,
            is_comic,
            text_cached: if is_comic { 0 } else { db.cached_chapters },
            image_cached: if is_comic { db.cached_chapters } else { 0 },
        }
    }
}

async fn load_status_map(
    repo: &dyn LibraryRepo,
    urls: &[String],
) -> AppResult<HashMap<String, LibraryBook>> {
    Ok(repo.books_by_urls(urls).await?)
}

fn parse_cursor(raw: Option<&str>) -> AppResult<(i64, String)> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok((i64::MAX, String::new()));
    };
    let (ts, url) = raw
        .split_once(':')
        .ok_or_else(|| AppError::BadRequest("cursor 格式应为 <sort_ts>:<book_url>".into()))?;
    let ts = ts
        .parse::<i64>()
        .map_err(|_| AppError::BadRequest("cursor 的时间戳不是整数".into()))?;
    if url.is_empty() {
        return Err(AppError::BadRequest("cursor 缺少 book_url".into()));
    }
    Ok((ts, url.to_string()))
}

async fn books(
    State(s): State<AppState>,
    _u: AuthUser,
    headers: HeaderMap,
    Query(q): Query<BooksQ>,
) -> AppResult<Response> {
    let kind = Kind::parse(q.kind.as_deref())?;
    let sort = Sort::parse(q.sort.as_deref())?;
    let limit = q.limit.unwrap_or(50).clamp(1, 100);
    let (ts, after_url) = parse_cursor(q.cursor.as_deref())?;

    let index = index::shared(s.store().root())
        .await
        .map_err(|e| AppError::Internal(format!("打开索引失败：{e}")))?;
    let index_rows = index
        .rows()
        .await
        .map_err(|e| AppError::Internal(format!("读取索引失败：{e}")))?;
    let urls = index_rows
        .iter()
        .map(|r| r.book_url.clone())
        .collect::<Vec<_>>();
    let dbs = load_status_map(&*s.library_repo, &urls).await?;
    let mut rows: Vec<OpdsRow> = index_rows
        .iter()
        .filter_map(|r| dbs.get(&r.book_url).map(|db| OpdsRow::from_index(r, db)))
        .filter(|b| {
            b.collected_at.map(|_| true).unwrap_or(false)
                && match kind {
                    Kind::All => true,
                    Kind::Text => !b.is_comic,
                    Kind::Comic => b.is_comic,
                }
                // 临时缓存不进 OPDS，只暴露 tier=collection。
                && dbs
                    .get(&b.book_url)
                    .map(|db| db.tier == library::TIER_COLLECTION)
                    .unwrap_or(false)
        })
        .collect();

    let key = |b: &OpdsRow| match sort {
        Sort::Collected => b.collected_at.unwrap_or(0),
        Sort::Accessed => b.last_accessed_at,
    };
    rows.sort_by(|a, b| key(b).cmp(&key(a)).then(a.book_url.cmp(&b.book_url)));
    // keyset 游标：与旧 SQL 的 `key < ts OR (key = ts AND url > after)` 等价。
    rows.retain(|b| key(b) < ts || (key(b) == ts && b.book_url > after_url));
    let has_more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    let page: Vec<&OpdsRow> = rows.iter().collect();
    let next_cursor = if has_more {
        page.last().map(|b| format!("{}:{}", key(b), b.book_url))
    } else {
        None
    };

    let urls: Vec<String> = page.iter().map(|b| b.book_url.clone()).collect();
    let tags = load_tags(&*s.library_repo, &urls).await?;
    let base = request_base(&headers);
    let self_url = books_url(&base, kind, sort, limit, q.cursor.as_deref());
    let next_url = next_cursor
        .as_deref()
        .map(|c| books_url(&base, kind, sort, limit, Some(c)));
    let xml = render_books_feed(
        &base,
        kind,
        sort,
        &self_url,
        &page,
        &tags,
        next_url.as_deref(),
    );
    Ok(atom_response(xml, ACQ_TYPE))
}

fn render_books_feed(
    base: &str,
    kind: Kind,
    sort: Sort,
    self_url: &str,
    rows: &[&OpdsRow],
    tags: &HashMap<String, Vec<String>>,
    next_url: Option<&str>,
) -> String {
    let now = atom_time(library::now_ms());
    let mut x = String::with_capacity(4096 + rows.len() * 1024);
    x.push_str(XML_DECL);
    writeln!(
        x,
        r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:dc="http://purl.org/dc/terms/">
<id>urn:oread:opds:books:{}:{}</id>
<title>{}</title>
<updated>{now}</updated>
<author><name>oread</name></author>
<link rel="self" href="{}" type="{ACQ_TYPE}"/>
<link rel="start" href="{base}/opds" type="{NAV_TYPE}"/>
<link rel="up" href="{base}/opds" type="{NAV_TYPE}"/>"#,
        kind.as_str(),
        sort.as_str(),
        kind.title(),
        xml_escape(self_url),
    )
    .expect("write to String");

    if let Some(next) = next_url {
        writeln!(
            x,
            r#"<link rel="next" href="{}" type="{ACQ_TYPE}"/>"#,
            xml_escape(next)
        )
        .expect("write to String");
    }

    for b in rows {
        write_entry(&mut x, base, b, tags.get(&b.book_url));
    }
    x.push_str("</feed>\n");
    x
}

fn write_entry(x: &mut String, base: &str, b: &OpdsRow, tags: Option<&Vec<String>>) {
    let name = b.name.as_str();
    let author = normalize_author(b.author.as_deref().unwrap_or(""));
    let updated = atom_time(b.last_accessed_at.max(0));
    let entry_id = format!(
        "urn:oread:book:{}",
        crate::source_ledger::sha256_hex(&b.book_url)
    );
    let encoded = query_encode(&b.book_url);

    writeln!(
        x,
        "<entry>\n<id>{}</id>\n<title>{}</title>\n<updated>{}</updated>",
        xml_escape(&entry_id),
        xml_escape(name),
        updated
    )
    .expect("write to String");
    if !author.is_empty() {
        writeln!(x, "<author><name>{}</name></author>", xml_escape(&author))
            .expect("write to String");
    }
    if let Some(intro) = b.intro.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        writeln!(
            x,
            r#"<summary type="text">{}</summary>"#,
            xml_escape(&truncate_chars(intro, 500))
        )
        .expect("write to String");
    }
    if let Some(lang) = b
        .language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        writeln!(x, "<dc:language>{}</dc:language>", xml_escape(lang)).expect("write to String");
    }
    if let Some(publisher) = b
        .publisher
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        writeln!(x, "<dc:publisher>{}</dc:publisher>", xml_escape(publisher))
            .expect("write to String");
    }
    if let Some(pubdate) = b
        .pubdate
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        writeln!(x, "<dc:issued>{}</dc:issued>", xml_escape(pubdate)).expect("write to String");
    }
    if let Some(series) = b
        .series_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let label = match b.series_index {
            Some(idx) => format!("{series} #{idx}"),
            None => series.to_string(),
        };
        writeln!(
            x,
            r#"<category term="series:{}" label="{}"/>"#,
            xml_escape(series),
            xml_escape(&label)
        )
        .expect("write to String");
    }
    if let Some(tags) = tags {
        for tag in tags {
            writeln!(
                x,
                r#"<category term="{}" label="{}"/>"#,
                xml_escape(tag),
                xml_escape(tag)
            )
            .expect("write to String");
        }
    }

    if let Some(cover) = b
        .cover_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        // 封面文件在书目录里；统一经 /opds/cover 读取，客户端不需要登录网页端。
        let _ = cover;
        let href = format!("{base}/opds/cover?book_url={encoded}");
        writeln!(
            x,
            r#"<link rel="http://opds-spec.org/image" href="{}"/>
<link rel="http://opds-spec.org/image/thumbnail" href="{}"/>"#,
            xml_escape(&href),
            xml_escape(&href)
        )
        .expect("write to String");
    }

    if b.text_cached > 0 {
        writeln!(
            x,
            r#"<link rel="http://opds-spec.org/acquisition/open-access" href="{base}/opds/download/epub?book_url={encoded}" type="application/epub+zip"/>"#
        )
        .expect("write to String");
    }
    if b.image_cached > 0 {
        writeln!(
            x,
            r#"<link rel="http://opds-spec.org/acquisition/open-access" href="{base}/opds/download/cbz?book_url={encoded}" type="application/vnd.comicbook+zip"/>"#
        )
        .expect("write to String");
    }
    x.push_str("</entry>\n");
}

async fn load_tags(
    repo: &dyn LibraryRepo,
    urls: &[String],
) -> AppResult<HashMap<String, Vec<String>>> {
    Ok(repo.tags_by_urls(urls).await?)
}

// ---------------------------------------------------------------------------
// acquisition 下载：复用浏览器导出的同一套实现
// ---------------------------------------------------------------------------

async fn download_epub(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<BookQ>,
) -> AppResult<Response> {
    require_book_url(&q.book_url)?;
    epub_download(&s, u.id, q.book_url.trim()).await
}

async fn download_cbz(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<BookQ>,
) -> AppResult<Response> {
    require_book_url(&q.book_url)?;
    cbz_download(&s, u.id, q.book_url.trim()).await
}

// ---------------------------------------------------------------------------
// 封面：复用图片代理（书源 Referer/UA、墨水屏转码、本地 BLOB 都一致）
// ---------------------------------------------------------------------------

async fn cover(
    State(s): State<AppState>,
    _u: AuthUser,
    _headers: HeaderMap,
    Query(q): Query<BookQ>,
) -> Response {
    if let Err(e) = require_book_url(&q.book_url) {
        return e.into_response();
    }
    let book_url = q.book_url.trim();
    let store = s.store();
    let (path, mime) = match store.open_book(book_url).await {
        Ok(Some(opened)) => match opened.meta.cover {
            Some(cover) => {
                match crate::library_store::safe_join(&opened.dir.join("OEBPS"), &cover.href) {
                    Ok(path) => (path, cover.media_type),
                    Err(_) => return (StatusCode::NOT_FOUND, "封面路径非法\n").into_response(),
                }
            }
            None => return (StatusCode::NOT_FOUND, "这本书没有封面\n").into_response(),
        },
        Ok(None) => match store.open_comic(book_url).await {
            Ok(Some(opened)) => match opened.meta.cover.as_deref() {
                Some(href) => match crate::library_store::safe_join(&opened.dir, href) {
                    Ok(path) => {
                        let mime = if href.ends_with(".webp") {
                            "image/webp"
                        } else if href.ends_with(".png") {
                            "image/png"
                        } else {
                            "image/jpeg"
                        };
                        (path, mime.to_string())
                    }
                    Err(_) => return (StatusCode::NOT_FOUND, "封面路径非法\n").into_response(),
                },
                None => return (StatusCode::NOT_FOUND, "这本书没有封面\n").into_response(),
            },
            Ok(None) => return (StatusCode::NOT_FOUND, "馆藏里没有这本书\n").into_response(),
            Err(e) => return AppError::from(e).into_response(),
        },
        Err(e) => return AppError::from(e).into_response(),
    };
    match tokio::fs::read(&path).await {
        Ok(data) => {
            let mut res = Response::new(Body::from(data));
            if let Ok(value) = HeaderValue::from_str(&mime) {
                res.headers_mut().insert(header::CONTENT_TYPE, value);
            }
            res
        }
        Err(_) => (StatusCode::NOT_FOUND, "封面文件不存在\n").into_response(),
    }
}

// ---------------------------------------------------------------------------
// 小工具
// ---------------------------------------------------------------------------

const XML_DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

fn require_book_url(raw: &str) -> AppResult<()> {
    if raw.trim().is_empty() {
        return Err(AppError::BadRequest("book_url 不能为空".into()));
    }
    Ok(())
}

fn atom_response(body: String, content_type: &'static str) -> Response {
    let mut res = Response::new(Body::from(body));
    res.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    res
}

/// 从请求头推导对外 base URL。没有 `Host`（例如反向代理剥离）时退回相对链接；
/// `X-Forwarded-Proto` 只接受 http/https，避免把任意头值写进 Atom。
fn request_base(headers: &HeaderMap) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let Some(host) = host else {
        return String::new();
    };
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .filter(|s| *s == "http" || *s == "https")
        .unwrap_or("http");
    format!("{scheme}://{host}")
}

fn books_url(base: &str, kind: Kind, sort: Sort, limit: i64, cursor: Option<&str>) -> String {
    let mut url = format!(
        "{base}/opds/books?kind={}&sort={}&limit={limit}",
        kind.as_str(),
        sort.as_str()
    );
    if let Some(cursor) = cursor {
        let _ = write!(url, "&cursor={}", query_encode(cursor));
    }
    url
}

fn query_encode(raw: &str) -> String {
    url::form_urlencoded::byte_serialize(raw.as_bytes()).collect()
}

/// epoch 毫秒 → Atom 要求的 RFC 3339（UTC，秒精度）。
fn atom_time(ms: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms.max(0))
        .unwrap_or_else(|| chrono::DateTime::<chrono::Utc>::from_timestamp(0, 0).expect("epoch"))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

fn truncate_chars(raw: &str, max: usize) -> String {
    if raw.chars().count() <= max {
        return raw.to_string();
    }
    let mut out: String = raw.chars().take(max).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> OpdsRow {
        OpdsRow {
            book_url: "https://example.test/book?a=1&b=2".into(),
            name: "A & B <书>".into(),
            author: Some("作者：张三".into()),
            intro: Some("简介".into()),
            cover_url: Some("https://img.test/c.jpg".into()),
            language: Some("zh".into()),
            publisher: Some("出版社".into()),
            pubdate: Some("2024-01-02".into()),
            series_name: Some("系列 & 一".into()),
            series_index: Some(2.0),
            last_accessed_at: 1_700_000_000_000,
            collected_at: Some(1),
            is_comic: false,
            text_cached: 1,
            image_cached: 0,
        }
    }

    #[test]
    fn time_is_rfc3339() {
        assert_eq!(atom_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(atom_time(1_700_000_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn cursor_roundtrip_rules() {
        assert_eq!(parse_cursor(None).unwrap(), (i64::MAX, String::new()));
        assert_eq!(
            parse_cursor(Some("12:https://a.test/b")).unwrap(),
            (12, "https://a.test/b".into())
        );
        assert!(parse_cursor(Some("x:u")).is_err());
        assert!(parse_cursor(Some("1:")).is_err());
    }

    #[test]
    fn kind_and_sort_reject_unknown_values() {
        assert_eq!(Kind::parse(None).unwrap().as_str(), "all");
        assert_eq!(Kind::parse(Some("comic")).unwrap().as_str(), "comic");
        assert!(Kind::parse(Some("audio")).is_err());
        assert_eq!(Sort::parse(Some("recent")).unwrap().as_str(), "accessed");
        assert!(Sort::parse(Some("title")).is_err());
    }

    #[test]
    fn feed_escapes_text_and_builds_links() {
        let rows = [row()];
        let page: Vec<&OpdsRow> = rows.iter().collect();
        let xml = render_books_feed(
            "http://host",
            Kind::All,
            Sort::Accessed,
            "http://host/opds/books?kind=all&sort=accessed&limit=50",
            &page,
            &HashMap::new(),
            Some("http://host/opds/books?kind=all&cursor=1%3Ax"),
        );
        assert!(xml.contains("<title>A &amp; B &lt;书&gt;</title>"));
        assert!(xml.contains("<author><name>张三</name></author>"));
        assert!(xml.contains(r#"<category term="series:系列 &amp; 一" label="系列 &amp; 一 #2"/>"#));
        assert!(xml.contains(r#"rel="next""#));
        assert!(xml.contains(
            "/opds/download/epub?book_url=https%3A%2F%2Fexample.test%2Fbook%3Fa%3D1%26b%3D2"
        ));
        assert!(!xml.contains("/opds/download/cbz"), "没有图片就不提供 CBZ");
        assert!(xml.contains("/opds/cover?book_url="));
    }

    #[test]
    fn summary_is_truncated_on_char_boundary() {
        let s = "中".repeat(10);
        assert_eq!(truncate_chars(&s, 3), "中中中…");
        assert_eq!(truncate_chars("短", 3), "短");
    }

    #[test]
    fn navigation_and_books_feeds_are_well_formed_xml() {
        let rows = [row()];
        let page: Vec<&OpdsRow> = rows.iter().collect();
        let nav = render_navigation("http://host");
        let acq = render_books_feed(
            "http://host",
            Kind::All,
            Sort::Accessed,
            "http://host/opds/books?kind=all&sort=accessed&limit=50",
            &page,
            &HashMap::new(),
            None,
        );
        for xml in [&nav, &acq] {
            assert!(
                sxd_document::parser::parse(xml).is_ok(),
                "OPDS 必须是合法 XML:\n{xml}"
            );
            assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
            assert!(xml.contains("xmlns=\"http://www.w3.org/2005/Atom\""));
        }
        assert!(nav.contains("rel=\"subsection\""));
    }

    #[tokio::test]
    async fn load_status_map_reads_through_injected_repo() {
        use super::load_status_map;
        use crate::library_query::MockLibraryRepo;

        let repo = MockLibraryRepo::new().with_book(LibraryBook {
            book_url: "https://a/x".into(),
            tier: "collection".into(),
            ..Default::default()
        });
        let urls = vec!["https://a/x".to_string(), "https://a/y".to_string()];
        let got = load_status_map(&repo, &urls).await.expect("status map");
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
    async fn load_status_map_surfaces_repo_error() {
        use super::load_status_map;
        use crate::library_query::MockLibraryRepo;

        let repo = MockLibraryRepo::new().failing("library db down");
        let err = load_status_map(&repo, &["https://a/x".to_string()])
            .await
            .unwrap_err();
        assert!(err.to_string().contains("library db down"), "{err}");
    }
}
