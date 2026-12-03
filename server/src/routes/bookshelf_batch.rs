//! 书架路由的批量归还。

use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;

use crate::auth::{AuthUser, UserDb};
use crate::error::{AppError, AppResult};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct BatchQ {
    #[serde(default)]
    book_ids: Vec<String>,
}

pub(crate) const SHELF_BATCH_MAX: usize = 500;

#[derive(Default)]
pub(crate) struct BatchItemResult {
    pub book_id: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// 逐项从书架移除：每项独立事务，失败只影响该项（不做全有或全无）。
pub(crate) async fn apply_shelf_batch(
    pool: &SqlitePool,
    book_ids: &[String],
) -> Vec<BatchItemResult> {
    let mut out = Vec::with_capacity(book_ids.len());
    for id in book_ids {
        let mut res = BatchItemResult {
            book_id: id.clone(),
            ok: false,
            error: None,
        };
        let mut tx = match pool.begin().await {
            Ok(t) => t,
            Err(e) => {
                res.error = Some(format!("打开事务失败：{e}"));
                out.push(res);
                continue;
            }
        };
        match sqlx::query("DELETE FROM bookshelf WHERE book_id = ?1")
            .bind(id)
            .execute(&mut *tx)
            .await
        {
            // 删除是幂等的：书已不在书架也视为成功（重复批量归还不会报失败）
            Ok(_) => match tx.commit().await {
                Ok(_) => res.ok = true,
                Err(e) => res.error = Some(format!("提交失败：{e}")),
            },
            Err(e) => {
                res.error = Some(format!("写入失败：{e}"));
                let _ = tx.rollback().await;
            }
        }
        out.push(res);
    }
    out
}

/// 批量归还；返回逐项成功/失败，不做全有或全无。
pub async fn batch(
    State(_s): State<AppState>,
    u: AuthUser,
    db: UserDb,
    Json(q): Json<BatchQ>,
) -> AppResult<Json<serde_json::Value>> {
    // 只读账号只能看书架：归还等批量写操作一律拒绝。
    crate::auth::ensure_shelf_writable(&u)?;
    let mut ids: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in q.book_ids {
        let id = raw.trim().to_string();
        if !id.is_empty() && seen.insert(id.clone()) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err(AppError::BadRequest("book_ids 不能为空".into()));
    }
    if ids.len() > SHELF_BATCH_MAX {
        return Err(AppError::BadRequest(format!(
            "单次最多 {SHELF_BATCH_MAX} 本，请分批调用"
        )));
    }
    let results = apply_shelf_batch(&db.0, &ids).await;
    let updated = results.iter().filter(|r| r.ok).count();
    let failed = results.len() - updated;
    Ok(Json(json!({
        "ok": true,
        "updated": updated,
        "failed": failed,
        "results": results.into_iter().map(|r| json!({
            "book_id": r.book_id,
            "ok": r.ok,
            "error": r.error,
        })).collect::<Vec<_>>(),
    })))
}
