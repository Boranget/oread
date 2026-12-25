//! 书架路由单测（move-only 从 bookshelf.rs 拆出）。

use super::{
    apply_shelf_batch, progress_percent, record_progress, validate_position, SHELF_LIST_SQL,
};
use crate::models::BookshelfItem;
use sqlx::sqlite::SqlitePoolOptions;

/// 验收 P0 回归：书架里存在「未上报进度」的书时，列表 SQL 不能因
/// INTEGER → f64 解码失败而 500；同时验证 total_chapters 回退到 book_stats。
#[tokio::test]
async fn shelf_list_decodes_without_progress() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("open memory db");
    for ddl in [
        "CREATE TABLE bookshelf (book_id TEXT PRIMARY KEY, title TEXT, author TEXT, \
         cover TEXT, source_id TEXT, added_at TEXT)",
        "CREATE TABLE book_meta (book_url TEXT PRIMARY KEY, name TEXT, author TEXT, \
         cover_url TEXT, total_chapter_num INTEGER)",
        "CREATE TABLE book_stats (book_id TEXT PRIMARY KEY, total_chapters INTEGER)",
        "CREATE TABLE reading_progress (book_id TEXT PRIMARY KEY, chapter_index INTEGER, \
         position REAL, anchor_block INTEGER, anchor_item INTEGER, anchor_offset INTEGER, \
         updated_at TEXT)",
    ] {
        sqlx::query(ddl).execute(&pool).await.expect("ddl");
    }
    sqlx::query(
        "INSERT INTO bookshelf (book_id, title, author, added_at) \
         VALUES ('b1','书1','作者', datetime('now'))",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO book_meta (book_url, name, author, total_chapter_num) \
         VALUES ('b1','书1','作者',0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO book_stats (book_id, total_chapters) VALUES ('b1', 30)")
        .execute(&pool)
        .await
        .unwrap();

    let rows = sqlx::query_as::<_, BookshelfItem>(SHELF_LIST_SQL)
        .fetch_all(&pool)
        .await
        .expect("shelf list must decode without reading_progress row");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].position, 0.0);
    assert_eq!(rows[0].total_chapters, 30, "fallback to book_stats");
    assert_eq!(rows[0].reading_progress, 0.0);
}

/// 批量归还逐项独立：存在的书成功、不存在的书也成功（幂等），整体不回滚。
#[tokio::test]
async fn batch_remove_is_per_item_and_idempotent() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("open memory db");
    sqlx::query("CREATE TABLE bookshelf (book_id TEXT PRIMARY KEY, title TEXT, added_at TEXT)")
        .execute(&pool)
        .await
        .expect("ddl");
    for id in ["b1", "b2"] {
        sqlx::query(
            "INSERT INTO bookshelf (book_id, title, added_at) VALUES (?, ?, datetime('now'))",
        )
        .bind(id)
        .bind(format!("书{id}"))
        .execute(&pool)
        .await
        .unwrap();
    }

    let res = apply_shelf_batch(&pool, &["b1".to_string(), "missing".to_string()]).await;
    assert_eq!(res.len(), 2);
    assert!(res[0].ok);
    assert!(res[1].ok, "重复删除必须幂等");

    let res = apply_shelf_batch(&pool, &["b2".to_string()]).await;
    assert!(res[0].ok);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bookshelf")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

/// 进度百分比必须纳入章内 `position`：第 10 章读到 50% → (10+0.5)/30 = 35%。
#[tokio::test]
async fn shelf_progress_includes_intra_chapter_position() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("open memory db");
    for ddl in [
        "CREATE TABLE bookshelf (book_id TEXT PRIMARY KEY, title TEXT, author TEXT, \
         cover TEXT, source_id TEXT, added_at TEXT)",
        "CREATE TABLE book_meta (book_url TEXT PRIMARY KEY, name TEXT, author TEXT, \
         cover_url TEXT, total_chapter_num INTEGER)",
        "CREATE TABLE book_stats (book_id TEXT PRIMARY KEY, total_chapters INTEGER)",
        "CREATE TABLE reading_progress (book_id TEXT PRIMARY KEY, chapter_index INTEGER, \
         position REAL, anchor_block INTEGER, anchor_item INTEGER, anchor_offset INTEGER, \
         updated_at TEXT)",
    ] {
        sqlx::query(ddl).execute(&pool).await.expect("ddl");
    }
    sqlx::query(
        "INSERT INTO bookshelf (book_id, title, added_at) \
         VALUES ('b1','书1', datetime('now'))",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO book_meta (book_url, name, total_chapter_num) VALUES ('b1','书1',30)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO reading_progress (book_id, chapter_index, position, updated_at) \
         VALUES ('b1', 10, 0.5, datetime('now'))",
    )
    .execute(&pool)
    .await
    .unwrap();

    let rows = sqlx::query_as::<_, BookshelfItem>(SHELF_LIST_SQL)
        .fetch_all(&pool)
        .await
        .expect("shelf list with progress");
    assert!(
        (rows[0].reading_progress - 35.0).abs() < 1e-9,
        "got {}",
        rows[0].reading_progress
    );
}

/// 两个接口共用同一口径；position 越界时 clamp 到 0..1。
#[test]
fn progress_percent_uses_intra_chapter_position() {
    assert_eq!(progress_percent(0, 0.0, 100), 0.0);
    let p = progress_percent(1, 0.61, 100);
    assert!((p - 1.61).abs() < 1e-9, "got {p}");
    assert_eq!(progress_percent(99, 1.0, 100), 100.0);
    assert_eq!(progress_percent(0, 2.0, 10), 10.0, "position 上越界 clamp");
    assert_eq!(progress_percent(0, -1.0, 10), 0.0, "position 下越界 clamp");
    assert_eq!(progress_percent(5, 0.5, 0), 0.0, "无总章数时为 0");
    assert_eq!(progress_percent(100, 0.0, 100), 100.0);
}

/// 量纲边界：`0`、`1`、`1.0` 合法，`61`/负数/NaN 一律 400。
#[test]
fn progress_position_must_be_fraction() {
    for ok in [0.0, 1.0, 1.0_f64] {
        assert!(validate_position(ok).is_ok(), "{ok} 应通过");
    }
    for bad in [61.0, 100.0, -0.01, f64::NAN, f64::INFINITY] {
        assert!(validate_position(bad).is_err(), "{bad} 应被拒绝");
    }
}

/// 打开阅读页即落库：章号/比例不变时必须是 no-op（不刷新 `updated_at` 与 `last_read_at`），
/// 变了才写；`book_stats.read_chapters` 只增不减。
#[tokio::test]
async fn record_progress_is_idempotent() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("open memory db");
    for ddl in [
        "CREATE TABLE book_meta (book_url TEXT PRIMARY KEY, name TEXT, \
         total_chapter_num INTEGER)",
        "CREATE TABLE reading_progress (book_id TEXT PRIMARY KEY, chapter_index INTEGER, \
         position REAL, anchor_block INTEGER, anchor_item INTEGER, anchor_offset INTEGER, \
         updated_at TEXT)",
        "CREATE TABLE book_stats (book_id TEXT PRIMARY KEY, name TEXT, total_chapters INTEGER, \
         read_chapters INTEGER, last_read_at TEXT)",
    ] {
        sqlx::query(ddl).execute(&pool).await.expect("ddl");
    }
    sqlx::query("INSERT INTO book_meta (book_url, name, total_chapter_num) VALUES ('b1','书1',30)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO reading_progress (book_id, chapter_index, position, updated_at) \
         VALUES ('b1', 0, 0.0, '2000-01-01 00:00:00')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO book_stats (book_id, name, total_chapters, read_chapters, last_read_at) \
         VALUES ('b1','书1',30,1,'2000-01-01 00:00:00')",
    )
    .execute(&pool)
    .await
    .unwrap();

    // 同一页重复渲染：两行的时间戳都不得变化
    record_progress(&pool, "b1", 0, 0.0, Some(30), None)
        .await
        .expect("record");
    let (ci, pos, at): (i64, f64, String) =
        sqlx::query_as("SELECT chapter_index, position, updated_at FROM reading_progress")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((ci, pos), (0, 0.0));
    assert_eq!(at, "2000-01-01 00:00:00", "内容未变时不得写脏");
    let last: String = sqlx::query_scalar("SELECT last_read_at FROM book_stats")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(last, "2000-01-01 00:00:00", "内容未变时不得刷新阅读时间");

    // 翻到下一章：进度与统计都要更新，read_chapters 取较大值
    record_progress(&pool, "b1", 1, 0.5, Some(30), None)
        .await
        .expect("record");
    let (ci2, pos2, at2): (i64, f64, String) =
        sqlx::query_as("SELECT chapter_index, position, updated_at FROM reading_progress")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((ci2, pos2), (1, 0.5));
    assert_ne!(at2, "2000-01-01 00:00:00", "进度变化时必须刷新时间戳");
    let (rc, last2): (i64, String) =
        sqlx::query_as("SELECT read_chapters, last_read_at FROM book_stats")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rc, 2, "read_chapters = 章号 + 1");
    assert_ne!(last2, "2000-01-01 00:00:00", "进度变化时刷新最近阅读");

    // 章号/比例不变、只有锚点变化时也必须落库（翻页后停在段落中间）
    let anchor = crate::reading_anchor::ReadingAnchor {
        block: 4,
        item: 1,
        offset: 12,
    };
    record_progress(&pool, "b1", 1, 0.5, Some(30), Some(anchor))
        .await
        .expect("record anchor");
    let (ab, ai, ao): (Option<i64>, Option<i64>, Option<i64>) = sqlx::query_as(
        "SELECT anchor_block, anchor_item, anchor_offset FROM reading_progress WHERE book_id='b1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((ab, ai, ao), (Some(4), Some(1), Some(12)));
}
