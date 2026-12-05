//! 进程级共享状态。
//!
//! `AppState` 是所有 HTTP handler 与后台 worker 共用的依赖集合。它不属于
//! `routes`：鉴权、指标、采购单 worker 都会用到它，放在这里可以避免
//! `auth ⇄ routes`、`k_metrics → routes` 这类反向依赖。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use sqlx::SqlitePool;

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
    /// 图片回源实现：生产用 `ReqImageFetcher`；测试可注入 mock。
    pub images: Arc<dyn crate::image_fetch::ImageFetcher>,
    /// 书源读取端口：生产用 `DbSourceRegistry`；测试可注入 mock。
    pub sources: Arc<dyn crate::source_store::SourceRegistry>,
    /// 批量馆藏查询端口：生产用 `DbLibraryRepo`；测试可注入 mock。
    pub library_repo: Arc<dyn crate::library_query::LibraryRepo>,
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
    let sources = Arc::new(crate::source_store::DbSourceRegistry::new(shared.clone()));
    let library_repo = Arc::new(crate::library_query::DbLibraryRepo::new(library.clone()));
    AppState {
        shared,
        library,
        cfg,
        user_pools: Arc::new(Mutex::new(UserPoolCache::default())),
        fetcher,
        images: crate::image_fetch::default_image_fetcher(),
        sources,
        library_repo,
    }
}

/// 默认书源端口（按连接池直接查库），供构造 `AppState` 的调用点复用。
pub fn default_sources(shared: &SqlitePool) -> Arc<dyn crate::source_store::SourceRegistry> {
    Arc::new(crate::source_store::DbSourceRegistry::new(shared.clone()))
}

/// 默认批量查询端口（按馆藏库连接池直接查），供构造 `AppState` 的调用点复用。
pub fn default_library_repo(library: &SqlitePool) -> Arc<dyn crate::library_query::LibraryRepo> {
    Arc::new(crate::library_query::DbLibraryRepo::new(library.clone()))
}
