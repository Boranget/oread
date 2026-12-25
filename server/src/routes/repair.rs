//! 书籍修复包 API（仅管理员）。
//!
//! 设计与落盘逻辑见 [`crate::library_store::repair`]：这里只负责上传流、
//! 参数校验、错误映射与下载响应。AI/外部工具始终只能提交暂存包，
//! 应用和回滚都必须由管理员在同一会话里显式确认。

use std::path::Path;
use std::time::UNIX_EPOCH;

use axum::{
    extract::{DefaultBodyLimit, Multipart, Query, State},
    http::{header::AUTHORIZATION, HeaderMap},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;

use crate::auth::{ensure_admin, AuthUser};
use crate::error::{AppError, AppResult};
use crate::library_store::repair::{self, RepairError};
use crate::state::AppState;

const MAX_UPLOAD_BYTES: u64 = repair::MAX_PACKAGE_BYTES;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/library/book/repair/export", get(export_package))
        .route("/api/library/book/repair/import", post(import_package))
        .route("/api/library/book/repair/report", get(report))
        .route("/api/library/book/repair/pending", get(pending))
        .route("/api/library/book/repair/apply", post(apply))
        .route("/api/library/book/repair/discard", post(discard))
        .route("/api/library/book/repair/history", get(history))
        .route("/api/library/book/repair/rollback", post(rollback))
        .route("/api/library/book/repair/agent", post(create_agent_session))
        .route(
            "/api/library/book/repair/agent/revoke",
            post(revoke_agent_session),
        )
        // 令牌端点：不带 JWT，由 auth 中间件放行后在 handler 内校验一次性令牌。
        .route("/api/repair/agent/package", get(agent_package))
        .route("/api/repair/agent/submit", post(agent_submit))
        .route("/api/repair/agent/status", get(agent_status))
        .route("/api/repair/agent/abandon", post(agent_abandon))
        .layer(DefaultBodyLimit::max(
            MAX_UPLOAD_BYTES.min(usize::MAX as u64) as usize,
        ))
}

fn repair_error(e: RepairError) -> AppError {
    match e {
        RepairError::BadRequest(m) => AppError::BadRequest(m),
        RepairError::NotFound(m) => AppError::NotFound(m),
        RepairError::Conflict(m) => AppError::Conflict(m),
        RepairError::Io(e) => AppError::Io(e),
        RepairError::Internal(m) => AppError::Internal(m),
    }
}

fn sanitize_filename(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            out.push('_');
        } else {
            out.push(ch);
        }
        if out.chars().count() >= 60 {
            break;
        }
    }
    let trimmed = out.trim().trim_matches('.').to_string();
    if trimmed.is_empty() {
        "book".into()
    } else {
        trimmed
    }
}

#[derive(Deserialize)]
struct BookQ {
    book_url: String,
}

async fn export_package(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<BookQ>,
) -> AppResult<axum::response::Response> {
    ensure_admin(&u)?;
    let store = s.store();
    let book_url = q.book_url.trim();
    if book_url.is_empty() {
        return Err(AppError::BadRequest("book_url 不能为空".into()));
    }
    let title = store
        .open_book(book_url)
        .await?
        .map(|b| b.meta.title)
        .unwrap_or_else(|| "book".into());
    let dir = Path::new(&s.cfg.data_dir)
        .join("exports")
        .join(u.id.to_string());
    tokio::fs::create_dir_all(&dir).await?;
    cleanup_stale(&dir).await;
    let stamp = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = dir.join(format!(
        "repair-{}-{stamp}.zip",
        crate::library_store::Store::book_id(book_url)
    ));
    let report = match repair::export_package(&store, book_url, &path).await {
        Ok(v) => v,
        Err(e) => {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(repair_error(e));
        }
    };
    let filename = format!("{}-修复包.zip", sanitize_filename(&title));
    let mut res = super::export::temp_file_response(path, &filename, "application/zip").await?;
    res.headers_mut().insert(
        "x-package-entries",
        axum::http::HeaderValue::from_str(&report.entries.to_string()).expect("数字 header"),
    );
    res.headers_mut().insert(
        "x-file-bytes",
        axum::http::HeaderValue::from_str(&report.bytes.to_string()).expect("数字 header"),
    );
    Ok(res)
}

async fn import_package(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<BookQ>,
    multipart: Multipart,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let expected = q.book_url.trim().to_string();
    if expected.is_empty() {
        return Err(AppError::BadRequest("book_url 不能为空".into()));
    }
    let store = s.store();
    repair::prune_jobs(&store).await;

    let job_id = repair::new_job_id().map_err(repair_error)?;
    let dir = repair::job_dir(&store, &job_id);
    tokio::fs::create_dir_all(&dir).await?;
    if let Err(e) = receive_package(multipart, &dir).await {
        cleanup(&dir).await;
        return Err(e);
    }

    let report = match repair::inspect_job(&store, &job_id).await {
        Ok(v) => v,
        Err(e) => {
            cleanup(&dir).await;
            return Err(repair_error(e));
        }
    };
    if report.book_url != expected {
        cleanup(&dir).await;
        return Err(AppError::BadRequest(format!(
            "这个修复包属于《{}》，不是当前这本书",
            report.title
        )));
    }
    Ok(Json(json!({
        "ok": true,
        "job_id": job_id,
        "report": report,
    })))
}

async fn report(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<JobQ>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let store = s.store();
    let mut report = repair::read_report(&store, q.job_id.trim())
        .await
        .map_err(repair_error)?;
    if let Some(book) = store.open_book(&report.book_url).await? {
        report.current_revision = book.meta.revision;
    }
    Ok(Json(json!({ "ok": true, "report": report })))
}

/// 待审核列表：管理员直接上传与 AI 令牌提交的暂存包汇总，应用/放弃后自动消失。
async fn pending(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<BookQ>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let store = s.store();
    let mut reports = repair::list_pending_jobs(&store, q.book_url.trim())
        .await
        .map_err(repair_error)?;
    let current_revision = store
        .open_book(q.book_url.trim())
        .await?
        .map(|b| b.meta.revision);
    if let Some(rev) = current_revision {
        for report in &mut reports {
            report.current_revision = rev;
        }
    }
    Ok(Json(json!({
        "ok": true,
        "current_revision": current_revision,
        "reports": reports,
    })))
}

#[derive(Deserialize)]
struct JobQ {
    job_id: String,
}

#[derive(Deserialize)]
struct ApplyReq {
    job_id: String,
    revision: u64,
}

async fn apply(
    State(s): State<AppState>,
    u: AuthUser,
    Json(req): Json<ApplyReq>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let outcome = repair::apply_job(&s.store(), &s.library, req.job_id.trim(), req.revision)
        .await
        .map_err(repair_error)?;
    Ok(Json(json!({
        "ok": true,
        "revision": outcome.revision,
        "changed_files": outcome.changed_files,
    })))
}

#[derive(Deserialize)]
struct JobReq {
    job_id: String,
}

async fn discard(
    State(s): State<AppState>,
    u: AuthUser,
    Json(req): Json<JobReq>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    repair::discard_job(&s.store(), req.job_id.trim())
        .await
        .map_err(repair_error)?;
    Ok(Json(json!({ "ok": true })))
}

async fn history(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<BookQ>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let (current_revision, entries) = repair::list_history(&s.store(), q.book_url.trim())
        .await
        .map_err(repair_error)?;
    Ok(Json(json!({
        "ok": true,
        "current_revision": current_revision,
        "entries": entries,
    })))
}

#[derive(Deserialize)]
struct RollbackReq {
    book_url: String,
    history_id: String,
    revision: u64,
}

async fn rollback(
    State(s): State<AppState>,
    u: AuthUser,
    Json(req): Json<RollbackReq>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let outcome = repair::rollback(
        &s.store(),
        &s.library,
        req.book_url.trim(),
        req.history_id.trim(),
        req.revision,
    )
    .await
    .map_err(repair_error)?;
    Ok(Json(json!({
        "ok": true,
        "revision": outcome.revision,
    })))
}

#[derive(Deserialize)]
struct TokenQ {
    #[serde(default)]
    token: Option<String>,
}

fn request_token(headers: &HeaderMap, q: &TokenQ) -> AppResult<String> {
    if let Some(value) = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|v| v.starts_with("rp_"))
    {
        return Ok(value.to_string());
    }
    q.token
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .ok_or(AppError::Unauthorized)
}

fn agent_json(session: &repair::AgentSession) -> Value {
    let expires_at = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(
        session.expires_at_ms.min(i64::MAX as u64) as i64,
    )
    .map(|d| d.to_rfc3339())
    .unwrap_or_default();
    json!({
        "session_id": session.session_id,
        "book_url": session.book_url,
        "book_id": session.book_id,
        "title": session.title,
        "base_revision": session.base_revision,
        "created_at": session.created_at,
        "expires_at": expires_at,
        "status": session.status,
        "job_id": session.job_id,
        "last_download_at": session.last_download_at,
        "last_submit_at": session.last_submit_at,
    })
}

async fn create_agent_session(
    State(s): State<AppState>,
    u: AuthUser,
    Json(req): Json<BookReq>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let grant = repair::create_agent_session(&s.store(), req.book_url.trim())
        .await
        .map_err(repair_error)?;
    let token = grant.token;
    Ok(Json(json!({
        "ok": true,
        "token": token,
        "session": agent_json(&grant.session),
        "package_url": format!("/api/repair/agent/package?token={token}"),
        "submit_url": format!("/api/repair/agent/submit?token={token}"),
        "status_url": format!("/api/repair/agent/status?token={token}"),
        "abandon_url": format!("/api/repair/agent/abandon?token={token}"),
    })))
}

#[derive(Deserialize)]
struct BookReq {
    book_url: String,
}

#[derive(Deserialize)]
struct SessionReq {
    session_id: String,
}

async fn revoke_agent_session(
    State(s): State<AppState>,
    u: AuthUser,
    Json(req): Json<SessionReq>,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    repair::revoke_agent_session(&s.store(), req.session_id.trim())
        .await
        .map_err(repair_error)?;
    Ok(Json(json!({ "ok": true })))
}

async fn agent_package(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TokenQ>,
) -> AppResult<axum::response::Response> {
    let token = request_token(&headers, &q)?;
    let store = s.store();
    let (mut session, _dir) = repair::resolve_agent(&store, &token)
        .await
        .map_err(repair_error)?;
    let dir = Path::new(&s.cfg.data_dir)
        .join("exports")
        .join("repair-agent");
    tokio::fs::create_dir_all(&dir).await?;
    cleanup_stale(&dir).await;
    let stamp = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = dir.join(format!("{}-{stamp}.zip", session.session_id));
    let report = match repair::agent_export_package(&store, &session, &path).await {
        Ok(v) => v,
        Err(e) => {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(repair_error(e));
        }
    };
    repair::mark_agent_download(&store, &mut session).await;
    let filename = format!("{}-修复包.zip", sanitize_filename(&session.title));
    let mut res = super::export::temp_file_response(path, &filename, "application/zip").await?;
    res.headers_mut().insert(
        "x-package-entries",
        axum::http::HeaderValue::from_str(&report.entries.to_string()).expect("数字 header"),
    );
    res.headers_mut().insert(
        "x-file-bytes",
        axum::http::HeaderValue::from_str(&report.bytes.to_string()).expect("数字 header"),
    );
    Ok(res)
}

async fn agent_submit(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TokenQ>,
    multipart: Multipart,
) -> AppResult<Json<Value>> {
    let token = request_token(&headers, &q)?;
    let store = s.store();
    let (mut session, _dir) = repair::resolve_agent(&store, &token)
        .await
        .map_err(repair_error)?;
    repair::prune_jobs(&store).await;

    let job_id = repair::new_job_id().map_err(repair_error)?;
    let dir = repair::job_dir(&store, &job_id);
    tokio::fs::create_dir_all(&dir).await?;
    if let Err(e) = receive_package(multipart, &dir).await {
        cleanup(&dir).await;
        return Err(e);
    }
    let mut report = match repair::inspect_job(&store, &job_id).await {
        Ok(v) => v,
        Err(e) => {
            cleanup(&dir).await;
            return Err(repair_error(e));
        }
    };
    if report.book_url != session.book_url {
        cleanup(&dir).await;
        return Err(AppError::BadRequest(
            "修复包的书籍与令牌绑定的书不一致".into(),
        ));
    }
    if let Err(e) = repair::block_agent_metadata_changes(&store, &mut report).await {
        cleanup(&dir).await;
        return Err(repair_error(e));
    }
    if let Err(e) = repair::attach_agent_job(&store, &mut session, &job_id).await {
        cleanup(&dir).await;
        return Err(repair_error(e));
    }
    Ok(Json(json!({
        "ok": true,
        "job_id": job_id,
        "session": agent_json(&session),
        "report": report,
    })))
}

async fn agent_status(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TokenQ>,
) -> AppResult<Json<Value>> {
    let token = request_token(&headers, &q)?;
    let store = s.store();
    let (session, _dir) = repair::resolve_agent(&store, &token)
        .await
        .map_err(repair_error)?;
    let report = match session.job_id.as_deref() {
        Some(job_id) => repair::read_report(&store, job_id).await.ok(),
        None => None,
    };
    Ok(Json(json!({
        "ok": true,
        "session": agent_json(&session),
        "report": report,
    })))
}

async fn agent_abandon(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TokenQ>,
) -> AppResult<Json<Value>> {
    let token = request_token(&headers, &q)?;
    let store = s.store();
    let (mut session, _dir) = repair::resolve_agent(&store, &token)
        .await
        .map_err(repair_error)?;
    repair::abandon_agent(&store, &mut session)
        .await
        .map_err(repair_error)?;
    Ok(Json(json!({ "ok": true, "session": agent_json(&session) })))
}

async fn cleanup(dir: &Path) {
    let _ = tokio::fs::remove_dir_all(dir).await;
}

/// 流式接收 multipart 里的 `file` 字段到 `<job>/package.zip`。
/// 只做入口检查（大小、ZIP magic）；内容安全由 `repair::inspect_job` 负责。
async fn receive_package(mut multipart: Multipart, dir: &Path) -> AppResult<()> {
    let package = dir.join("package.zip");
    let mut field = loop {
        let item = multipart
            .next_field()
            .await
            .map_err(|e| AppError::BadRequest(format!("读取上传数据失败：{e}")))?;
        let Some(field) = item else {
            return Err(AppError::BadRequest("没有收到修复包文件".into()));
        };
        if field.name() == Some("file") {
            break field;
        }
    };

    let mut out = tokio::fs::File::create(&package).await?;
    let mut written = 0u64;
    let mut head = Vec::with_capacity(4);
    loop {
        let chunk = match field.chunk().await {
            Ok(v) => v,
            Err(e) => return Err(AppError::BadRequest(format!("上传中断：{e}"))),
        };
        let Some(chunk) = chunk else {
            break;
        };
        written = written.saturating_add(chunk.len() as u64);
        if written > MAX_UPLOAD_BYTES {
            return Err(AppError::BadRequest(format!(
                "修复包超过 {} MiB 上限",
                MAX_UPLOAD_BYTES / 1024 / 1024
            )));
        }
        if head.len() < 4 {
            let take = (4 - head.len()).min(chunk.len());
            head.extend_from_slice(&chunk[..take]);
        }
        out.write_all(&chunk).await?;
    }
    out.flush().await?;
    drop(out);
    if written == 0 {
        return Err(AppError::BadRequest("上传的修复包是空文件".into()));
    }
    if head != b"PK\x03\x04" && head != b"PK\x05\x06" {
        return Err(AppError::BadRequest("修复包不是有效的 ZIP 文件".into()));
    }
    Ok(())
}

/// 客户端中断时 `temp_file_response` 的流式删除不会执行；清理一小时前的残留。
async fn cleanup_stale(dir: &Path) {
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else {
        return;
    };
    while let Ok(Some(entry)) = rd.next_entry().await {
        let stale = entry
            .metadata()
            .await
            .and_then(|m| m.modified())
            .map(|t| t.elapsed().map(|d| d.as_secs() > 3600).unwrap_or(false))
            .unwrap_or(false);
        if stale {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}
