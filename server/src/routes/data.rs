//! 管理员整机数据导出 / 导入。
//!
//! - `POST /api/admin/data/export`：生成完整 zip，返回一次性下载 token。
//! - `GET  /api/admin/data/export/download?token=…`：用 token 下载（鉴权中间件白名单）。
//! - `POST /api/admin/data/import`：流式接收 zip，校验后暂存，返回待重启摘要。
//! - `GET  /api/admin/data/import`：查看当前暂存的导入包。
//! - `DELETE /api/admin/data/import`：取消暂存。
//!
//! 导入不会在运行中替换数据库；真正替换在下次启动、打开连接池之前完成。

use axum::{
    extract::{DefaultBodyLimit, Multipart, Query, State},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

use crate::auth::{ensure_admin, AuthUser};
use crate::data_transfer::{self, TransferError};
use crate::error::{AppError, AppResult};
use crate::routes::AppState;

fn transfer_error(e: TransferError) -> AppError {
    match e {
        TransferError::BadRequest(m) => AppError::BadRequest(m),
        TransferError::Internal(m) => AppError::Internal(m),
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/data/export", post(create_export))
        .route("/api/admin/data/export/download", get(download))
        .route(
            "/api/admin/data/import",
            get(import_status).post(stage_import).delete(cancel_import),
        )
        .layer(DefaultBodyLimit::max(
            data_transfer::MAX_UPLOAD_BYTES.min(usize::MAX as u64) as usize,
        ))
}

async fn create_export(
    State(s): State<AppState>,
    u: AuthUser,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&u)?;
    let out = data_transfer::create_export(&s.cfg)
        .await
        .map_err(transfer_error)?;
    Ok(Json(json!({
        "ok": true,
        "token": out.token,
        "file_name": out.file_name,
        "bytes": out.bytes,
        "entries": out.entries,
        "download_url": out.download_url,
    })))
}

#[derive(Deserialize)]
struct DownloadQ {
    token: String,
}

async fn download(Query(q): Query<DownloadQ>) -> AppResult<Response> {
    let Some((path, file_name)) = data_transfer::download_target(&q.token) else {
        return Err(AppError::BadRequest(
            "下载链接已失效，请重新生成导出包".into(),
        ));
    };
    let res =
        crate::routes::export::temp_file_response(path, &file_name, "application/zip").await?;
    Ok(res)
}

async fn import_status(
    State(s): State<AppState>,
    u: AuthUser,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&u)?;
    Ok(Json(match data_transfer::pending_import(&s.cfg).await {
        Some(p) => json!({ "pending": true, "import": p }),
        None => json!({ "pending": false }),
    }))
}

async fn cancel_import(
    State(s): State<AppState>,
    u: AuthUser,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&u)?;
    let removed = data_transfer::cancel_import(&s.cfg)
        .await
        .map_err(transfer_error)?;
    Ok(Json(json!({ "ok": true, "removed": removed })))
}

async fn stage_import(
    State(s): State<AppState>,
    u: AuthUser,
    mut multipart: Multipart,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&u)?;
    let token = data_transfer::new_token().map_err(transfer_error)?;
    let root = data_transfer::data_dir(&s.cfg).join(data_transfer::RESTORE_DIR);
    tokio::fs::create_dir_all(&root).await?;
    let zip_path = root.join(format!("{token}.upload.zip"));

    let mut field = loop {
        let item = multipart
            .next_field()
            .await
            .map_err(|e| AppError::BadRequest(format!("读取上传数据失败：{e}")))?;
        let Some(field) = item else {
            let _ = tokio::fs::remove_file(&zip_path).await;
            return Err(AppError::BadRequest("没有收到导入文件".into()));
        };
        if field.name() == Some("file") {
            break field;
        }
    };
    let original_name = field.file_name().unwrap_or("oread-data.zip").to_string();
    let mut out = tokio::fs::File::create(&zip_path).await?;
    let mut written = 0u64;
    let mut head = Vec::with_capacity(4);
    loop {
        let chunk = match field.chunk().await {
            Ok(v) => v,
            Err(e) => {
                let _ = tokio::fs::remove_file(&zip_path).await;
                return Err(AppError::BadRequest(format!("上传中断：{e}")));
            }
        };
        let Some(chunk) = chunk else { break };
        written = written.saturating_add(chunk.len() as u64);
        if written > data_transfer::MAX_UPLOAD_BYTES {
            let _ = tokio::fs::remove_file(&zip_path).await;
            return Err(AppError::BadRequest(format!(
                "导入包超过 {} GiB 上限",
                data_transfer::MAX_UPLOAD_BYTES / 1024 / 1024 / 1024
            )));
        }
        if head.len() < 4 {
            let take = (4 - head.len()).min(chunk.len());
            head.extend_from_slice(&chunk[..take]);
        }
        tokio::io::AsyncWriteExt::write_all(&mut out, &chunk).await?;
    }
    tokio::io::AsyncWriteExt::flush(&mut out).await?;
    drop(out);

    if written == 0 {
        let _ = tokio::fs::remove_file(&zip_path).await;
        return Err(AppError::BadRequest("上传的导入包是空文件".into()));
    }
    if head != b"PK\x03\x04" && head != b"PK\x05\x06" {
        let _ = tokio::fs::remove_file(&zip_path).await;
        return Err(AppError::BadRequest("不是有效的 ZIP 文件".into()));
    }

    let info =
        match data_transfer::stage_import(&s.cfg, &token, zip_path.clone(), &original_name).await {
            Ok(v) => v,
            Err(e) => {
                let _ = tokio::fs::remove_file(&zip_path).await;
                return Err(transfer_error(e));
            }
        };
    Ok(Json(json!({
        "ok": true,
        "restart_required": true,
        "import": info,
    })))
}
