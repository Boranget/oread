//! 馆藏领域逻辑单测：分层、TTL、采购单幂等与删除一致性。

use super::*;
use sqlx::sqlite::SqlitePoolOptions;

async fn pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("open memory db");
    sqlx::migrate!("./migrations/library")
        .run(&pool)
        .await
        .expect("library migrations");
    pool
}

async fn insert_book(
    pool: &SqlitePool,
    url: &str,
    tier: &str,
    collected: Option<i64>,
    accessed: i64,
) {
    sqlx::query(
        "INSERT INTO library_books (book_url, tier, collected_at, last_accessed_at) \
         VALUES (?1, ?2, ?3, ?4)",
    )
    .bind(url)
    .bind(tier)
    .bind(collected)
    .bind(accessed)
    .execute(pool)
    .await
    .expect("insert book");
}

fn test_store(tag: &str) -> crate::library_store::Store {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("oread-lib-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    crate::library_store::Store::new(dir)
}

async fn insert_cached(
    pool: &SqlitePool,
    book: &str,
    chapters: i64,
    text_bytes: i64,
    image_bytes: i64,
) {
    sqlx::query(
        "UPDATE library_books SET cached_chapters = ?2, content_bytes = ?3, image_bytes = ?4 \
         WHERE book_url = ?1",
    )
    .bind(book)
    .bind(chapters)
    .bind(text_bytes)
    .bind(image_bytes)
    .execute(pool)
    .await
    .expect("insert cached stats");
}

#[tokio::test]
async fn collect_and_release_are_idempotent() {
    let p = pool().await;
    insert_book(&p, "b1", TIER_TEMP, None, now_ms()).await;
    sqlx::query(
        "UPDATE library_books SET origin = 'https://src.example', origin_name = '示例源' \
         WHERE book_url = 'b1'",
    )
    .execute(&p)
    .await
    .unwrap();

    assert!(collect(&p, "b1").await.unwrap(), "首次入馆");
    assert!(!collect(&p, "b1").await.unwrap(), "重复入馆是幂等的");

    let b = load_book(&p, "b1").await.unwrap().expect("书目存在");
    assert_eq!(b.tier, TIER_COLLECTION);
    assert!(b.collected_at.is_some());
    assert!(b.origin.is_none(), "入馆即本地：清空临时来源");
    assert!(b.origin_name.is_none(), "入馆即本地：清空来源名");

    assert!(release(&p, "b1").await.unwrap(), "首次移出");
    assert!(!release(&p, "b1").await.unwrap(), "重复移出是幂等的");

    let b = load_book(&p, "b1").await.unwrap().expect("书目仍存在");
    assert_eq!(b.tier, TIER_TEMP);
    assert!(b.collected_at.is_none(), "移出后清空入馆时间");
}

#[tokio::test]
async fn release_cancels_active_job() {
    let p = pool().await;
    collect(&p, "b1").await.unwrap();
    let job = enqueue_job(&p, "b1", "src", 1).await.unwrap();
    assert!(release(&p, "b1").await.unwrap());
    let status: String = sqlx::query_scalar("SELECT status FROM library_jobs WHERE id = ?1")
        .bind(&job)
        .fetch_one(&p)
        .await
        .unwrap();
    assert_eq!(status, JOB_CANCELLED, "移出馆藏应停止后台下载");
}

#[tokio::test]
async fn cleanup_temp_only_removes_expired_temp_books() {
    let p = pool().await;
    let old = now_ms() - 40 * 86_400_000;
    insert_book(&p, "keep-collection", TIER_COLLECTION, Some(old), old).await;
    insert_book(&p, "drop-temp", TIER_TEMP, None, old).await;
    insert_book(&p, "keep-temp", TIER_TEMP, None, now_ms()).await;
    insert_cached(&p, "drop-temp", 1, 100, 50).await;

    let report = cleanup_temp(&p, 30 * 86_400).await.unwrap();
    assert_eq!(report.books, 1);
    assert_eq!(report.contents, 1);
    assert_eq!(report.bytes, 150);

    assert!(load_book(&p, "drop-temp").await.unwrap().is_none());
    assert!(load_book(&p, "keep-collection").await.unwrap().is_some());
    assert!(load_book(&p, "keep-temp").await.unwrap().is_some());
}

#[tokio::test]
async fn stats_report_layers_and_expired_books() {
    let p = pool().await;
    let old = now_ms() - 40 * 86_400_000;
    insert_book(&p, "c1", TIER_COLLECTION, Some(old), old).await;
    insert_book(&p, "t1", TIER_TEMP, None, old).await;
    insert_book(&p, "t2", TIER_TEMP, None, now_ms()).await;
    // 试读/搜索会先建书目行；没有书目录的行不算临时缓存（临时缓存页也不会列出）。
    insert_book(&p, "t3-orphan", TIER_TEMP, None, now_ms()).await;
    insert_cached(&p, "c1", 1, 10, 300).await;
    insert_cached(&p, "t1", 1, 20, 40).await;
    insert_cached(&p, "t2", 2, 5, 5).await;
    // 即使孤儿行带着计数，目录不存在也不计入。
    insert_cached(&p, "t3-orphan", 5, 99, 99).await;

    let store = test_store("stats");
    store.create_layout().unwrap();
    for url in ["t1", "t2"] {
        store
            .ensure_dirs(crate::library_store::Tier::Temp, url)
            .await
            .unwrap();
    }

    let st = stats(&p, &store, 30 * 86_400).await;
    assert_eq!(st.collection_books, 1);
    assert_eq!(st.temp_books, 2, "没有书目录的孤儿行不计入临时缓存");
    assert_eq!(st.temp_chapters, 3);
    assert_eq!(st.content_rows, 4);
    assert_eq!(st.content_bytes, 10 + 20 + 5);
    assert_eq!(st.image_rows, 0);
    assert_eq!(st.collection_bytes, 10 + 300);
    assert_eq!(st.temp_bytes, 20 + 40 + 5 + 5);
    assert_eq!(st.total_bytes, 10 + 20 + 5 + 300 + 40 + 5);
    assert_eq!(st.temp_expired_books, 1, "只有 t1 过期");
}

#[tokio::test]
async fn enqueue_job_is_idempotent_until_finished() {
    let p = pool().await;
    let first = enqueue_job(&p, "b1", "src", 1).await.unwrap();
    let second = enqueue_job(&p, "b1", "src", 1).await.unwrap();
    assert_eq!(first, second, "活动任务不重复创建");

    assert!(cancel_job(&p, &first).await.unwrap());
    let third = enqueue_job(&p, "b1", "src", 1).await.unwrap();
    assert_ne!(first, third, "结束后可重新排队");
}

#[tokio::test]
async fn deferred_job_leaves_the_queue_until_its_time() {
    let p = pool().await;
    let id = enqueue_job(&p, "b1", "src", 1).await.unwrap();
    assert!(next_queued_job(&p).await.unwrap().is_some(), "刚入队可执行");

    let until = now_ms() + 60_000;
    assert!(defer_job(&p, &id, until).await.unwrap());
    assert!(
        next_queued_job(&p).await.unwrap().is_none(),
        "冷却期内不参与调度"
    );

    assert!(defer_job(&p, &id, now_ms() - 1_000).await.unwrap());
    assert!(
        next_queued_job(&p).await.unwrap().is_some(),
        "冷却结束自动回到队列"
    );
}

#[tokio::test]
async fn delete_book_removes_rows_and_cancels_active_jobs() {
    let p = pool().await;
    insert_book(&p, "b1", TIER_TEMP, None, now_ms()).await;
    insert_cached(&p, "b1", 1, 123, 456).await;
    let job = enqueue_job(&p, "b1", "src", 1).await.unwrap();

    let r = delete_book(&p, "b1").await.unwrap();
    assert_eq!((r.books, r.chapters, r.contents, r.images), (1, 1, 1, 0));
    assert_eq!(r.bytes, 123 + 456);

    let status: String = sqlx::query_scalar("SELECT status FROM library_jobs WHERE id = ?1")
        .bind(&job)
        .fetch_one(&p)
        .await
        .unwrap();
    assert_eq!(status, JOB_CANCELLED);
}

#[tokio::test]
async fn metadata_patch_writes_clears_and_replaces() {
    let p = pool().await;
    let store = test_store("meta");
    insert_book(&p, "b1", TIER_COLLECTION, Some(now_ms()), now_ms()).await;

    let patch = MetadataPatch {
        language: Some("zh".into()),
        // 纯空白等于清空：管理员用它纠错
        publisher: Some("   ".into()),
        pubdate: Some("2020-01-01".into()),
        series_name: Some("银河系漫游指南".into()),
        series_index: Some(1.5),
        identifiers: Some(vec![
            ("isbn".into(), "9787532754687".into()),
            ("isbn".into(), " 9787532754687 ".into()), // 去重
            ("".into(), "x".into()),                   // 非法项跳过
        ]),
        tags: Some(vec![
            "科幻".into(),
            " 科幻 ".into(), // 去重
            "".into(),       // 跳过
            "经典".into(),
        ]),
        ..Default::default()
    };
    assert!(!patch.is_empty());
    update_metadata(&store, &p, "b1", &patch).await.unwrap();

    let b = meta::read(&store, "b1").await.unwrap().unwrap();
    assert_eq!(b.language.as_deref(), Some("zh"));
    assert_eq!(b.publisher, None, "空白文本应清空");
    assert_eq!(b.pubdate.as_deref(), Some("2020-01-01"));
    assert_eq!(b.series.as_deref(), Some("银河系漫游指南"));
    assert_eq!(b.series_index, Some(1.5));

    let extras = load_metadata_extras(&p, "b1").await.unwrap();
    assert_eq!(
        extras.identifiers,
        vec![("isbn".to_string(), "9787532754687".to_string())]
    );
    assert_eq!(extras.tags, vec!["科幻".to_string(), "经典".to_string()]);

    // 缺省字段保持不变；显式空数组表示清空
    let patch2 = MetadataPatch {
        tags: Some(vec![]),
        ..Default::default()
    };
    update_metadata(&store, &p, "b1", &patch2).await.unwrap();
    let b2 = meta::read(&store, "b1").await.unwrap().unwrap();
    assert_eq!(b2.language.as_deref(), Some("zh"), "缺省字段应保持不变");
    let extras2 = load_metadata_extras(&p, "b1").await.unwrap();
    assert!(extras2.tags.is_empty());
    assert_eq!(extras2.identifiers.len(), 1, "只清标签，不动标识");

    // 整本删除要清掉扩展表，避免孤儿行
    delete_book(&p, "b1").await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_tags")
        .fetch_one(&p)
        .await
        .unwrap();
    assert_eq!(left, 0);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_identifiers")
        .fetch_one(&p)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn adopt_metadata_fills_blanks_and_never_overwrites() {
    let p = pool().await;
    let store = test_store("adopt");
    insert_book(&p, "b1", TIER_COLLECTION, Some(now_ms()), now_ms()).await;
    // 先建骨架，让书目录成为权威。
    meta::ensure(&store, "b1", &meta::Seed::default())
        .await
        .unwrap();

    let patch = adopt_metadata(
        &store,
        "b1",
        Some("  银河系漫游指南 "),
        Some(1.0),
        &["科幻".to_string(), " 经典 ".to_string()],
    )
    .await
    .unwrap();
    assert_eq!(patch.series_name.as_deref(), Some("银河系漫游指南"));
    assert_eq!(patch.series_index, Some(1.0));
    assert_eq!(
        patch.tags,
        Some(vec!["科幻".to_string(), "经典".to_string()])
    );
    update_metadata(&store, &p, "b1", &patch).await.unwrap();

    // 第二次带不同值：已有值保持，补丁为空
    let patch2 = adopt_metadata(
        &store,
        "b1",
        Some("别的系列"),
        Some(9.0),
        &["别的标签".to_string()],
    )
    .await
    .unwrap();
    assert!(patch2.is_empty(), "已有元数据不应被书源覆盖");

    let b = meta::read(&store, "b1").await.unwrap().unwrap();
    assert_eq!(b.series.as_deref(), Some("银河系漫游指南"));
    assert_eq!(b.series_index, Some(1.0));
    let extras = load_metadata_extras(&p, "b1").await.unwrap();
    assert_eq!(extras.tags, vec!["科幻".to_string(), "经典".to_string()]);

    // 管理员清空系列后，书源可以再次补上
    update_metadata(
        &store,
        &p,
        "b1",
        &MetadataPatch {
            series_name: Some(String::new()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let patch3 = adopt_metadata(&store, "b1", Some("新系列"), None, &[])
        .await
        .unwrap();
    assert_eq!(patch3.series_name.as_deref(), Some("新系列"));
}

#[test]
fn empty_metadata_patch_is_detected() {
    assert!(MetadataPatch::default().is_empty());
    assert!(!MetadataPatch {
        tags: Some(vec![]),
        ..Default::default()
    }
    .is_empty());
}

#[tokio::test]
async fn ensure_book_source_fills_only_missing_fields() {
    let p = pool().await;
    // 旧馆藏 local_only=0：仍允许在线兜底，来源可以补齐。
    insert_book(&p, "b1", TIER_COLLECTION, Some(now_ms()), now_ms()).await;
    let source = crate::entities::BookSource {
        book_source_url: "https://src.example".into(),
        book_source_name: "示例源".into(),
        book_source_type: 2,
        ..Default::default()
    };
    ensure_book_source(&p, "b1", &source).await.unwrap();
    let b = load_book(&p, "b1").await.unwrap().unwrap();
    assert_eq!(b.origin.as_deref(), Some("https://src.example"));
    assert_eq!(b.origin_name.as_deref(), Some("示例源"));
    assert_eq!(b.book_source_type, 2);

    let other = crate::entities::BookSource {
        book_source_url: "https://other.example".into(),
        book_source_name: "另一个".into(),
        book_source_type: 1,
        ..Default::default()
    };
    ensure_book_source(&p, "b1", &other).await.unwrap();
    let b = load_book(&p, "b1").await.unwrap().unwrap();
    assert_eq!(
        b.origin.as_deref(),
        Some("https://src.example"),
        "不覆盖已有来源"
    );
    assert_eq!(b.book_source_type, 2);
}

#[tokio::test]
async fn ensure_book_source_skips_strict_local_collection() {
    let p = pool().await;
    insert_book(&p, "local", TIER_COLLECTION, Some(now_ms()), now_ms()).await;
    sqlx::query("UPDATE library_books SET local_only = 1 WHERE book_url = 'local'")
        .execute(&p)
        .await
        .unwrap();
    let source = crate::entities::BookSource {
        book_source_url: "https://src.example".into(),
        book_source_name: "示例源".into(),
        ..Default::default()
    };
    ensure_book_source(&p, "local", &source).await.unwrap();
    let b = load_book(&p, "local").await.unwrap().unwrap();
    assert!(b.origin.is_none(), "严格本地馆藏不保留来源");
    assert!(b.origin_name.is_none());
}

#[tokio::test]
async fn seed_book_meta_fills_only_blanks() {
    let p = pool().await;
    let store = test_store("seed");
    ensure_book(&p, "b-seed").await.unwrap();
    seed_book_meta(
        &store,
        &p,
        "b-seed",
        Some("  书名  "),
        Some("作者"),
        Some("简介"),
        false,
    )
    .await
    .unwrap();
    let b = meta::read(&store, "b-seed").await.unwrap().unwrap();
    assert_eq!(b.real_title(), Some("书名"));
    assert_eq!(b.author.as_deref(), Some("作者"));
    assert_eq!(b.intro.as_deref(), Some("简介"));

    // 已有值不被搜索结果覆盖；空串也不写入
    seed_book_meta(
        &store,
        &p,
        "b-seed",
        Some("别的书名"),
        Some(""),
        None,
        false,
    )
    .await
    .unwrap();
    let b = meta::read(&store, "b-seed").await.unwrap().unwrap();
    assert_eq!(b.real_title(), Some("书名"));
    assert_eq!(b.author.as_deref(), Some("作者"));
    assert_eq!(b.intro.as_deref(), Some("简介"));
}
