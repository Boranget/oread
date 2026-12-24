//! 书架路由的书架条目。

use axum::{
    extract::{Query, State},
    Json,
};
use serde_json::json;

use crate::auth::{AuthUser, UserDb};
use crate::error::AppResult;
use crate::models::BookshelfItem;
use crate::state::AppState;

use super::{dedup_shelf, AddQ, BookIdQ, ShelfQ, SHELF_LIST_SQL};

pub async fn list(
    State(s): State<AppState>,
    _u: AuthUser,
    db: UserDb,
    Query(q): Query<ShelfQ>,
) -> AppResult<Json<Vec<BookshelfItem>>> {
    let book_id = q
        .book_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let mut rows = sqlx::query_as::<_, BookshelfItem>(SHELF_LIST_SQL)
        .fetch_all(&db.0)
        .await?;
    // 同一本书可能从不同书源加入（book_id 不同）：书架只保留一条。
    dedup_shelf(&mut rows);
    // 书目录里已有封面（EPUB OPF / 漫画 oread.json）时优先用本地 `oread-img://`，
    // 覆盖 `book_meta.cover_url` 里可能过期、403 或相对路径的书源原始地址。
    let store = s.store();
    for row in rows.iter_mut() {
        if let Some(local) = crate::library_store::meta::local_cover_url(&store, &row.book_id).await
        {
            row.cover = Some(local);
        }
    }
    // `book_id` 是精确查询：单本书架项直接复用同一条列表 SQL 再过滤，
    // 保持排序/进度与全量列表一致。
    if let Some(id) = book_id {
        rows.retain(|row| row.book_id == id);
    }
    Ok(Json(rows))
}

pub async fn add(
    State(_s): State<AppState>,
    u: AuthUser,
    db: UserDb,
    Json(q): Json<AddQ>,
) -> AppResult<Json<serde_json::Value>> {
    crate::auth::ensure_shelf_writable(&u)?;
    // title 在库里是 NOT NULL；调用方没传书名时用 book_id 兜底，避免 500。
    let title = q.name.as_deref().unwrap_or(q.book_id.as_str());
    sqlx::query(
        "INSERT INTO bookshelf (book_id, title, author, cover, source_id) \
         VALUES (?1,?2,?3,?4,?5) ON CONFLICT(book_id) DO NOTHING",
    )
    .bind(&q.book_id)
    .bind(title)
    .bind(&q.author)
    .bind(&q.cover)
    .bind(&q.source_id)
    .execute(&db.0)
    .await?;
    // 同步写入 book_meta，保证书架/详情展示一致
    sqlx::query(
        "INSERT INTO book_meta (book_url, name, author, cover_url) \
         VALUES (?1,?2,?3,?4) ON CONFLICT(book_url) DO UPDATE SET \
         name=COALESCE(excluded.name, book_meta.name), \
         author=COALESCE(excluded.author, book_meta.author), \
         cover_url=COALESCE(excluded.cover_url, book_meta.cover_url)",
    )
    .bind(&q.book_id)
    .bind(&q.name)
    .bind(&q.author)
    .bind(&q.cover)
    .execute(&db.0)
    .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn remove(
    State(_s): State<AppState>,
    u: AuthUser,
    db: UserDb,
    Query(q): Query<BookIdQ>,
) -> AppResult<Json<serde_json::Value>> {
    crate::auth::ensure_shelf_writable(&u)?;
    sqlx::query("DELETE FROM bookshelf WHERE book_id = ?")
        .bind(&q.book_id)
        .execute(&db.0)
        .await?;
    Ok(Json(json!({"ok": true})))
}
