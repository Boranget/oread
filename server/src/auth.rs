use axum::http::request::Parts;
use axum::{
    body::Body,
    extract::{FromRequestParts, Query, Request, State},
    http::{header, header::AUTHORIZATION, HeaderValue, StatusCode},
    middleware::Next,
    response::Response,
    Json,
};
use base64::Engine as _;
use bcrypt::{hash, verify, DEFAULT_COST};
use chrono::Utc;
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::SqlitePool;

use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// 当前登录用户（由 JWT 中间件注入到请求扩展中）
#[derive(Clone, Debug)]
pub struct AuthUser {
    pub id: i64,
    // 登录态保留用户名供审计/展示；当前路由暂未读取，但属于对外身份字段，保留。
    #[allow(dead_code)]
    pub username: String,
    pub role: String, // "admin" | "user" | "readonly"
}

/// 让 handler 能直接以 `user: AuthUser` 提取当前用户
#[axum::async_trait]
impl<S> FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
{
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<AuthUser>()
            .cloned()
            .ok_or(AppError::Unauthorized)
    }
}

/// 当前用户的独立数据库连接池（物理分桶），由鉴权中间件注入请求扩展。
/// handler 直接以 `db: UserDb` 提取即可访问该用户桶（书架/进度/缓存等）。
#[derive(Clone, Debug)]
pub struct UserDb(pub SqlitePool);

#[axum::async_trait]
impl<S> FromRequestParts<S> for UserDb
where
    S: Send + Sync,
{
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<UserDb>()
            .cloned()
            .ok_or(AppError::Unauthorized)
    }
}

/// 取得（缓存）某用户的独立连接池，并按 `db_max_open_users` 做 LRU 关闭。
/// 内存预算：每个用户池 2 连接，同时最多 N 个池；淘汰时 `pool.close()` 释放文件句柄。
pub(crate) async fn get_user_pool(state: &AppState, uid: i64) -> AppResult<SqlitePool> {
    {
        let mut cache = state.user_pools.lock().unwrap();
        cache.tick += 1;
        let tick = cache.tick;
        if let Some((pool, last)) = cache.entries.get_mut(&uid) {
            *last = tick;
            return Ok(pool.clone());
        }
    }
    let pool = db::user_pool(&state.cfg, uid).await?;
    let mut evicted: Vec<SqlitePool> = Vec::new();
    {
        let mut cache = state.user_pools.lock().unwrap();
        cache.tick += 1;
        let tick = cache.tick;
        cache.entries.insert(uid, (pool.clone(), tick));
        while cache.entries.len() > state.cfg.db_max_open_users {
            // 找最久未使用的用户（tick 最小）
            let lru = cache
                .entries
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| *k);
            match lru {
                Some(k) if k != uid => {
                    if let Some((p, _)) = cache.entries.remove(&k) {
                        evicted.push(p);
                    }
                }
                _ => break,
            }
        }
    }
    for p in evicted {
        p.close().await;
    }
    Ok(pool)
}

#[derive(Debug, Serialize, Deserialize)]
struct Claims {
    sub: i64,
    username: String,
    role: String,
    /// 令牌版本：改密/禁用时递增，使旧 JWT 立即失效（旧令牌缺省按 0 处理）
    #[serde(default)]
    ver: i64,
    exp: usize,
}

/// 账号实时状态：每个已鉴权请求都从共享库读取，禁用/改密立即生效。
struct AccountRow {
    username: String,
    role: String,
    disabled: bool,
    token_version: i64,
}

async fn lookup_account(pool: &SqlitePool, uid: i64) -> AppResult<Option<AccountRow>> {
    let row: Option<(String, String, i64, i64)> =
        sqlx::query_as("SELECT username, role, disabled, token_version FROM users WHERE id = ?")
            .bind(uid)
            .fetch_optional(pool)
            .await?;
    Ok(
        row.map(|(username, role, disabled, token_version)| AccountRow {
            username,
            role,
            disabled: disabled != 0,
            token_version,
        }),
    )
}

#[derive(Deserialize)]
pub struct RegisterReq {
    pub username: String,
    pub password: String,
}
#[derive(Deserialize)]
pub struct LoginReq {
    pub username: String,
    pub password: String,
}
#[derive(Serialize)]
pub struct TokenRes {
    pub token: String,
}

/// 认证成功后的账号快照：只含签发令牌与后续鉴权需要的字段。
#[derive(Debug, Clone)]
pub struct AuthenticatedUser {
    pub id: i64,
    pub username: String,
    pub role: String,
    pub token_version: i64,
}

/// 统一的账号口令认证用例。
///
/// 查用户、拒绝禁用账号、bcrypt 校验、记录最后登录时间都在这里完成；调用方
/// 只负责签发令牌（Web 用 7 天、/k 用 30 天）与响应格式。失败一律返回 401，
/// 不区分「用户不存在」与「口令错误」。
pub async fn authenticate(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> AppResult<AuthenticatedUser> {
    let row: Option<(i64, String, String, i64, i64)> = sqlx::query_as(
        "SELECT id, password_hash, role, disabled, token_version FROM users WHERE username = ?",
    )
    .bind(username)
    .fetch_optional(pool)
    .await?;
    let (id, pw_hash, role, disabled, token_version) = row.ok_or(AppError::Unauthorized)?;
    if disabled != 0 {
        return Err(AppError::Unauthorized);
    }
    if !verify(password, &pw_hash).map_err(AppError::Bcrypt)? {
        return Err(AppError::Unauthorized);
    }
    // 记录最后登录时间（UTC），供管理员在设置页查看；失败不影响登录本身
    let _ = sqlx::query("UPDATE users SET last_login_at = datetime('now') WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await;
    Ok(AuthenticatedUser {
        id,
        username: username.to_string(),
        role,
        token_version,
    })
}

fn create_token(id: i64, username: &str, role: &str, ver: i64, secret: &str) -> AppResult<String> {
    create_token_days(id, username, role, ver, secret, 7)
}

/// 指定有效天数的 token（Kindle /k 端用长寿命 Cookie，30 天）
pub fn create_token_days(
    id: i64,
    username: &str,
    role: &str,
    ver: i64,
    secret: &str,
    days: usize,
) -> AppResult<String> {
    let exp = Utc::now().timestamp() as usize + 60 * 60 * 24 * days;
    let claims = Claims {
        sub: id,
        username: username.to_string(),
        role: role.to_string(),
        ver,
        exp,
    };
    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .map_err(AppError::Jwt)
}

/// 从 Cookie 头里取 k_session（Kindle /k 端会话）
fn cookie_token(req: &Request) -> Option<String> {
    req.headers()
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|c| {
            c.split(';')
                .map(str::trim)
                .find_map(|kv| kv.strip_prefix("k_session="))
                .map(|s| s.to_string())
        })
}

// ---------------------------------------------------------------------------
// OPDS：HTTP Basic
// ---------------------------------------------------------------------------

/// OPDS 阅读器通常只支持 HTTP Basic。bcrypt 校验很贵，这里缓存「用户名+口令 →
/// uid/令牌版本」5 分钟；命中后仍查一次 `users`，禁用立即生效，改密会递增
/// `token_version` 从而让缓存失效。只影响 `/opds` 前缀，不扩大 Bearer 的认证面。
const BASIC_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(300);
const BASIC_CACHE_MAX: usize = 128;

struct BasicCacheEntry {
    uid: i64,
    token_version: i64,
    username: String,
    at: std::time::Instant,
}

fn basic_cache() -> &'static std::sync::Mutex<std::collections::HashMap<u64, BasicCacheEntry>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<u64, BasicCacheEntry>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn basic_key(username: &str, password: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    username.hash(&mut h);
    password.hash(&mut h);
    h.finish()
}

/// 解析 `Authorization: Basic base64(user:pass)`；缺字段或编码非法一律当作未提供。
fn basic_credentials(req: &Request) -> Option<(String, String)> {
    let raw = req.headers().get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, encoded) = raw.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Basic") {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let (username, password) = text.split_once(':')?;
    Some((username.to_string(), password.to_string()))
}

/// 校验 Basic 口令。成功返回 uid 与账号实时状态，失败返回 `None`（统一 401，
/// 不区分「用户不存在」与「口令错误」）。
async fn basic_auth_account(
    state: &AppState,
    username: &str,
    password: &str,
) -> AppResult<Option<(i64, AccountRow)>> {
    let key = basic_key(username, password);
    let cached = {
        let cache = basic_cache().lock().unwrap_or_else(|e| e.into_inner());
        cache
            .get(&key)
            .filter(|e| e.username == username && e.at.elapsed() < BASIC_CACHE_TTL)
            .map(|e| (e.uid, e.token_version))
    };
    if let Some((uid, ver)) = cached {
        if let Some(account) = lookup_account(&state.shared, uid).await? {
            if !account.disabled && account.token_version == ver && account.username == username {
                return Ok(Some((uid, account)));
            }
        }
    }

    let row: Option<(i64, String, String, i64, i64)> = sqlx::query_as(
        "SELECT id, password_hash, role, disabled, token_version FROM users WHERE username = ?",
    )
    .bind(username)
    .fetch_optional(&state.shared)
    .await?;
    let Some((id, pw_hash, role, disabled, ver)) = row else {
        return Ok(None);
    };
    if disabled != 0 || !verify(password, &pw_hash).map_err(AppError::Bcrypt)? {
        return Ok(None);
    }
    {
        let mut cache = basic_cache().lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= BASIC_CACHE_MAX {
            cache.retain(|_, e| e.at.elapsed() < BASIC_CACHE_TTL);
            if cache.len() >= BASIC_CACHE_MAX {
                cache.clear();
            }
        }
        cache.insert(
            key,
            BasicCacheEntry {
                uid: id,
                token_version: ver,
                username: username.to_string(),
                at: std::time::Instant::now(),
            },
        );
    }
    Ok(Some((
        id,
        AccountRow {
            username: username.to_string(),
            role,
            disabled: false,
            token_version: ver,
        },
    )))
}

/// 401 + `WWW-Authenticate`：没有 challenge，阅读器不会弹账号框。
fn basic_challenge() -> Response {
    let mut res = Response::new(Body::from(
        "OPDS 需要登录：请使用账号口令进行 HTTP Basic 认证\n",
    ));
    *res.status_mut() = StatusCode::UNAUTHORIZED;
    res.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static("Basic realm=\"oread OPDS\", charset=\"UTF-8\""),
    );
    res
}

/// 把已认证用户注入请求扩展，与 Bearer 分支保持同一组提取器。
async fn attach_user(
    state: &AppState,
    req: &mut Request,
    uid: i64,
    account: AccountRow,
) -> AppResult<()> {
    let pool = get_user_pool(state, uid).await?;
    req.extensions_mut().insert(UserDb(pool));
    req.extensions_mut()
        .insert(crate::library::LibraryDb(state.library.clone()));
    req.extensions_mut().insert(AuthUser {
        id: uid,
        username: account.username,
        role: account.role,
    });
    Ok(())
}

fn redirect_login() -> Response {
    let mut res = Response::new(axum::body::Body::empty());
    *res.status_mut() = StatusCode::SEE_OTHER;
    res.headers_mut().insert(
        axum::http::header::LOCATION,
        "/k/login".parse().expect("static location"),
    );
    res
}

fn verify_token(token: &str, secret: &str) -> AppResult<Claims> {
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &Validation::default(),
    )
    .map_err(AppError::Jwt)?;
    Ok(data.claims)
}

pub async fn register(
    State(state): State<AppState>,
    Json(req): Json<RegisterReq>,
) -> AppResult<Json<TokenRes>> {
    // 家庭图书馆默认不开放自助注册：账号由管理员在「管理 → 用户」创建并分配角色。
    if !state.cfg.allow_registration {
        return Err(AppError::Forbidden);
    }
    let username = req.username.trim().to_string();
    if !valid_username(&username) {
        return Err(AppError::BadRequest(
            "用户名需为 2–32 个字符且不含空白".into(),
        ));
    }
    if !valid_password(&req.password) {
        return Err(AppError::BadRequest("密码长度需在 6–128 个字符之间".into()));
    }
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = ?")
        .bind(&username)
        .fetch_one(&state.shared)
        .await?;
    if exists > 0 {
        return Err(AppError::BadRequest("username exists".into()));
    }
    let pw = hash(&req.password, DEFAULT_COST).map_err(AppError::Bcrypt)?;
    let id = sqlx::query("INSERT INTO users (username, password_hash, role) VALUES (?, ?, 'user')")
        .bind(&username)
        .bind(&pw)
        .execute(&state.shared)
        .await?
        .last_insert_rowid();
    let token = create_token(id, &username, "user", 0, &state.cfg.jwt_secret)?;
    Ok(Json(TokenRes { token }))
}

pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginReq>,
) -> AppResult<Json<TokenRes>> {
    let user = authenticate(&state.shared, &req.username, &req.password).await?;
    let token = create_token(
        user.id,
        &user.username,
        &user.role,
        user.token_version,
        &state.cfg.jwt_secret,
    )?;
    Ok(Json(TokenRes { token }))
}

/// JWT 鉴权中间件：公开路径直接放行，其余校验 Bearer 并把 AuthUser 注入扩展
pub async fn auth_middleware(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> AppResult<Response> {
    // 公开路径（健康检查 + 注册/登录）无需鉴权
    let path = req.uri().path().to_string();
    if path == "/api/health"
        || path == "/healthz"
        || path == "/api/auth/login"
        || path == "/api/auth/register"
    {
        return Ok(next.run(req).await);
    }
    // 整机数据导出：浏览器要直接把大 zip 写进下载目录，不能走 fetch+Blob
    // （几 GB 会把标签页内存打爆）。这里只认随机的短时下载 token；token 由
    // 管理员接口生成，2 小时后自动失效。
    if path == "/api/admin/data/export/download" {
        let token = req
            .uri()
            .query()
            .and_then(|q| {
                url::form_urlencoded::parse(q.as_bytes())
                    .find(|(k, _)| k == "token")
                    .map(|(_, v)| v.into_owned())
            })
            .unwrap_or_default();
        if crate::data_transfer::download_token_valid(&token) {
            return Ok(next.run(req).await);
        }
        return Err(AppError::Unauthorized);
    }
    // 外部/AI 修复令牌：不带 JWT，路由内自行校验一次性令牌（只能下载/提交/查状态，
    // 不能应用或改元数据）。不要在这里放行其它 /api 路径。
    if path.starts_with("/api/repair/agent/") {
        return Ok(next.run(req).await);
    }
    // Kindle 极简端 /k：表单登录页公开，其余用 HttpOnly Cookie 会话；
    // 校验失败不重定向 JSON 401，而是 303 回登录页（老浏览器友好）
    if path.starts_with("/k") {
        if path == "/k/login" {
            return Ok(next.run(req).await);
        }
        let claims = cookie_token(&req).and_then(|t| verify_token(&t, &state.cfg.jwt_secret).ok());
        let claims = match claims {
            Some(c) => c,
            None => return Ok(redirect_login()),
        };
        // 每次请求都查库：禁用/改密后旧 Cookie 立即失效
        let account = match lookup_account(&state.shared, claims.sub).await? {
            Some(a) if !a.disabled && a.token_version == claims.ver => a,
            _ => return Ok(redirect_login()),
        };
        let pool = get_user_pool(&state, claims.sub).await?;
        req.extensions_mut().insert(UserDb(pool));
        req.extensions_mut()
            .insert(crate::library::LibraryDb(state.library.clone()));
        req.extensions_mut().insert(AuthUser {
            id: claims.sub,
            username: account.username,
            role: account.role,
        });
        return Ok(next.run(req).await);
    }
    let bearer = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|v| v.to_string());

    // OPDS：阅读器通常只支持 HTTP Basic。只对 `/opds` 前缀接受 Basic，未带 Bearer
    // 时一律返回 401 + WWW-Authenticate，客户端才会弹出账号框。
    let is_opds = path == "/opds" || path.starts_with("/opds/");
    if is_opds && bearer.is_none() {
        if let Some((username, password)) = basic_credentials(&req) {
            if let Some((uid, account)) = basic_auth_account(&state, &username, &password).await? {
                attach_user(&state, &mut req, uid, account).await?;
                return Ok(next.run(req).await);
            }
        }
        return Ok(basic_challenge());
    }

    // Kindle /k 页内的 <img> 由浏览器直接发起，带不上 Authorization 头，只会有 k_session Cookie
    // 自报探针与书图一样由浏览器直接发起，只带 k_session Cookie，带不上 Authorization
    let cookie_fallback =
        if bearer.is_none() && (path == "/api/book/image" || path == "/api/k/probe") {
            cookie_token(&req)
        } else {
            None
        };
    let token = bearer.or(cookie_fallback).ok_or(AppError::Unauthorized)?;
    let claims = verify_token(&token, &state.cfg.jwt_secret)?;
    // 状态实时校验：账号被禁用或令牌版本已递增（改密/禁用）→ 401
    let account = match lookup_account(&state.shared, claims.sub).await? {
        Some(a) if !a.disabled && a.token_version == claims.ver => a,
        _ => return Err(AppError::Unauthorized),
    };
    let pool = get_user_pool(&state, claims.sub).await?;
    req.extensions_mut().insert(UserDb(pool));
    req.extensions_mut()
        .insert(crate::library::LibraryDb(state.library.clone()));
    req.extensions_mut().insert(AuthUser {
        id: claims.sub,
        username: account.username,
        role: account.role,
    });
    Ok(next.run(req).await)
}

pub fn ensure_admin(user: &AuthUser) -> AppResult<()> {
    if user.role != "admin" {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// 三种角色：管理员（可管理图书馆）、普通读者（可自行借阅）、只读（仅书架）。
pub fn valid_role(role: &str) -> bool {
    matches!(role, "admin" | "user" | "readonly")
}

/// 只读账号不能自行借阅或归还，书架由管理员分配。
pub fn ensure_shelf_writable(user: &AuthUser) -> AppResult<()> {
    if user.role == "readonly" {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// 角色变更保护：不能改自己；不能把最后一个启用中的管理员降级。
pub(crate) fn can_change_role(
    target_id: i64,
    current_id: i64,
    target_role: &str,
    new_role: &str,
    enabled_admins: i64,
) -> Result<(), &'static str> {
    if target_id == current_id {
        return Err("不能修改当前登录账号的角色");
    }
    if target_role == "admin" && new_role != "admin" && enabled_admins <= 1 {
        return Err("不能降级最后一个启用中的管理员");
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct ChangePasswordReq {
    pub old_password: String,
    pub new_password: String,
}

pub(crate) fn valid_password(pw: &str) -> bool {
    let n = pw.chars().count();
    (6..=128).contains(&n)
}

/// 用户名规则：trim 后 2–32 字符，且不含任何空白（含全角空格）。
pub(crate) fn valid_username(name: &str) -> bool {
    let n = name.chars().count();
    (2..=32).contains(&n) && !name.chars().any(char::is_whitespace)
}

/// 用户自助改密：校验旧密码；成功后 token_version+1，所有旧 JWT 立即失效。
pub async fn change_password(
    State(state): State<AppState>,
    user: AuthUser,
    Json(q): Json<ChangePasswordReq>,
) -> AppResult<Json<serde_json::Value>> {
    if !valid_password(&q.new_password) {
        return Err(AppError::BadRequest(
            "新密码长度需在 6–128 个字符之间".into(),
        ));
    }
    let row: Option<(String, i64)> =
        sqlx::query_as("SELECT password_hash, token_version FROM users WHERE id = ?")
            .bind(user.id)
            .fetch_optional(&state.shared)
            .await?;
    let (pw_hash, ver) = row.ok_or(AppError::Unauthorized)?;
    if !verify(&q.old_password, &pw_hash).map_err(AppError::Bcrypt)? {
        return Err(AppError::BadRequest("旧密码不正确".into()));
    }
    let new_hash = hash(&q.new_password, DEFAULT_COST).map_err(AppError::Bcrypt)?;
    sqlx::query(
        "UPDATE users SET password_hash = ?, token_version = token_version + 1, \
         password_changed_at = datetime('now') WHERE id = ?",
    )
    .bind(&new_hash)
    .bind(user.id)
    .execute(&state.shared)
    .await?;
    Ok(Json(json!({
        "ok": true,
        "relogin_required": true,
        "previous_token_version": ver,
    })))
}

#[derive(Deserialize)]
pub struct UserStatusReq {
    pub user_id: i64,
    pub disabled: bool,
}

/// 禁用保护：不能禁用自己；不能把最后一个启用中的管理员禁掉。
pub(crate) fn can_disable_user(
    target_id: i64,
    current_id: i64,
    target_role: &str,
    enabled_admins: i64,
) -> Result<(), &'static str> {
    if target_id == current_id {
        return Err("不能禁用当前登录的管理员账号");
    }
    if target_role == "admin" && enabled_admins <= 1 {
        return Err("不能禁用最后一个启用中的管理员");
    }
    Ok(())
}

pub async fn admin_list_users(
    State(state): State<AppState>,
    user: AuthUser,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&user)?;
    let rows: Vec<(i64, String, String, i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, username, role, disabled, created_at, last_login_at FROM users ORDER BY id",
    )
    .fetch_all(&state.shared)
    .await?;
    Ok(Json(json!({
        "ok": true,
        "users": rows.into_iter().map(|(id, username, role, disabled, created_at, last_login_at)| json!({
            "id": id,
            "username": username,
            "role": role,
            "disabled": disabled != 0,
            "created_at": created_at,
            "last_login_at": last_login_at,
        })).collect::<Vec<_>>(),
    })))
}

/// 管理员禁用/启用账号。禁用时同时 token_version+1，旧 JWT 永久失效。
pub async fn admin_set_user_status(
    State(state): State<AppState>,
    user: AuthUser,
    Json(q): Json<UserStatusReq>,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&user)?;
    let target: Option<(String, i64)> =
        sqlx::query_as("SELECT role, disabled FROM users WHERE id = ?")
            .bind(q.user_id)
            .fetch_optional(&state.shared)
            .await?;
    let (role, disabled) = target.ok_or_else(|| AppError::BadRequest("用户不存在".into()))?;
    if q.disabled {
        let enabled_admins: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin' AND disabled = 0")
                .fetch_one(&state.shared)
                .await?;
        if let Err(msg) = can_disable_user(q.user_id, user.id, &role, enabled_admins) {
            return Err(AppError::BadRequest(msg.into()));
        }
        if disabled == 0 {
            sqlx::query(
                "UPDATE users SET disabled = 1, token_version = token_version + 1 WHERE id = ?",
            )
            .bind(q.user_id)
            .execute(&state.shared)
            .await?;
        }
    } else {
        sqlx::query("UPDATE users SET disabled = 0 WHERE id = ?")
            .bind(q.user_id)
            .execute(&state.shared)
            .await?;
    }
    Ok(Json(json!({
        "ok": true,
        "user_id": q.user_id,
        "disabled": q.disabled,
    })))
}

#[derive(Deserialize)]
pub struct AdminCreateUserReq {
    pub username: String,
    pub password: String,
    pub role: Option<String>,
}

/// 管理员新建账号：可指定角色（admin / user / readonly），普通自助注册仍固定为 user。
pub async fn admin_create_user(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<AdminCreateUserReq>,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&user)?;
    let username = req.username.trim().to_string();
    if !valid_username(&username) {
        return Err(AppError::BadRequest(
            "用户名需为 2–32 个字符且不含空白".into(),
        ));
    }
    if !valid_password(&req.password) {
        return Err(AppError::BadRequest("密码长度需在 6–128 个字符之间".into()));
    }
    let role = req.role.unwrap_or_else(|| "user".into());
    if !valid_role(&role) {
        return Err(AppError::BadRequest(
            "角色只能是 admin / user / readonly".into(),
        ));
    }
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE username = ?")
        .bind(&username)
        .fetch_one(&state.shared)
        .await?;
    if exists > 0 {
        return Err(AppError::BadRequest("username exists".into()));
    }
    let pw = hash(&req.password, DEFAULT_COST).map_err(AppError::Bcrypt)?;
    let id = sqlx::query("INSERT INTO users (username, password_hash, role) VALUES (?, ?, ?)")
        .bind(&username)
        .bind(&pw)
        .bind(&role)
        .execute(&state.shared)
        .await?
        .last_insert_rowid();
    Ok(Json(json!({
        "ok": true,
        "user": { "id": id, "username": username, "role": role },
    })))
}

#[derive(Deserialize)]
pub struct UserRoleReq {
    pub user_id: i64,
    pub role: String,
}

/// 管理员改角色。角色变更后递增令牌版本，目标账号需要重新登录以刷新界面权限；
/// 服务端每次请求仍按数据库里的实时角色判定。
pub async fn admin_set_user_role(
    State(state): State<AppState>,
    user: AuthUser,
    Json(q): Json<UserRoleReq>,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&user)?;
    let role = q.role.trim().to_string();
    if !valid_role(&role) {
        return Err(AppError::BadRequest(
            "角色只能是 admin / user / readonly".into(),
        ));
    }
    let target: Option<(String, i64)> =
        sqlx::query_as("SELECT role, disabled FROM users WHERE id = ?")
            .bind(q.user_id)
            .fetch_optional(&state.shared)
            .await?;
    let (old_role, _disabled) = target.ok_or_else(|| AppError::BadRequest("用户不存在".into()))?;
    if old_role == role {
        return Ok(Json(
            json!({ "ok": true, "user_id": q.user_id, "role": role }),
        ));
    }
    let enabled_admins: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin' AND disabled = 0")
            .fetch_one(&state.shared)
            .await?;
    if let Err(msg) = can_change_role(q.user_id, user.id, &old_role, &role, enabled_admins) {
        return Err(AppError::BadRequest(msg.into()));
    }
    sqlx::query("UPDATE users SET role = ?, token_version = token_version + 1 WHERE id = ?")
        .bind(&role)
        .bind(q.user_id)
        .execute(&state.shared)
        .await?;
    Ok(Json(json!({
        "ok": true,
        "user_id": q.user_id,
        "role": role,
        "relogin_required": true,
    })))
}

#[derive(Deserialize)]
pub struct AdminShelfQ {
    pub user_id: i64,
}

/// 管理员查看目标用户书架里的书（用于分配弹窗回显已分配状态）。
pub async fn admin_user_shelf(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<AdminShelfQ>,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&user)?;
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE id = ?")
        .bind(q.user_id)
        .fetch_one(&state.shared)
        .await?;
    if exists == 0 {
        return Err(AppError::BadRequest("用户不存在".into()));
    }
    let pool = get_user_pool(&state, q.user_id).await?;
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT book_id FROM bookshelf ORDER BY added_at DESC")
            .fetch_all(&pool)
            .await?;
    Ok(Json(json!({
        "ok": true,
        "user_id": q.user_id,
        "book_ids": ids,
    })))
}

#[derive(Deserialize)]
pub struct AdminShelfReq {
    pub user_id: i64,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
}

/// 管理员为目标用户分配 / 收回书籍。只写目标用户的书架，不动馆藏内容。
pub async fn admin_assign_shelf(
    State(state): State<AppState>,
    user: AuthUser,
    Json(q): Json<AdminShelfReq>,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&user)?;
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE id = ?")
        .bind(q.user_id)
        .fetch_one(&state.shared)
        .await?;
    if exists == 0 {
        return Err(AppError::BadRequest("用户不存在".into()));
    }
    let pool = get_user_pool(&state, q.user_id).await?;
    let mut added = 0i64;
    let mut removed = 0i64;
    let mut failures: Vec<serde_json::Value> = Vec::new();

    let mut remove_ids: Vec<String> = q
        .remove
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    remove_ids.sort();
    remove_ids.dedup();
    for id in &remove_ids {
        let n = sqlx::query("DELETE FROM bookshelf WHERE book_id = ?")
            .bind(id)
            .execute(&pool)
            .await?
            .rows_affected();
        removed += n as i64;
    }

    let mut add_ids: Vec<String> = q
        .add
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    add_ids.sort();
    add_ids.dedup();
    for id in &add_ids {
        let Some(book) = crate::library::load_book(&state.library, id).await? else {
            failures.push(json!({ "book_id": id, "error": "馆藏里没有这本书" }));
            continue;
        };
        // 书名/作者/封面只来自书目录；目录还没有真实书名时用占位，不写 URL。
        let file = crate::library_store::meta::read(&state.store(), id).await?;
        let title = file
            .as_ref()
            .and_then(|f| f.real_title())
            .unwrap_or(crate::library_store::meta::UNTITLED);
        let author = file.as_ref().and_then(|f| f.author.clone());
        let cover = file.as_ref().and_then(|f| f.cover_url.clone());
        sqlx::query(
            "INSERT INTO bookshelf (book_id, title, author, cover, source_id) \
             VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(book_id) DO NOTHING",
        )
        .bind(id)
        .bind(title)
        .bind(author.as_deref())
        .bind(cover.as_deref())
        .bind(book.origin.as_deref())
        .execute(&pool)
        .await?;
        sqlx::query(
            "INSERT INTO book_meta (book_url, name, author, cover_url) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(book_url) DO UPDATE SET \
             name = COALESCE(excluded.name, book_meta.name), \
             author = COALESCE(excluded.author, book_meta.author), \
             cover_url = COALESCE(excluded.cover_url, book_meta.cover_url)",
        )
        .bind(id)
        .bind(Some(title))
        .bind(author.as_deref())
        .bind(cover.as_deref())
        .execute(&pool)
        .await?;
        added += 1;
    }

    Ok(Json(json!({
        "ok": true,
        "user_id": q.user_id,
        "added": added,
        "removed": removed,
        "failures": failures,
    })))
}

// 单测模块之后仍有鉴权辅助函数（历史排布）；不重排生产代码，就地放行该风格 lint。
#[allow(clippy::items_after_test_module)]
#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::response::IntoResponse;

    // 禁用保护：不能禁自己，也不能禁最后一个启用中的管理员
    #[test]
    fn admin_disable_guard() {
        assert!(can_disable_user(2, 1, "user", 5).is_ok());
        assert!(can_disable_user(1, 1, "admin", 5).is_err(), "不能禁用自己");
        assert!(
            can_disable_user(2, 1, "admin", 1).is_err(),
            "不能禁用最后一个管理员"
        );
        assert!(can_disable_user(2, 1, "admin", 2).is_ok());
    }

    // 三种角色 + 只读账号不可写书架 + 角色变更保护
    #[test]
    fn role_policy_and_change_guard() {
        assert!(valid_role("admin"));
        assert!(valid_role("user"));
        assert!(valid_role("readonly"));
        assert!(!valid_role("guest"));

        let readonly = AuthUser {
            id: 2,
            username: "r".into(),
            role: "readonly".into(),
        };
        assert!(ensure_shelf_writable(&readonly).is_err());
        let normal = AuthUser {
            id: 3,
            username: "u".into(),
            role: "user".into(),
        };
        assert!(ensure_shelf_writable(&normal).is_ok());

        assert!(can_change_role(2, 1, "user", "admin", 1).is_ok());
        assert!(
            can_change_role(1, 1, "admin", "user", 2).is_err(),
            "不能改自己的角色"
        );
        assert!(
            can_change_role(2, 1, "admin", "readonly", 1).is_err(),
            "不能降级最后一个启用中的管理员"
        );
        assert!(can_change_role(2, 1, "admin", "readonly", 2).is_ok());
    }

    // 新密码长度 6–128
    #[test]
    fn password_length_policy() {
        assert!(!valid_password("12345"));
        assert!(valid_password("123456"));
        assert!(valid_password(&"a".repeat(128)));
        assert!(!valid_password(&"a".repeat(129)));
    }

    // 用户名 trim 后 2–32 字符，且不含空白
    #[test]
    fn username_policy() {
        assert!(!valid_username(""), "空用户名应拒绝");
        assert!(!valid_username("a"), "1 个字符应拒绝");
        assert!(!valid_username(&"a".repeat(33)), "33 个字符应拒绝");
        assert!(valid_username(&"a".repeat(32)), "32 个字符应接受");
        assert!(valid_username("ab"));
        assert!(!valid_username("a b"), "中间空白应拒绝");
        assert!(!valid_username("中文 名"), "全角/半角空白应拒绝");
        // 前端传入前后空格时，register 先 trim 再校验
        assert!(valid_username("  ab  ".trim()));
    }

    #[test]
    fn basic_credentials_parses_header() {
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD.encode("alice:secret:123");
        let req = Request::builder()
            .header(AUTHORIZATION, format!("basic {encoded}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            basic_credentials(&req),
            Some(("alice".to_string(), "secret:123".to_string())),
            "口令里允许冒号，只按第一个冒号切分"
        );

        let bearer = Request::builder()
            .header(AUTHORIZATION, "Bearer token")
            .body(Body::empty())
            .unwrap();
        assert!(basic_credentials(&bearer).is_none());

        let broken = Request::builder()
            .header(AUTHORIZATION, "Basic !!!")
            .body(Body::empty())
            .unwrap();
        assert!(basic_credentials(&broken).is_none());
    }

    /// 用内存库 + 最小 users 表构造 AppState，验证 register 的实际行为。
    async fn register_state() -> AppState {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE users (id INTEGER PRIMARY KEY AUTOINCREMENT, username TEXT NOT NULL, \
             password_hash TEXT NOT NULL, role TEXT NOT NULL DEFAULT 'user', \
             disabled INTEGER NOT NULL DEFAULT 0, token_version INTEGER NOT NULL DEFAULT 0)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut cfg = crate::config::Config::from_env();
        cfg.allow_registration = true;
        AppState {
            shared: pool.clone(),
            library: pool.clone(),
            cfg,
            user_pools: Default::default(),
            fetcher: std::sync::Arc::new(crate::web_book::ReqFetcher::new()),
            images: crate::image_fetch::default_image_fetcher(),
            sources: crate::state::default_sources(&pool),
            library_repo: crate::state::default_library_repo(&pool),
        }
    }

    #[tokio::test]
    async fn register_is_forbidden_unless_explicitly_enabled() {
        let mut state = register_state().await;
        state.cfg.allow_registration = false;
        let res = register(
            State(state),
            Json(RegisterReq {
                username: "alice".into(),
                password: "123456".into(),
            }),
        )
        .await;
        match res {
            Ok(_) => panic!("关闭注册后不应成功"),
            Err(e) => assert_eq!(e.into_response().status(), 403),
        }
    }

    #[tokio::test]
    async fn register_rejects_invalid_input() {
        let state = State(register_state().await);
        for (username, password) in [
            ("", "123456"),
            ("a", "123456"),
            (&"a".repeat(33) as &str, "123456"),
            ("a b", "123456"),
            ("ok", ""),
            ("ok", "12345"),
        ] {
            let res = register(
                state.clone(),
                Json(RegisterReq {
                    username: username.to_string(),
                    password: password.to_string(),
                }),
            )
            .await;
            match res {
                Ok(_) => panic!("{username:?}/{password:?} 应被拒绝"),
                Err(e) => assert_eq!(e.into_response().status(), 400),
            }
        }
    }

    #[tokio::test]
    async fn register_trims_username() {
        let state = State(register_state().await);
        let res = register(
            state.clone(),
            Json(RegisterReq {
                username: "  alice  ".into(),
                password: "123456".into(),
            }),
        )
        .await
        .expect("合法注册应成功");
        assert!(!res.0.token.is_empty());
        let stored: String = sqlx::query_scalar("SELECT username FROM users WHERE id = 1")
            .fetch_one(&state.shared)
            .await
            .unwrap();
        assert_eq!(stored, "alice", "落库用户名必须已 trim");
    }

    // 首次启动固定创建 admin/admin，不读取环境变量，也不生成随机口令。
    #[tokio::test]
    async fn bootstrap_creates_fixed_admin_credentials() {
        let state = register_state().await;
        bootstrap_admin(&state.shared).await.unwrap();

        let (user, pw_hash, role): (String, String, String) =
            sqlx::query_as("SELECT username, password_hash, role FROM users")
                .fetch_one(&state.shared)
                .await
                .unwrap();
        assert_eq!(user, "admin");
        assert_eq!(role, "admin");
        assert!(verify("admin", &pw_hash).unwrap(), "初始口令必须是 admin");

        // 已有用户时不再改动任何账号。
        bootstrap_admin(&state.shared).await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
            .fetch_one(&state.shared)
            .await
            .unwrap();
        assert_eq!(count, 1);
    }
}

/// 首次启动引导：若 users 表为空，则创建固定管理员账号 `admin` / `admin`。
/// 不读取环境变量，也不生成随机口令；登录后应立即修改口令。
pub async fn bootstrap_admin(pool: &SqlitePool) -> AppResult<()> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await?;
    if count > 0 {
        return Ok(());
    }
    let pw = hash("admin", DEFAULT_COST).map_err(AppError::Bcrypt)?;
    sqlx::query("INSERT INTO users (username, password_hash, role) VALUES ('admin', ?, 'admin')")
        .bind(&pw)
        .execute(pool)
        .await?;
    tracing::warn!("bootstrap: created default admin (admin/admin) — please change the password");
    Ok(())
}
