//! books 路由的 store 部分（move-only 从 books.rs 拆出）。
//!
//! 内容层（书目源字段 / 目录 / 正文）落在馆藏库 `library.db`，全局共享；
//! 用户层（分组、自定义封面/简介/标签、排序、`dur_*`）仍在用户库 `book_meta`。
//! 写书时两边各写自己那份，读书时以馆藏为准、用用户库覆盖个人字段。

use sqlx::SqlitePool;

use crate::entities::{Book, BookChapter};
use crate::library::{self, LibraryBook};
use crate::library_store::{meta, Store};

// ---------------- 书目 ----------------

/// 馆藏状态行 → `Book`（只带来源/计数等状态字段；书目字段来自书目录）。
fn book_from_library(l: &LibraryBook) -> Book {
    Book {
        book_url: l.book_url.clone(),
        toc_url: l.toc_url.clone(),
        origin: l.origin.clone(),
        origin_name: l.origin_name.clone(),
        charset: l.charset.clone(),
        book_source_type: l.book_source_type,
        latest_chapter_title: l.latest_chapter_title.clone(),
        latest_chapter_time: l.latest_chapter_time,
        total_chapter_num: l.total_chapter_num,
        word_count: l.word_count.clone(),
        ..Default::default()
    }
}

/// 书目录元数据 → `Book` 的书目字段。占位书名不写进 `Book`。
fn overlay_file_fields(base: &mut Book, file: &meta::FileMeta) {
    if let Some(title) = file.real_title() {
        base.name = Some(title.to_string());
    }
    base.author = file.author.clone();
    base.intro = file.intro.clone();
    base.kind = Some(file.kind.to_string());
    base.cover_url = file.cover_url.clone();
}

/// 把用户库里的个人字段覆盖到馆藏基线上。
///
/// 只覆盖用户字段：分组、自定义封面/简介/标签、排序、`can_update`、`dur_*`、`variable`。
/// 书源能重新提供的字段（书名/作者/封面/简介/章节数等）一律以馆藏为准。
fn overlay_user_fields(base: &mut Book, user: Book) {
    base.group = user.group;
    base.custom_tag = user.custom_tag;
    base.custom_cover_url = user.custom_cover_url;
    base.custom_intro = user.custom_intro;
    base.dur_chapter_title = user.dur_chapter_title;
    base.dur_chapter_index = user.dur_chapter_index;
    base.dur_chapter_pos = user.dur_chapter_pos;
    base.dur_chapter_time = user.dur_chapter_time;
    base.can_update = user.can_update;
    base.order = user.order;
    base.origin_order = user.origin_order;
    base.variable = user.variable;
    base.last_check_time = user.last_check_time;
    base.last_check_count = user.last_check_count;
}

/// 写入解析/抓取得到的书籍信息。
///
/// 1. `library_books`：只写来源/计数等状态列，书目字段一律不落库；
/// 2. 书目录：`meta::ensure` 只补空字段，已有真实书名/作者不会被抓取覆盖；
/// 3. 用户库 `book_meta`：个人投影，书目字段取书目录的最终值。
///
/// 馆藏层的 `tier` / `collected_at` 不在这里改：入馆/移出是独立的管理动作。
pub(crate) async fn save_book_meta(
    store: &Store,
    lib: &SqlitePool,
    pool: &SqlitePool,
    b: &Book,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO library_books \
         (book_url, toc_url, origin, origin_name, charset, book_source_type, \
          latest_chapter_title, latest_chapter_time, total_chapter_num, word_count, \
          last_accessed_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11) \
         ON CONFLICT(book_url) DO UPDATE SET \
          toc_url=COALESCE(excluded.toc_url, library_books.toc_url), \
          origin=COALESCE(excluded.origin, library_books.origin), \
          origin_name=COALESCE(excluded.origin_name, library_books.origin_name), \
          charset=COALESCE(NULLIF(excluded.charset, ''), library_books.charset), \
          book_source_type=CASE WHEN excluded.book_source_type > 0 \
                                THEN excluded.book_source_type ELSE library_books.book_source_type END, \
          latest_chapter_title=COALESCE(NULLIF(excluded.latest_chapter_title, ''), \
                                        library_books.latest_chapter_title), \
          latest_chapter_time=CASE WHEN excluded.latest_chapter_time > 0 \
                                   THEN excluded.latest_chapter_time \
                                   ELSE library_books.latest_chapter_time END, \
          total_chapter_num=CASE WHEN excluded.total_chapter_num > 0 \
                                 THEN excluded.total_chapter_num \
                                 ELSE library_books.total_chapter_num END, \
          word_count=COALESCE(NULLIF(excluded.word_count, ''), library_books.word_count), \
          last_accessed_at=excluded.last_accessed_at",
    )
    .bind(&b.book_url)
    .bind(&b.toc_url)
    .bind(&b.origin)
    .bind(&b.origin_name)
    .bind(&b.charset)
    .bind(b.book_source_type)
    .bind(&b.latest_chapter_title)
    .bind(b.latest_chapter_time)
    .bind(b.total_chapter_num)
    .bind(&b.word_count)
    .bind(library::now_ms())
    .execute(lib)
    .await?;

    // 书目录是书目权威：只补空字段，占位书名才会被真实书名替换。
    let seed = meta::Seed::from_book(b);
    meta::ensure(store, &b.book_url, &seed).await?;
    meta::after_write(lib, store, &b.book_url).await;
    let file = meta::read(store, &b.book_url).await.ok().flatten();

    // 用户库：整行照旧写入。书目字段取自书目录，个人字段沿用本次调用的值。
    let name = file
        .as_ref()
        .and_then(|f| f.real_title())
        .map(str::to_string);
    let author = file.as_ref().and_then(|f| f.author.clone());
    let cover_url = file.as_ref().and_then(|f| f.cover_url.clone());
    let intro = file.as_ref().and_then(|f| f.intro.clone());
    sqlx::query(
        "INSERT INTO book_meta \
         (book_url, toc_url, origin, origin_name, name, author, kind, cover_url, intro, charset, \
          book_source_type, \"group\", latest_chapter_title, latest_chapter_time, total_chapter_num, \
          dur_chapter_title, dur_chapter_index, dur_chapter_pos, dur_chapter_time, word_count, \
          can_update, \"order\", origin_order, variable, custom_tag, custom_cover_url, custom_intro) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27) \
         ON CONFLICT(book_url) DO UPDATE SET \
          toc_url=COALESCE(excluded.toc_url, book_meta.toc_url), \
          origin=COALESCE(excluded.origin, book_meta.origin), \
          origin_name=COALESCE(excluded.origin_name, book_meta.origin_name), \
          name=COALESCE(NULLIF(excluded.name, ''), book_meta.name), \
          author=COALESCE(NULLIF(excluded.author, ''), book_meta.author), \
          kind=COALESCE(NULLIF(excluded.kind, ''), book_meta.kind), \
          cover_url=COALESCE(NULLIF(excluded.cover_url, ''), book_meta.cover_url), \
          intro=COALESCE(NULLIF(excluded.intro, ''), book_meta.intro), \
          charset=COALESCE(NULLIF(excluded.charset, ''), book_meta.charset), \
          book_source_type=CASE WHEN excluded.book_source_type > 0 \
                                THEN excluded.book_source_type ELSE book_meta.book_source_type END, \
          latest_chapter_title=COALESCE(NULLIF(excluded.latest_chapter_title, ''), \
                                        book_meta.latest_chapter_title), \
          latest_chapter_time=CASE WHEN excluded.latest_chapter_time > 0 \
                                   THEN excluded.latest_chapter_time \
                                   ELSE book_meta.latest_chapter_time END, \
          total_chapter_num=CASE WHEN excluded.total_chapter_num > 0 THEN excluded.total_chapter_num \
                                 ELSE book_meta.total_chapter_num END, \
          word_count=COALESCE(NULLIF(excluded.word_count, ''), book_meta.word_count)",
    )
    .bind(&b.book_url)
    .bind(&b.toc_url)
    .bind(&b.origin)
    .bind(&b.origin_name)
    .bind(name.as_deref().or(b.name.as_deref()))
    .bind(author.as_deref().or(b.author.as_deref()))
    .bind(&b.kind)
    .bind(cover_url.as_deref().or(b.cover_url.as_deref()))
    .bind(intro.as_deref().or(b.intro.as_deref()))
    .bind(&b.charset)
    .bind(b.book_source_type)
    .bind(&b.group)
    .bind(&b.latest_chapter_title)
    .bind(b.latest_chapter_time)
    .bind(b.total_chapter_num)
    .bind(&b.dur_chapter_title)
    .bind(b.dur_chapter_index)
    .bind(b.dur_chapter_pos)
    .bind(b.dur_chapter_time)
    .bind(&b.word_count)
    .bind(b.can_update)
    .bind(b.order)
    .bind(b.origin_order)
    .bind(&b.variable)
    .bind(&b.custom_tag)
    .bind(&b.custom_cover_url)
    .bind(&b.custom_intro)
    .execute(pool)
    .await?;
    Ok(())
}

/// 读书目：馆藏状态 + 书目录元数据，用户库覆盖个人字段。
///
/// 只有用户库有行（历史数据）时直接返回该行；只有馆藏有行时（别的账号抓过这本书）
/// 也能读到完整书目，第二个账号不必重新抓详情。
pub(crate) async fn load_book_meta(
    store: &Store,
    lib: &SqlitePool,
    pool: &SqlitePool,
    book_url: &str,
) -> anyhow::Result<Option<Book>> {
    let src = library::load_book(lib, book_url).await?;
    let file = meta::read(store, book_url).await.ok().flatten();
    let user: Option<Book> =
        sqlx::query_as::<_, Book>("SELECT * FROM book_meta WHERE book_url = ?")
            .bind(book_url)
            .fetch_optional(pool)
            .await?;
    Ok(match (src, user) {
        (None, None) => None,
        (None, Some(user)) => Some(user),
        (Some(src), user) => {
            let mut book = book_from_library(&src);
            if let Some(file) = &file {
                overlay_file_fields(&mut book, file);
            }
            if let Some(user) = user {
                // 文件里没有书目时才回退到用户库的本地副本。
                if file.is_none() {
                    book.name = book.name.or(user.name.clone());
                    book.author = book.author.or(user.author.clone());
                    book.kind = book.kind.or(user.kind.clone());
                    book.cover_url = book.cover_url.or(user.cover_url.clone());
                    book.intro = book.intro.or(user.intro.clone());
                }
                overlay_user_fields(&mut book, user);
            }
            Some(book)
        }
    })
}

// ---------------- 目录（馆藏） ----------------

/// 目录缓存读取：TTL 内存在任意章节则整体命中（一次 SELECT 避免 N 次查询）。
///
/// 馆藏层（`tier=collection`）不按 TTL 过期：书源失效后，已入馆的书仍要能打开目录。
pub(crate) async fn load_cached_chapters(
    lib: &SqlitePool,
    book_url: &str,
    ttl_secs: i64,
) -> anyhow::Result<Option<Vec<BookChapter>>> {
    let fresh: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM library_chapters \
         WHERE book_url = ?1 \
           AND (updated_at >= datetime('now', ?2) \
                OR EXISTS (SELECT 1 FROM library_books b \
                           WHERE b.book_url = ?1 AND b.tier = 'collection'))",
    )
    .bind(book_url)
    .bind(format!("-{ttl_secs} seconds"))
    .fetch_one(lib)
    .await?;
    if fresh == 0 {
        return Ok(None);
    }
    load_chapters(lib, book_url).await
}

/// 忽略 TTL 读取已缓存的目录：回源失败时作为兜底，避免书源失效就完全打不开。
pub(crate) async fn load_any_chapters(
    lib: &SqlitePool,
    book_url: &str,
) -> anyhow::Result<Option<Vec<BookChapter>>> {
    let exists: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_chapters WHERE book_url = ?1")
            .bind(book_url)
            .fetch_one(lib)
            .await?;
    if exists == 0 {
        return Ok(None);
    }
    load_chapters(lib, book_url).await
}

async fn load_chapters(
    lib: &SqlitePool,
    book_url: &str,
) -> anyhow::Result<Option<Vec<BookChapter>>> {
    let rows: Vec<BookChapter> = sqlx::query_as(
        "SELECT url, title, is_volume, base_url, book_url, \"index\", is_vip, is_pay, \
         resource_url, tag, start, \"end\", update_time, word_count FROM library_chapters \
         WHERE book_url = ?1 ORDER BY \"index\"",
    )
    .bind(book_url)
    .fetch_all(lib)
    .await?;
    library::touch_book(lib, book_url).await;
    Ok(Some(rows))
}

/// 目录整本刷新：先清旧章节再写入，避免目录缩短后残留脏数据。
///
/// 同时回写馆藏书目的 `total_chapter_num` / `checked_at`，让列表页不必再聚合目录表。
pub(crate) async fn save_chapters(
    lib: &SqlitePool,
    book_url: &str,
    chapters: &[BookChapter],
) -> anyhow::Result<()> {
    // 整本替换放在一个事务里：抓取/解析中途失败时不会留下半份目录。
    let mut tx = lib.begin().await?;
    sqlx::query("DELETE FROM library_chapters WHERE book_url = ?")
        .bind(book_url)
        .execute(&mut *tx)
        .await?;
    for c in chapters {
        sqlx::query(
            "INSERT INTO library_chapters \
             (book_url, url, title, is_volume, base_url, \"index\", is_vip, is_pay, resource_url, tag, start, \"end\", update_time, word_count, updated_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14, datetime('now')) \
             ON CONFLICT(book_url, url) DO UPDATE SET title=excluded.title, \
              is_volume=excluded.is_volume, base_url=excluded.base_url, \
              \"index\"=excluded.\"index\", is_vip=excluded.is_vip, is_pay=excluded.is_pay, \
              resource_url=excluded.resource_url, tag=excluded.tag, start=excluded.start, \
              \"end\"=excluded.\"end\", update_time=excluded.update_time, \
              word_count=excluded.word_count, updated_at=datetime('now')",
        )
        .bind(book_url)
        .bind(&c.url)
        .bind(&c.title)
        .bind(c.is_volume)
        .bind(&c.base_url)
        .bind(c.index)
        .bind(c.is_vip)
        .bind(c.is_pay)
        .bind(&c.resource_url)
        .bind(&c.tag)
        .bind(c.start)
        .bind(c.end)
        .bind(&c.update_time)
        .bind(c.word_count)
        .execute(&mut *tx)
        .await?;
    }
    let total = chapters.len() as i64;
    sqlx::query(
        "INSERT INTO library_books (book_url, total_chapter_num, checked_at, last_accessed_at) \
         VALUES (?1, ?2, ?3, ?3) \
         ON CONFLICT(book_url) DO UPDATE SET \
          total_chapter_num = CASE WHEN excluded.total_chapter_num > 0 \
                                   THEN excluded.total_chapter_num \
                                   ELSE library_books.total_chapter_num END, \
          checked_at = excluded.checked_at, last_accessed_at = excluded.last_accessed_at",
    )
    .bind(book_url)
    .bind(total)
    .bind(library::now_ms())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// 回写总章节数（只增不减，避免空目录把已有值清零）。
///
/// 馆藏层是唯一权威，同时把副本写回用户库 `book_meta`，
/// 让书架进度百分比等既有查询不必改口径。
pub(crate) async fn sync_total_chapter_num(
    lib: &SqlitePool,
    pool: &SqlitePool,
    book_url: &str,
    total: i64,
) -> anyhow::Result<()> {
    if total <= 0 {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO library_books (book_url, total_chapter_num) VALUES (?1, ?2) \
         ON CONFLICT(book_url) DO UPDATE SET total_chapter_num = excluded.total_chapter_num",
    )
    .bind(book_url)
    .bind(total)
    .execute(lib)
    .await?;
    let _ = sqlx::query(
        "INSERT INTO book_meta (book_url, total_chapter_num) VALUES (?1, ?2) \
         ON CONFLICT(book_url) DO UPDATE SET total_chapter_num = excluded.total_chapter_num",
    )
    .bind(book_url)
    .bind(total)
    .execute(pool)
    .await;
    Ok(())
}

/// 取书籍名称（用于替换规则的 scope 匹配）。书名只来自书目录。
pub(crate) async fn book_name_of(
    store: &Store,
    _lib: &SqlitePool,
    book_url: &str,
) -> anyhow::Result<String> {
    Ok(meta::title_of(store, book_url).await.unwrap_or_default())
}
