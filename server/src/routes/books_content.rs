//! books 路由的 content 部分（move-only 从 books.rs 拆出）。

use super::*;

use crate::library;
use crate::library_store::read as store_read;

/// 正文：命中缓存（TTL 内）直接返回；否则抓取、落库、按总量上限淘汰最久未读的章节，
/// 最后统一应用用户替换规则（标题/正文分别受 scope_title / scope_content 控制）。
///
/// 契约变更（向后兼容）：新增 `content_type`（text|image）、`images`（图片源正文）、
/// `truncated`（单章图片超过上限被截断）与 `placeholder_suspected`（付费/会员章节疑似占位图）。
/// 文本源仍返回原 `content` 且 `images: []`；图片源 `content` 为空串 + `images` 列表。
pub(super) async fn content(
    State(s): State<AppState>,
    u: AuthUser,
    db: UserDb,
    Query(q): Query<ContentQ>,
) -> AppResult<Json<serde_json::Value>> {
    // 分卷标题是抓取层合成的伪 URL（`volume:<book_url>#<index>`），没有正文可抓；
    // 提前返回业务化错误，避免 reqwest 报出看不懂的 `builder error`。
    if q.chapter_url.starts_with("volume:") {
        return Err(AppError::BadRequest(
            "该条为分卷标题，请从目录选择章节".into(),
        ));
    }
    // 目录即书：书目录里已有这一章就直接读磁盘，不查缓存、不回源。
    let book_hint = match q
        .book_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(v) => Some(v.to_string()),
        None => sqlx::query_scalar(
            "SELECT book_url FROM library_chapters WHERE url = ?1 AND book_url <> '' LIMIT 1",
        )
        .bind(&q.chapter_url)
        .fetch_optional(&s.library)
        .await
        .ok()
        .flatten(),
    };
    // 只读账号只能读管理员分配到书架的书；即使直接拼 chapter_url 也不放行。
    if u.role == "readonly" {
        let allowed = match book_hint.as_deref() {
            Some(book_url) => {
                sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM bookshelf WHERE book_id = ?")
                    .bind(book_url)
                    .fetch_one(&db.0)
                    .await?
                    > 0
            }
            None => false,
        };
        if !allowed {
            return Err(AppError::Forbidden);
        }
    }
    let dir_content = match book_hint.as_deref() {
        Some(book_url) => match crate::ebook_source::load_dir_content(
            &s.store(),
            &s.library,
            book_url,
            &q.chapter_url,
        )
        .await
        {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!(
                    book_url,
                    url = %q.chapter_url,
                    error = %err,
                    "read chapter from dir failed; falling back to cache"
                );
                None
            }
        },
        None => None,
    };
    let mut c = match dir_content {
        Some(c) => c,
        None => {
            // 同用户同章节并发未命中只抓取一次：等待者拿到闸门后先重查目录。
            let _flight = crate::routes::inflight::acquire(format!(
                "{}|{}|{}",
                u.id, q.source, q.chapter_url
            ))
            .await;
            let retry = match book_hint.as_deref() {
                Some(book_url) => crate::ebook_source::load_dir_content(
                    &s.store(),
                    &s.library,
                    book_url,
                    &q.chapter_url,
                )
                .await
                .unwrap_or(None),
                None => None,
            };
            match retry {
                Some(c) => c,
                None => {
                    // 真正触发抓取时才记一次 miss；并发等待者只记 hit，命中率不被稀释。
                    crate::cache_metrics::record_miss();
                    let mut c = fetch_content(&s, &db, &q).await?;
                    if c.book_url.trim().is_empty() {
                        if let Some(bu) = book_hint.clone().filter(|v| !v.trim().is_empty()) {
                            c.book_url = bu;
                        }
                    }
                    if c.url.trim().is_empty() {
                        c.url = q.chapter_url.clone();
                    }
                    // 书目录是正文唯一副本；目录里还没有这一章时只返回本次结果，不落盘。
                    let img_source = load_source(&s.shared, &q.source).await.ok();
                    save_text_prefer_dir(&s.store(), &s.library, &c, img_source.as_ref()).await?;
                    c
                }
            }
        }
    };
    if c.content_type.trim().is_empty() {
        c.content_type = "text".into();
    }
    let is_image = c.content_type == "image";
    // 验收 P2：content 只带 chapter_url 时 book_url/title 为空，导致按书名圈定的替换规则失效、
    // 响应字段缺失。这里用请求参数兜底，并在净化前补齐 book_url。
    if c.book_url.trim().is_empty() {
        if let Some(bu) = q.book_url.as_deref().filter(|s| !s.trim().is_empty()) {
            c.book_url = bu.to_string();
        }
    }
    // 缓存书可能没存 book_url：用章节 URL 反查 library_chapters（其主键就是书籍 URL）。
    if c.book_url.trim().is_empty() {
        let found: Option<String> = sqlx::query_scalar(
            "SELECT book_url FROM library_chapters WHERE url = ?1 AND book_url <> '' LIMIT 1",
        )
        .bind(&q.chapter_url)
        .fetch_optional(&s.library)
        .await
        .ok()
        .flatten();
        if let Some(bu) = found {
            c.book_url = bu;
        }
    }
    if c.title.is_none() {
        c.title = q.title.clone().filter(|s| !s.trim().is_empty());
    }
    if c.title.is_none() {
        c.title = sqlx::query_scalar("SELECT title FROM library_chapters WHERE url = ?1 LIMIT 1")
            .bind(&q.chapter_url)
            .fetch_optional(&s.library)
            .await
            .ok()
            .flatten()
            .filter(|s: &String| !s.trim().is_empty());
    }
    // 仍拿不到书籍地址时给明确错误码，而不是让前端猜。
    if c.book_url.trim().is_empty() {
        return Err(AppError::MissingBookUrl);
    }
    // 替换规则开关：请求参数可显式覆盖，缺省沿用账号设置
    let use_replace = resolve_use_replace(q.use_replace.as_deref(), &db.0).await;
    // 替换规则只服务在线书源：本地导入的 EPUB / CBZ 没有 source，既跳过净化，
    // 也不要把 replace_applied 报成 true，否则阅读器会显示一条不存在的提示。
    let apply_replace = replace_applies(use_replace, &q.source);
    if is_image {
        // 图片章节不做正文净化/图片样式注入，避免把 <img> 列表当富文本改写
        let (images, truncated) = decode_cached_images(c.images_json.as_deref());
        let (is_pay, is_vip): (bool, bool) =
            sqlx::query_as("SELECT is_pay, is_vip FROM library_chapters WHERE url = ?1 LIMIT 1")
                .bind(&q.chapter_url)
                .fetch_optional(&s.library)
                .await
                .ok()
                .flatten()
                .unwrap_or((false, false));
        let placeholder_suspected = !images.is_empty() && (is_pay || is_vip);
        let prefetch = images.len().min(3);
        return Ok(Json(json!({
            "book_url": c.book_url,
            "url": c.url,
            "title": c.title,
            "content": c.content.unwrap_or_default(),
            "chapter_index": c.chapter_index,
            "content_type": "image",
            "images": images,
            "truncated": truncated,
            "placeholder_suspected": placeholder_suspected,
            "replace_applied": false,
            // 书目录是唯一正文来源，不再有「回源失败读旧缓存」的状态。
            "stale": false,
            // 前端可按 priority 分批：前 3 张为 high，其余 normal
            "prefetch_hint": {"count": prefetch, "priority": "high"},
        })));
    }
    let book_name = book_name_of(&s.library, &c.book_url)
        .await
        .unwrap_or_default();
    if apply_replace {
        let (title, body) = replace::purify(
            &db.0,
            &book_name,
            &q.source,
            c.title.clone(),
            c.content.clone(),
        )
        .await;
        c.title = title;
        c.content = body;
    }
    let style = replace::user_image_style(&db.0).await;
    if let Some(b) = c.content.take() {
        c.content = Some(replace::apply_image_style(&b, style));
    }
    let blocks = c
        .content
        .as_deref()
        .map(blocks_json)
        .unwrap_or_else(|| json!([]));
    Ok(Json(json!({
        "book_url": c.book_url,
        "url": c.url,
        "title": c.title,
        "content": c.content,
        "blocks": blocks,
        "chapter_index": c.chapter_index,
        "content_type": "text",
        "images": [],
        "truncated": false,
        "placeholder_suspected": false,
        "replace_applied": apply_replace,
        // 书目录是唯一正文来源，不再有「回源失败读旧缓存」的状态。
        "stale": false,
    })))
}

/// 归一化正文 HTML → 前端语义块。`content` 继续保留给 `/k` 与旧客户端。
fn blocks_json(html: &str) -> serde_json::Value {
    use boranlib_ebook::html::{to_blocks, Block};
    let items: Vec<serde_json::Value> = to_blocks(html)
        .into_iter()
        .map(|block| match block {
            Block::Heading(level, text) => {
                json!({"type": "heading", "level": level, "text": text})
            }
            Block::Paragraph(text) => json!({"type": "paragraph", "text": text}),
            Block::List(items) => json!({
                "type": "list",
                "items": items
                    .into_iter()
                    .map(|i| json!({"level": i.level, "ordered": i.ordered, "text": i.text}))
                    .collect::<Vec<_>>()
            }),
            Block::Code(text) => json!({"type": "code", "text": text}),
            Block::Image { src, alt } => json!({"type": "image", "src": src, "alt": alt}),
            Block::Table(table) => json!({
                "type": "table",
                "caption": table.caption,
                "rows": table.rows.into_iter().map(|row| json!({
                    "header": row.header,
                    "cells": row.cells.into_iter().map(|cell| json!({
                        "text": cell.text,
                        "colspan": cell.colspan,
                        "rowspan": cell.rowspan,
                        "header": cell.header,
                    })).collect::<Vec<_>>()
                })).collect::<Vec<_>>()
            }),
            Block::Divider => json!({"type": "divider"}),
            Block::Math { mathml, text } => {
                json!({"type": "math", "mathml": mathml, "text": text})
            }
        })
        .collect();
    json!(items)
}

/// 回源抓取一章正文（文本或图片列表），不负责落库。
async fn fetch_content(s: &AppState, db: &UserDb, q: &ContentQ) -> AppResult<BookContent> {
    let source = load_source(&s.shared, &q.source).await?;
    let chapter = BookChapter {
        url: q.chapter_url.clone(),
        // 书籍地址用于按 book_key 预载跨请求变量/cache（老客户端可能不传）
        book_url: q.book_url.clone().filter(|s| !s.trim().is_empty()),
        ..Default::default()
    };
    let store = match chapter.book_url.as_deref() {
        Some(bu) if !bu.trim().is_empty() => {
            let key = web_book::book_key(&source, bu);
            Some(book_store_for(&db.0, &key).await)
        }
        _ => None,
    };
    let mut c = if source.book_source_type == 2 {
        // 漫画源：只抽图片列表，content 置空以保持字段类型不变
        let imgs =
            web_book::chapter_images_book(s.fetcher.as_ref(), &source, &chapter, store.as_ref())
                .await?;
        BookContent {
            book_url: chapter.book_url.clone().unwrap_or_default(),
            url: chapter.url.clone(),
            title: chapter.title.clone(),
            content: Some(String::new()),
            chapter_index: chapter.index,
            content_type: "image".into(),
            images_json: Some(serde_json::to_string(&imgs)?),
            ..Default::default()
        }
    } else {
        web_book::chapter_content_book(s.fetcher.as_ref(), &source, &chapter, store.as_ref())
            .await?
    };
    c.origin = source.book_source_url.clone();
    if let Some(st) = &store {
        persist_book_changes(&db.0, st.take_changes()).await;
    }
    Ok(c)
}

/// 解析图片缓存 JSON；兼容旧的裸数组形态，缺失/损坏时返回空列表。
pub(super) fn decode_cached_images(raw: Option<&str>) -> (Vec<crate::entities::BookImage>, bool) {
    let Some(raw) = raw else {
        return (Vec::new(), false);
    };
    if let Ok(v) = serde_json::from_str::<web_book::ChapterImages>(raw) {
        return (v.images, v.truncated);
    }
    if let Ok(list) = serde_json::from_str::<Vec<crate::entities::BookImage>>(raw) {
        return (list, false);
    }
    (Vec::new(), false)
}

// ---------------- 书内全文搜索（仅已缓存章节） ----------------

#[derive(Deserialize)]
pub struct BookSearchQ {
    pub book_id: String,
    pub q: String,
    pub limit: Option<usize>,
}

pub(super) const SEARCH_TIMEOUT_SECS: u64 = 5;
pub(super) const SEARCH_MAX_QUERY_CHARS: usize = 200;

/// 找到首个命中并生成上下文片段。返回 `(snippet, 字符偏移, 本章命中次数)`。
/// SQL 的 LIKE 对 ASCII 大小写不敏感，这里做同样的回退查找。
pub(super) fn find_snippet(content: &str, q: &str) -> Option<(String, usize, usize)> {
    let lower = content.to_lowercase();
    let ql = q.to_lowercase();
    // 命中次数按 LIKE 语义做 ASCII 大小写不敏感统计
    let count = lower.matches(&ql).count();
    let byte = if let Some(idx) = content.find(q) {
        idx
    } else {
        let idx = lower.find(&ql)?;
        let char_idx = lower[..idx].chars().count();
        content
            .char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(0)
    };
    let char_off = content[..byte].chars().count();
    let total = content.chars().count();
    let qlen = q.chars().count();
    let start = char_off.saturating_sub(40);
    let end = (char_off + qlen + 40).min(total);
    let mut snippet: String = content.chars().skip(start).take(end - start).collect();
    if start > 0 {
        snippet.insert(0, '…');
    }
    if end < total {
        snippet.push('…');
    }
    Some((snippet, char_off, count))
}

pub(super) async fn book_search(
    State(s): State<AppState>,
    _u: AuthUser,
    _db: UserDb,
    Query(q): Query<BookSearchQ>,
) -> AppResult<Json<serde_json::Value>> {
    let book_id = q.book_id.trim();
    if book_id.is_empty() {
        return Err(AppError::BadRequest("book_id 不能为空".into()));
    }
    let query = q.q.trim();
    if query.is_empty() {
        return Err(AppError::BadRequest("q 不能为空".into()));
    }
    if query.chars().count() > SEARCH_MAX_QUERY_CHARS {
        return Err(AppError::BadRequest(format!(
            "q 最多 {SEARCH_MAX_QUERY_CHARS} 字"
        )));
    }
    let limit = q.limit.unwrap_or(20).clamp(1, 50);
    let started = Instant::now();
    // 目录即书：直接扫本书的章节文件，不依赖缓存表。
    let opened = match s.store().open_book(book_id).await {
        Ok(v) => v,
        Err(err) => {
            tracing::warn!(book_id, error = %err, "open book dir for search failed");
            None
        }
    };
    let Some(book) = opened else {
        return Ok(Json(json!({
            "ok": true,
            "book_id": book_id,
            "query": query,
            "limit": limit,
            "truncated": false,
            "hits": [],
            "total_chapters": 0,
            "cached_chapters": 0,
            "uncached_chapters": 0,
            "complete": false,
            "note": "这本书还没有本地目录，无法搜索；请先打开一次或整本下载",
            "elapsed_ms": started.elapsed().as_millis() as u64,
        })));
    };
    search_book_dir(&book, book_id, query, limit, started).await
}

/// 目录书的书内搜索：逐章读文件、按纯文本命中。只统计已落盘的实体章节，
/// 占位章不算「已覆盖」，避免把部分结果误报为完整结果。
async fn search_book_dir(
    book: &store_read::OpenedBook,
    book_id: &str,
    query: &str,
    limit: usize,
    started: Instant,
) -> AppResult<Json<serde_json::Value>> {
    let scan = async {
        let mut hits: Vec<serde_json::Value> = Vec::new();
        let mut total = 0i64;
        let mut cached = 0i64;
        let mut truncated = false;
        for (pos, item) in book.meta.chapters.iter().enumerate() {
            if item.is_volume {
                continue;
            }
            total += 1;
            let Some(body) = store_read::load_chapter(&book.dir, item)
                .await
                .ok()
                .flatten()
            else {
                continue;
            };
            cached += 1;
            if hits.len() >= limit {
                truncated = true;
                continue;
            }
            let Some((snippet, offset, match_count)) = find_snippet(&body.text, query) else {
                continue;
            };
            hits.push(json!({
                "chapter_index": pos,
                "chapter_url": item.url.clone().unwrap_or_else(|| {
                    crate::ebook_source::local_chapter_url(book_id, &item.id)
                }),
                "chapter_title": item.title,
                "match_count": match_count,
                "offset": offset,
                "snippet": snippet,
            }));
        }
        (hits, total, cached, truncated)
    };
    let (hits, total, cached, truncated) =
        tokio::time::timeout(Duration::from_secs(SEARCH_TIMEOUT_SECS), scan)
            .await
            .map_err(|_| {
                AppError::Timeout(format!(
                    "书内搜索超过 {SEARCH_TIMEOUT_SECS}s 预算，请缩短关键词"
                ))
            })?;
    let uncached = (total - cached).max(0);
    let complete = uncached == 0 && total > 0;
    let note = if total == 0 {
        "目录为空，无法判断是否覆盖全书"
    } else if uncached == 0 {
        "已覆盖全部章节"
    } else {
        "仅搜索已落盘章节，未抓取章节未参与检索"
    };
    Ok(Json(json!({
        "ok": true,
        "book_id": book_id,
        "query": query,
        "limit": limit,
        "truncated": truncated,
        "hits": hits,
        "total_chapters": total,
        "cached_chapters": cached,
        "uncached_chapters": uncached,
        "complete": complete,
        "note": note,
        "elapsed_ms": started.elapsed().as_millis() as u64,
    })))
}

// ---------------- 整本缓存 / 缓存清理 ----------------

#[derive(Deserialize)]
pub struct CacheAllQ {
    #[serde(alias = "book_id")]
    pub book_url: String,
    pub source: Option<String>,
    /// 本次最多抓取的章节数（默认 200，上限 500），防止一次请求跑太久
    pub limit: Option<usize>,
}

#[derive(Deserialize, Default)]
pub struct CacheClearQ {
    /// 缺省表示清空全部临时缓存
    #[serde(default, alias = "book_url", alias = "book_id")]
    pub book_id: Option<String>,
}

// `index`/`bytes` 供构造侧记录进度与诊断，部分分支只读取状态码而不读字段；保留完整载荷便于排查。
#[allow(dead_code)]
pub(super) enum CacheOutcome {
    Cached {
        index: i64,
        bytes: i64,
    },
    Failed {
        index: i64,
        url: String,
        title: Option<String>,
        error: String,
    },
}

pub(super) async fn cache_all(
    State(s): State<AppState>,
    u: AuthUser,
    _db: UserDb,
    Json(q): Json<CacheAllQ>,
) -> AppResult<Json<serde_json::Value>> {
    // 整本抓取会占用全局临时缓存与书源配额，属于管理端运维操作。
    crate::auth::ensure_admin(&u)?;
    let started = Instant::now();
    let book_url = q.book_url.trim().to_string();
    if book_url.is_empty() {
        return Err(AppError::BadRequest("book_url 不能为空".into()));
    }
    let chapters: Vec<BookChapter> = sqlx::query_as(
        "SELECT url, title, is_volume, base_url, book_url, \"index\", is_vip, is_pay, \
         resource_url, tag, start, \"end\", update_time, word_count FROM library_chapters \
         WHERE book_url = ?1 ORDER BY \"index\"",
    )
    .bind(&book_url)
    .fetch_all(&s.library)
    .await?;
    if chapters.is_empty() {
        return Err(AppError::BadRequest(
            "目录未缓存，请先调用 GET /api/book/toc".into(),
        ));
    }
    let source_id = match q.source.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => s.to_string(),
        None => {
            let origin: Option<String> =
                sqlx::query_scalar("SELECT origin FROM library_books WHERE book_url = ?1")
                    .bind(&book_url)
                    .fetch_optional(&s.library)
                    .await?;
            origin
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| AppError::BadRequest("缺少 source，且书目未记录书源".into()))?
        }
    };
    let source = load_source(&s.shared, &source_id).await?;
    // 目录优先：已经落进书目录的章节算已缓存，不重复抓取。
    let cached_set: HashSet<String> = match crate::library_store::usage::cached_chapter_urls(
        &s.store(),
        &book_url,
    )
    .await
    {
        Ok(Some(v)) => v,
        Ok(None) => HashSet::new(),
        Err(e) => {
            tracing::warn!(book = %book_url, error = %e, "scan cached chapters from dir failed");
            HashSet::new()
        }
    };
    let total_chapters = chapters.len();
    let mut pending: Vec<BookChapter> = chapters
        .into_iter()
        .filter(|c| !c.is_volume && !cached_set.contains(&c.url))
        .collect();
    let already_cached = total_chapters - pending.len();
    let max_chapters = q.limit.unwrap_or(200).clamp(1, 500);
    let limited = pending.len() > max_chapters;
    pending.truncate(max_chapters);

    let used_before = library::stats(&s.library, s.cfg.library_temp_ttl_secs)
        .await
        .total_bytes;
    let attempted = pending.len();
    let pool = s.library.clone();
    let src = source.clone();
    let bu = book_url.clone();
    let store = s.store();

    let outcomes: Vec<CacheOutcome> = stream::iter(pending.into_iter().map(|ch| {
        let pool = pool.clone();
        let src = src.clone();
        let bu = bu.clone();
        let store = store.clone();
        async move {
            let mut chapter = ch.clone();
            if chapter.book_url.as_deref().unwrap_or("").trim().is_empty() {
                chapter.book_url = Some(bu.clone());
            }
            let idx = chapter.index;
            let url = chapter.url.clone();
            let title = chapter.title.clone();
            match web_book::chapter_content(&src, &chapter).await {
                Ok(mut c) => {
                    if c.book_url.trim().is_empty() {
                        c.book_url = bu.clone();
                    }
                    if c.url.trim().is_empty() {
                        c.url = url.clone();
                    }
                    c.origin = src.book_source_url.clone();
                    c.chapter_index = idx;
                    let size = c.content.as_deref().map(|s| s.len()).unwrap_or(0) as i64;
                    // 与单章读取一致：空正文/零图不写缓存，避免整批预取把空白固化下来。
                    if content_is_empty(&c) {
                        return CacheOutcome::Cached {
                            index: idx,
                            bytes: 0,
                        };
                    }
                    // 目录是正文唯一副本：只有真正写进书目录的章节才算缓存。
                    // 漫画图片由整本下载 worker 下载后写页表，这里不落任何清单。
                    match save_text_prefer_dir(&store, &pool, &c, Some(&src)).await {
                        Ok(true) => CacheOutcome::Cached {
                            index: idx,
                            bytes: size,
                        },
                        Ok(false) => CacheOutcome::Failed {
                            index: idx,
                            url,
                            title,
                            error: "目录里没有这一章（或该章是漫画图片，请用整本下载）".into(),
                        },
                        Err(e) => CacheOutcome::Failed {
                            index: idx,
                            url,
                            title,
                            error: format!("{e}"),
                        },
                    }
                }
                Err(e) => CacheOutcome::Failed {
                    index: idx,
                    url,
                    title,
                    error: format!("{e}"),
                },
            }
        }
    }))
    .buffer_unordered(3)
    .collect()
    .await;

    let mut cached = 0usize;
    let mut cached_bytes = 0i64;
    let mut failures: Vec<serde_json::Value> = Vec::new();
    for o in outcomes {
        match o {
            CacheOutcome::Cached { bytes, .. } => {
                cached += 1;
                cached_bytes += bytes;
            }
            CacheOutcome::Failed {
                index,
                url,
                title,
                error,
            } => failures.push(json!({
                "chapter_index": index,
                "chapter_url": url,
                "chapter_title": title,
                "error": error,
            })),
        }
    }
    failures.sort_by_key(|v| v["chapter_index"].as_i64().unwrap_or(0));
    Ok(Json(json!({
        "ok": true,
        "book_url": book_url,
        "source": source_id,
        "total_chapters": total_chapters,
        "already_cached": already_cached,
        "attempted": attempted,
        "cached": cached,
        "failed": failures.len(),
        "limited": limited,
        "limit": max_chapters,
        "used_bytes_before": used_before,
        "used_bytes_after": used_before + cached_bytes,
        "failures": failures,
        "elapsed_ms": started.elapsed().as_millis() as u64,
    })))
}

/// 清空正文缓存：`book_id` 有值按书清，缺省清全部临时缓存。
///
/// 正文只存在书目录里，清理就是把目录移进回收站，再把书目上的冗余统计归零。
/// 馆藏（`tier=collection`）不参与：那些正文只能由管理员「移出馆藏」后再清理，
/// 避免任意账号把全局共享的馆藏内容删掉。返回 (清理章节数, 释放字节数)。
pub(crate) async fn clear_content_cache(
    lib: &SqlitePool,
    store: &crate::library_store::Store,
    book_id: Option<&str>,
) -> anyhow::Result<(u64, i64, u64)> {
    let scope = book_id.map(str::trim).filter(|s| !s.is_empty());
    let targets: Vec<(String, i64, i64, i64)> = match scope {
        Some(id) => {
            let row: Option<(String, i64, i64, i64)> = sqlx::query_as(
                "SELECT COALESCE(tier,''), COALESCE(cached_chapters,0), \
                        COALESCE(content_bytes,0), COALESCE(image_bytes,0) \
                 FROM library_books WHERE book_url = ?1",
            )
            .bind(id)
            .fetch_optional(lib)
            .await?;
            match row {
                Some((tier, _, _, _)) if tier == library::TIER_COLLECTION => {
                    anyhow::bail!("该书已入馆，请先移出馆藏再清理正文");
                }
                Some((_tier, chapters, content, images)) => {
                    vec![(id.to_string(), chapters, content, images)]
                }
                None => vec![(id.to_string(), 0, 0, 0)],
            }
        }
        None => {
            let rows: Vec<(String, i64, i64, i64)> = sqlx::query_as(
                "SELECT book_url, COALESCE(cached_chapters,0), COALESCE(content_bytes,0), \
                        COALESCE(image_bytes,0) FROM library_books WHERE tier = 'temp'",
            )
            .fetch_all(lib)
            .await?;
            rows
        }
    };

    let mut chapters = 0u64;
    let mut freed = 0i64;
    let mut trashed = 0u64;
    for (book_url, cached, content, images) in targets {
        match store.move_to_trash(&book_url).await {
            Ok(true) => trashed += 1,
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(book = %book_url, error = %e, "move cleared book dir to trash failed")
            }
        }
        sqlx::query(
            "UPDATE library_books SET cached_chapters = 0, content_bytes = 0, image_bytes = 0 \
             WHERE book_url = ?1",
        )
        .bind(&book_url)
        .execute(lib)
        .await?;
        chapters += cached.max(0) as u64;
        freed += content + images;
    }
    // 有界归还空闲页，避免文件只涨不落。
    let _ = crate::db::reclaim_pages(lib, 1024).await;
    Ok((chapters, freed, trashed))
}

pub(super) async fn cache_clear(
    State(s): State<AppState>,
    u: AuthUser,
    _db: UserDb,
    Json(q): Json<CacheClearQ>,
) -> AppResult<Json<serde_json::Value>> {
    crate::auth::ensure_admin(&u)?;
    let scope = q
        .book_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (deleted, freed, trashed) = clear_content_cache(&s.library, &s.store(), scope)
        .await
        .map_err(|e| AppError::BadRequest(e.to_string()))?;
    Ok(Json(json!({
        "ok": true,
        "scope": if scope.is_some() { "book" } else { "temp" },
        "book_id": scope,
        "deleted": deleted,
        "bytes_freed": freed,
        "trashed": trashed,
    })))
}

/// 回收过期临时缓存：`tier=temp` 且超过 TTL 未访问的书整本删除。
///
/// 馆藏永不参与（不设容量上限，只做占用监控）。
pub(super) async fn cache_trim(
    State(s): State<AppState>,
    u: AuthUser,
    _db: UserDb,
) -> AppResult<Json<serde_json::Value>> {
    crate::auth::ensure_admin(&u)?;
    let used_before = library::stats(&s.library, s.cfg.library_temp_ttl_secs)
        .await
        .total_bytes;
    let report = library::cleanup_temp(&s.library, s.cfg.library_temp_ttl_secs).await?;
    let used_after = library::stats(&s.library, s.cfg.library_temp_ttl_secs)
        .await
        .total_bytes;
    Ok(Json(json!({
        "ok": true,
        "used_bytes_before": used_before,
        "used_bytes_after": used_after,
        "deleted": report.contents,
        "books_deleted": report.books,
        "bytes_freed": (used_before - used_after).max(0),
    })))
}

/// 换源：按书名+作者在其他书源里搜索，返回匹配项（不自动切换，由前端选择）。
pub(super) async fn switch_source(
    State(s): State<AppState>,
    _u: AuthUser,
    Json(q): Json<SwitchQ>,
) -> AppResult<Json<Vec<SearchBook>>> {
    let sources = load_sources(&s.shared).await?;
    let all = web_book::search_all(&sources, &q.name, 1).await;
    let name = q.name.trim().to_lowercase();
    let author = q.author.as_deref().unwrap_or("").trim().to_lowercase();
    let candidates = all.into_iter().filter(|b| {
        let bn = b.name.as_deref().unwrap_or("").trim().to_lowercase();
        let ba = b.author.as_deref().unwrap_or("").trim().to_lowercase();
        let name_ok = bn == name || bn.contains(&name);
        let author_ok = author.is_empty() || ba == author;
        name_ok && author_ok
    });
    let out: Vec<SearchBook> = match q.exclude_source.as_deref() {
        Some(ex) => candidates
            .filter(|b| b.origin.as_deref() != Some(ex))
            .collect(),
        None => candidates.collect(),
    };
    Ok(Json(out))
}

/// 替换规则是否真正执行：开关打开且这本书有在线书源。
fn replace_applies(use_replace: bool, source: &str) -> bool {
    use_replace && !source.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::{blocks_json, replace_applies};

    #[test]
    fn replace_only_applies_to_online_sources() {
        assert!(replace_applies(true, "https://source.test"));
        assert!(!replace_applies(true, ""));
        assert!(!replace_applies(true, "   "));
        assert!(!replace_applies(false, "https://source.test"));
    }

    #[test]
    fn blocks_json_maps_heading_paragraph_and_image() {
        let v = blocks_json(
            "<h2>标题</h2><p>正文</p>\
             <div class=\"oread-img\"><img src=\"https://a.test/x.jpg\" alt=\"图\"/></div>\
             <ul><li>一</li><li>二</li></ul>\
             <pre>fn main() {\n    ok();\n}</pre>",
        );
        assert_eq!(
            v,
            serde_json::json!([
                {"type": "heading", "level": 2, "text": "标题"},
                {"type": "paragraph", "text": "正文"},
                {"type": "image", "src": "https://a.test/x.jpg", "alt": "图"},
                {"type": "list", "items": [
                    {"level": 0, "ordered": false, "text": "一"},
                    {"level": 0, "ordered": false, "text": "二"}
                ]},
                {"type": "code", "text": "fn main() {\n    ok();\n}"}
            ])
        );
    }

    #[test]
    fn blocks_json_maps_table_and_math() {
        let v = blocks_json(
            "<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>\
             <div><math display=\"block\"><mfrac><mn>1</mn><mn>2</mn></mfrac></math></div>",
        );
        assert_eq!(v[0]["type"], "table");
        assert_eq!(v[0]["rows"][0]["header"], true);
        assert_eq!(v[0]["rows"][1]["cells"][1]["text"], "2");
        assert_eq!(v[1]["type"], "math");
        assert_eq!(v[1]["text"], "(1)/(2)");
        assert!(v[1]["mathml"].as_str().unwrap().contains("<mfrac>"));
    }

    #[test]
    fn blocks_json_maps_divider() {
        let v = blocks_json("<p>上</p><hr/><p>下</p>");
        assert_eq!(
            v,
            serde_json::json!([
                {"type": "paragraph", "text": "上"},
                {"type": "divider"},
                {"type": "paragraph", "text": "下"}
            ])
        );
    }
}
