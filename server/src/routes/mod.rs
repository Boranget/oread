pub mod book_edit;
pub mod book_edit_files;
pub mod bookmarks;
pub mod books;
pub mod bookshelf;
pub mod catalog;
pub mod comic;
pub mod content_clean;
pub mod data;
pub mod export;
pub mod health;
pub mod image;
pub mod import_epub;
pub mod import_url;
mod inflight;
pub mod kindle;
pub mod library;
pub mod opds;
pub mod replace;
pub mod sources;
pub mod stats;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::{
    routing::{get, post},
    Router,
};
use sqlx::SqlitePool;

use crate::auth;
use crate::config::Config;

/// 用户库连接池缓存（LRU）：限制同时打开的 SQLite 文件数，
/// 超出 `db_max_open_users` 时关闭最久未使用的池，避免多用户把内存摊爆。
#[derive(Default)]
pub struct UserPoolCache {
    pub entries: HashMap<i64, (SqlitePool, u64)>,
    pub tick: u64,
}

impl UserPoolCache {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Clone)]
pub struct AppState {
    pub shared: SqlitePool,
    /// 馆藏库（全局一份）：书目 / 目录 / 正文 / 采购单。
    pub library: SqlitePool,
    pub cfg: Config,
    /// 每用户独立 SQLite 连接池缓存（物理分桶 + LRU 上限）
    pub user_pools: Arc<Mutex<UserPoolCache>>,
    /// 抓取实现：生产用 ReqFetcher；路由冒烟测试可注入 fixture。
    pub fetcher: Arc<dyn crate::web_book::Fetcher>,
}

impl AppState {
    /// 馆藏目录句柄（只含路径，按需构造；克隆便宜）。
    pub fn store(&self) -> crate::library_store::Store {
        crate::library_store::Store::new(&self.cfg.data_dir)
    }
}

/// 构造进程级状态。后台任务（馆藏采购单）与 HTTP 路由必须共用同一份状态，
/// 这样用户库连接池缓存只有一份。
pub fn app_state(
    shared: SqlitePool,
    library: SqlitePool,
    cfg: Config,
    fetcher: Arc<dyn crate::web_book::Fetcher>,
) -> AppState {
    AppState {
        shared,
        library,
        cfg,
        user_pools: Arc::new(Mutex::new(UserPoolCache::default())),
        fetcher,
    }
}

pub fn build_router(shared: SqlitePool, library: SqlitePool, cfg: Config) -> Router {
    let state = app_state(shared, library, cfg, Arc::new(crate::web_book::ReqFetcher));
    build_router_with_state(state)
}

pub fn build_router_with_fetcher(
    shared: SqlitePool,
    library: SqlitePool,
    cfg: Config,
    fetcher: Arc<dyn crate::web_book::Fetcher>,
) -> Router {
    build_router_with_state(app_state(shared, library, cfg, fetcher))
}

pub fn build_router_with_state(state: AppState) -> Router {
    // 所有路由统一携带 AppState；鉴权中间件内部放行公开路径
    let app = Router::new()
        .route("/api/health", get(health::simple))
        .route("/healthz", get(health::healthz))
        .route("/api/healthz", get(health::healthz_user))
        .route("/api/auth/register", post(auth::register))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/password", post(auth::change_password))
        .route(
            "/api/admin/users",
            get(auth::admin_list_users).post(auth::admin_create_user),
        )
        .route("/api/admin/users/status", post(auth::admin_set_user_status))
        .route("/api/admin/users/role", post(auth::admin_set_user_role))
        .route(
            "/api/admin/users/shelf",
            get(auth::admin_user_shelf).post(auth::admin_assign_shelf),
        )
        .route("/api/k/metrics", get(crate::k_metrics::metrics))
        .route("/api/k/metrics/export", get(crate::k_metrics::export))
        // 页内自报视口探针：写（任意登录用户）+ 聚合（仅管理员）
        .route("/api/k/probe", get(crate::k_metrics::probe))
        .route("/api/k/probe/summary", get(crate::k_metrics::probe_summary))
        .merge(sources::routes())
        .merge(books::routes())
        .merge(export::routes())
        .merge(bookshelf::routes())
        .merge(catalog::routes())
        .merge(bookmarks::routes())
        .merge(replace::routes())
        .merge(stats::routes())
        .merge(library::routes())
        .merge(content_clean::routes())
        .merge(book_edit::routes())
        .merge(book_edit_files::routes())
        .merge(opds::routes())
        // 响应编码层只挂在 `/k`：压缩 HTML 省 Kindle 流量，同时不碰 API 热路径
        //（全局挂载会让 /healthz、搜索结果等 JSON 都多一份 gzip CPU，实测 p95 +5ms）。
        // tower-http 默认谓词跳过图片与 <32B 响应，版面/分页内容不受影响。
        .merge(kindle::routes().layer(tower_http::compression::CompressionLayer::new()))
        .merge(comic::routes())
        .merge(import_url::routes())
        .merge(import_epub::routes())
        .merge(data::routes())
        .merge(image::routes());
    app.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        auth::auth_middleware,
    ))
    // `/k` 性能埋点放在鉴权外层：登录页、4xx/5xx、空态都能记录
    .layer(axum::middleware::from_fn_with_state(
        state.clone(),
        crate::k_metrics::record,
    ))
    .with_state(state)
}
