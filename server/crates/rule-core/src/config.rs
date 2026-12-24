use std::env;

/// 环境变量前缀：新品牌优先，旧前缀仅作兼容（两者都缺才用默认值）。
const ENV_PREFIXES: [&str; 2] = ["BORANLIB_", "LEGADO_"];

/// 缺省 JWT secret：只允许开发环境使用。
pub const DEFAULT_JWT_SECRET: &str = "change-me-in-prod";
/// 生产环境 JWT secret 最小长度（字节）。
pub const MIN_JWT_SECRET_LEN: usize = 32;

/// 逗号分隔的来源列表：去空白、去尾部 `/`、去重；空串忽略。
fn parse_origin_list(raw: Option<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.unwrap_or_default().split(',') {
        let origin = part.trim().trim_end_matches('/');
        if origin.is_empty() || out.iter().any(|v| v == origin) {
            continue;
        }
        out.push(origin.to_string());
    }
    out
}

/// 只接受精确的 `scheme://host[:port]`；拒绝通配符、路径、查询串和片段。
fn validate_cors_origins(origins: &[String]) -> Result<(), String> {
    for origin in origins {
        if origin == "*" {
            return Err("CORS_ORIGINS 不允许 `*`；请列出精确来源".into());
        }
        let parsed = url::Url::parse(origin)
            .map_err(|e| format!("CORS_ORIGINS 中的来源不合法 `{origin}`: {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(format!("CORS_ORIGINS 只支持 http/https: {origin}"));
        }
        if parsed.path() != "/" || parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(format!(
                "CORS_ORIGINS 只接受 origin，不能带路径/查询/片段: {origin}"
            ));
        }
    }
    Ok(())
}

/// 生产环境：拒绝默认 secret 和过短 secret；开发环境只告警。
fn validate_production_secret(production: bool, secret: &str) -> Result<(), String> {
    if !production {
        return Ok(());
    }
    if secret == DEFAULT_JWT_SECRET {
        return Err("生产环境必须设置 BORANLIB_JWT_SECRET（当前仍是 change-me-in-prod）".into());
    }
    if secret.len() < MIN_JWT_SECRET_LEN {
        return Err(format!(
            "生产环境 BORANLIB_JWT_SECRET 至少 {MIN_JWT_SECRET_LEN} 字节（当前 {} 字节）",
            secret.len()
        ));
    }
    Ok(())
}

/// 显式 `BORANLIB_ENV`：dev/development/test 视为开发，prod/production/release 视为生产；
/// 未设置或无法识别时跟随构建档位（debug=开发，release=生产），避免拼错值意外放宽生产校验。
fn resolve_production(raw: Option<String>) -> bool {
    match raw.map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if matches!(v.as_str(), "dev" | "development" | "test") => false,
        Some(v) if matches!(v.as_str(), "prod" | "production" | "release") => true,
        _ => !cfg!(debug_assertions),
    }
}

/// 按前缀顺序查找；空串/纯空白视为未设置，继续找下一个前缀。
fn lookup_prefixed(key: &str, get: impl Fn(&str) -> Option<String>) -> Option<String> {
    ENV_PREFIXES
        .iter()
        .filter_map(|p| get(&format!("{p}{key}")))
        .find(|v| !v.trim().is_empty())
}

/// 读 `BORANLIB_<key>`，缺省时读 `LEGADO_<key>`，都没有返回 None。
pub fn env_prefixed(key: &str) -> Option<String> {
    lookup_prefixed(key, |k| env::var(k).ok())
}

fn env_u64(key: &str, default: u64) -> u64 {
    env_prefixed(key)
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(default)
}

/// 搜索并发上限：设备实测 16 槽不构成资源瓶颈（VmHWM 46–71 MB）。
/// 家庭部署固定使用该值，不再提供环境变量覆盖。
const MAX_SEARCH_CONCURRENCY: u64 = 16;

/// 每源在飞请求上限：书源未声明 `concurrentRate` 时的默认值。
/// 默认 8 与旧行为等价（全局槽 16，单源最多占一半），避免改变既有首屏与开书耗时；
/// 实测把默认压到 2/4 只在同源图片突发时增加排队，RSS 无显著收益。
pub const SOURCE_CONCURRENCY_DEFAULT: usize = 8;
pub const SOURCE_CONCURRENCY_MIN: usize = 1;
pub const SOURCE_CONCURRENCY_MAX: usize = 8;

/// 单段 JS 规则的时间预算（毫秒）。固定 3s：覆盖实测最慢的漫画图片规则（约 1.4s）
/// 并留约 2× 余量；常见规则仍是毫秒级，不会因此变慢。
pub const DEFAULT_JS_TIMEOUT_MS: u64 = 3000;

fn env_bool(key: &str, default: bool) -> bool {
    match env_prefixed(key).map(|v| v.to_ascii_lowercase()) {
        Some(v) => matches!(v.as_str(), "1" | "true" | "yes" | "on"),
        None => default,
    }
}

/// 服务配置：监听、路径、密钥等启动参数来自环境变量；搜索、并发、书源评分等
/// 运行参数固定为产品按家庭部署调好的默认值，不再开放环境变量覆盖。
#[derive(Clone, Debug)]
pub struct Config {
    pub host: String,
    pub port: u16,
    /// 数据根目录，下面会生成 shared.db 与 users/{uid}.db
    pub data_dir: String,
    pub jwt_secret: String,
    /// 是否生产环境：显式 `BORANLIB_ENV=production`，未设置时 release 视为生产、debug 视为开发。
    pub production: bool,
    /// 是否允许公开自助注册（默认关闭）。家庭图书馆的账号由管理员在后台创建；
    /// 仅开发/测试需要时用 `BORANLIB_ALLOW_REGISTRATION=1` 临时打开。
    pub allow_registration: bool,
    /// CORS 白名单（精确 origin）；为空表示不添加 CORS 层（同源部署）。
    pub cors_origins: Vec<String>,

    // ---- 低资源预算（474 MiB 可用内存的 OpenStick）----
    /// 全局 HTTP 抓取并发上限（信号量，固定 16）
    pub http_concurrency: usize,
    /// 单次抓取超时（秒）
    pub http_timeout_secs: u64,
    /// 单源搜索预算（秒）：聚合搜索按“每个书源”独立计时，超时只丢该源、不影响整体。
    /// 与整批总预算解耦（见 `search_curated_budget_secs` / `search_all_budget_secs`）。
    /// `scope=curated` 用它；`scope=all` 用 `search_all_timeout_secs`。
    pub search_timeout_secs: u64,
    /// `scope=all` 的单源预算（秒，默认 8，与 curated 相同）。
    ///
    /// 实测（149 源、16 槽、设备 4 核）：5s 会把「慢但能用」的源全部截断，
    /// 承载结果的源经常拿不到命中；8s 才能让它们跑完（8s/40s 连续 4 次均命中，
    /// 5s/25s 只有 1/4）。覆盖不足由整批预算解决，不要靠压单源预算换覆盖。
    /// 超时只记 partial，不会被打成站点故障。
    pub search_all_timeout_secs: u64,
    /// `scope=curated` 的整批搜索总预算（秒，默认 6）。
    pub search_curated_budget_secs: u64,
    /// `scope=all` 的整批搜索总预算（秒，默认 40）。
    ///
    /// 只用于**同步聚合入口**（`/api/search`、`/api/search/aggregate`）：
    /// 一个 HTTP 请求必须在可预期时间内返回，那里保留整批超时是对的。
    /// 后台搜索任务不看它——任务按结果体积收尾，见 `search_result_max_bytes`。
    pub search_all_budget_secs: u64,
    /// 单个搜索任务的结果上限（字节，默认 4 MiB）。
    ///
    /// 后台任务不再有「整批时间预算」：跑多少个源、返回多少条都不设上限，
    /// 唯一约束是落库结果的体积。超过即停止取新源，已发出的请求照常收尾。
    /// 字节数按 `search_job_books.book_json` 的实际长度累计。
    pub search_result_max_bytes: usize,
    /// `scope=all`（加强搜索）的源级并发槽，固定 16（设备实测值）。
    pub search_all_slots: usize,
    /// 每源在飞请求上限的默认值（书源未声明 `concurrentRate` 时使用），固定 8。
    pub source_concurrency_default: usize,
    /// 单响应体大小上限（字节）
    pub http_max_body_bytes: usize,
    /// 图片代理进程内 LRU 缓存上限（MiB）
    pub image_cache_mb: u64,
    /// 单张图片大小上限（字节，超限返回 413 或流式截断）
    pub image_max_body_bytes: usize,
    /// 长条漫画页服务端切片总开关（默认关）。关闭时 `/k` 与 `/api/book/image?slice=1`
    /// 都退回整图一页；开启后只对显示高度超过 1.3 屏的图切片。
    pub comic_slice: bool,
    /// 切片版心宽（CSS px，默认 928）
    pub comic_slice_dw: u32,
    /// 切片可用高（CSS px，默认 1196 = 1268 舞台 − 72 底栏留白）
    pub comic_slice_vh: u32,
    /// 片间 overlap（CSS px，默认 64，上限为可用高的 1/4）
    pub comic_slice_ov: u32,
    /// 近白行亮度均值下限（默认 200）
    pub comic_slice_mu: u8,
    /// 近白行带内标准差上限（默认 30）
    pub comic_slice_sd: u8,
    /// 切点搜索半径（CSS px，默认 96）
    pub comic_slice_r: u32,
    /// `/k` 内置视口宽（CSS px，缺 `vw` 参数时兜底，固定 1072）
    pub kindle_vw: u32,
    /// `/k` 内置视口高（CSS px，缺 `vh` 参数时兜底，固定 1268）
    pub kindle_vh: u32,
    /// 书源 JS 规则总开关
    pub js_enabled: bool,
    /// 单段 JS 规则的时间预算（毫秒，用于超时提示/统计），固定
    /// [`DEFAULT_JS_TIMEOUT_MS`]。
    pub js_timeout_ms: u64,
    /// 同时打开的用户库连接池上限（LRU 关闭）
    pub db_max_open_users: usize,
    /// 是否允许把已有库一次性 `VACUUM` 转成增量回收模式（默认关闭，避免启动期长事务）
    pub db_vacuum_convert: bool,
    /// 迁移前自动备份的保留份数（`data/backups` 下最多保留几份，默认 5）
    pub db_backup_keep: usize,
    /// 是否允许自愈“仅换行差异”的迁移校验和（固定开启）
    pub migration_repair: bool,
    /// 书源连续失败进入冷却的时长（秒，默认 24h）
    pub source_cooldown_secs: u64,
    /// 源质量：升入 preferred 的最低分（默认 70）
    pub source_tier_preferred_min_score: i32,
    /// 源质量：跌破该分且已有真实使用证据后进入 quarantined（默认 30）
    pub source_tier_quarantine_below_score: i32,
    /// 源质量：连续 N 次达标才升 preferred（默认 3）
    pub source_tier_promote_streak: i64,
    /// 源质量：连续 N 次不达标才降级（默认 2）
    pub source_tier_demote_streak: i64,
    /// 源质量：覆盖旧版本时新评分允许的最低差值（默认 5）
    pub source_tier_update_margin: i32,
    /// 评分权重（合计 100）
    pub source_score_w_connect: i32,
    pub source_score_w_rule: i32,
    pub source_score_w_hit: i32,
    pub source_score_w_parse: i32,
    pub source_score_w_ttfb: i32,
    /// 体检语料抽样条数（每个源每次抽几条，默认 5）
    pub source_bench_samples: usize,
    /// 体检评分权重：命中率（默认 60）
    pub source_bench_w_hit: i32,
    /// 体检评分权重：延迟分（默认 30）
    pub source_bench_w_latency: i32,
    /// 体检评分权重：成功率（默认 10）
    pub source_bench_w_fail: i32,
    /// 精选断层阈值：相邻分数差 >= 该值即截断（默认 8）
    pub source_bench_gap: i32,
    /// 精选数量下限 / 上限（默认 8 / 14）
    pub source_bench_min: usize,
    pub source_bench_max: usize,
    /// 漫画精选单独下限 / 上限（默认 3 / 14）：按语料类型单独配额，避免与小说共用 min 时该类长期选不满
    pub source_bench_comic_min: usize,
    pub source_bench_comic_max: usize,
    /// 精选自动重算间隔（小时，默认 72）：过期后下一次搜索会后台触发一次体检
    pub source_bench_interval_hours: u64,
    /// 规则试跑预览是否允许访问回环/私网/链路本地地址（默认拒绝，防 SSRF）。
    /// 本地调试书源时可用 `PREVIEW_ALLOW_PRIVATE=true` 放行。
    pub preview_allow_private: bool,
    /// 前端静态资源目录。默认 `web/dist` 保持原有行为；
    /// 从其他 cwd 启动时用 `WEB_DIR` 指向绝对路径。
    pub web_dir: String,

    // ---- 馆藏（library.db）----
    /// 临时缓存 TTL（秒，默认 30 天）。只作用于 `tier=temp`，馆藏永不自动删除。
    pub library_temp_ttl_secs: i64,
    /// 磁盘安全阀（字节，默认 1 GiB）：剩余空间低于它时暂停后台整本下载。
    /// 交互阅读不受影响。
    pub library_disk_floor_bytes: u64,
    /// 后台整本下载的并发任务数（默认 1）与单任务章节并发（默认 3）。
    pub library_job_parallel: usize,
    pub library_job_chapter_parallel: usize,
}

impl Config {
    pub fn from_env() -> Self {
        let production = resolve_production(env_prefixed("ENV"));
        let cors_origins = parse_origin_list(env_prefixed("CORS_ORIGINS"));
        // 切片参数有跨字段约束：overlap 不得超过可用高的 1/4（与 SliceParams 的夹取一致）。
        let comic_slice_vh = env_u64("COMIC_SLICE_VH", 1196).clamp(320, 2000) as u32;
        let comic_slice_ov =
            env_u64("COMIC_SLICE_OV", 64).clamp(0, (comic_slice_vh / 4) as u64) as u32;
        Self {
            host: env_prefixed("HOST").unwrap_or_else(|| "0.0.0.0".into()),
            port: env_prefixed("PORT")
                .and_then(|v| v.parse().ok())
                .unwrap_or(8080),
            data_dir: env_prefixed("DATA_DIR").unwrap_or_else(|| "data".into()),
            jwt_secret: env_prefixed("JWT_SECRET").unwrap_or_else(|| DEFAULT_JWT_SECRET.into()),
            production,
            allow_registration: env_bool("ALLOW_REGISTRATION", false),
            cors_origins,

            // 以下为固定运行参数：由产品按 474 MiB 设备统一调好，不再读环境变量。
            // 并发 16：同预算下 8→16 命中源 +3.3pt、首屏不变；上限 16。
            http_concurrency: MAX_SEARCH_CONCURRENCY as usize,
            search_all_slots: MAX_SEARCH_CONCURRENCY as usize,
            source_concurrency_default: SOURCE_CONCURRENCY_DEFAULT,
            http_timeout_secs: 15,
            // 单源预算与整批预算分开：curated 8s/6s，all 8s/40s。
            search_timeout_secs: 8,
            search_all_timeout_secs: 8,
            search_curated_budget_secs: 6,
            search_all_budget_secs: 40,
            search_result_max_bytes: 4 * 1024 * 1024,
            http_max_body_bytes: 5 * 1024 * 1024,
            image_cache_mb: 64,
            image_max_body_bytes: 8 * 1024 * 1024,
            comic_slice: env_bool("COMIC_SLICE", false),
            comic_slice_dw: env_u64("COMIC_SLICE_DW", 928).clamp(320, 2000) as u32,
            comic_slice_vh,
            comic_slice_ov,
            comic_slice_mu: env_u64("COMIC_SLICE_MU", 200).clamp(0, 255) as u8,
            comic_slice_sd: env_u64("COMIC_SLICE_SD", 30).clamp(0, 255) as u8,
            comic_slice_r: env_u64("COMIC_SLICE_R", 96).clamp(8, 480) as u32,
            // `/k` 视口兜底：请求带 `vw`/`vh` 时以请求为准，缺参才用内置值。
            kindle_vw: 1072,
            kindle_vh: 1268,
            js_enabled: true,
            js_timeout_ms: DEFAULT_JS_TIMEOUT_MS,
            db_max_open_users: 8,
            db_vacuum_convert: false,
            db_backup_keep: env_u64("DB_BACKUP_KEEP", 5).clamp(1, 50) as usize,
            migration_repair: true,
            source_cooldown_secs: 24 * 3600,
            source_tier_preferred_min_score: 70,
            source_tier_quarantine_below_score: 30,
            source_tier_promote_streak: 3,
            source_tier_demote_streak: 2,
            source_tier_update_margin: 5,
            source_score_w_connect: 25,
            source_score_w_rule: 15,
            source_score_w_hit: 30,
            source_score_w_parse: 15,
            source_score_w_ttfb: 15,
            source_bench_samples: 5,
            source_bench_w_hit: 60,
            source_bench_w_latency: 30,
            source_bench_w_fail: 10,
            source_bench_gap: 8,
            source_bench_min: 8,
            source_bench_max: 14,
            source_bench_comic_min: 3,
            source_bench_comic_max: 14,
            source_bench_interval_hours: 72,
            preview_allow_private: env_bool("PREVIEW_ALLOW_PRIVATE", false),
            web_dir: env_prefixed("WEB_DIR")
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "web/dist".into()),
            library_temp_ttl_secs: env_u64("LIBRARY_TEMP_TTL_DAYS", 30).clamp(1, 3650) as i64
                * 86400,
            library_disk_floor_bytes: env_u64("LIBRARY_DISK_FLOOR_MB", 1024).clamp(0, 1024 * 1024)
                * 1024
                * 1024,
            library_job_parallel: 1,
            library_job_chapter_parallel: 3,
        }
    }

    /// 启动前校验：生产环境拒绝弱 JWT secret，CORS 只接受精确来源。
    pub fn validate(&self) -> Result<(), String> {
        validate_production_secret(self.production, &self.jwt_secret)?;
        validate_cors_origins(&self.cors_origins)
    }

    pub fn image_cache_limit_bytes(&self) -> usize {
        (self.image_cache_mb * 1024 * 1024) as usize
    }

    /// 共享桶连接串：sqlite://<data_dir>/shared.db
    pub fn shared_db_url(&self) -> String {
        format!("sqlite://{}/shared.db", self.data_dir)
    }

    /// 馆藏库连接串：sqlite://<data_dir>/library.db（全局一份，内容层）
    pub fn library_db_url(&self) -> String {
        format!("sqlite://{}/library.db", self.data_dir)
    }

    /// 用户独立桶连接串：sqlite://<data_dir>/users/<uid>.db（物理分桶）
    pub fn user_db_url(&self, uid: &str) -> String {
        format!("sqlite://{}/users/{}.db", self.data_dir, uid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup_from<'a>(map: &'a HashMap<&'a str, &'a str>) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| map.get(k).map(|v| v.to_string())
    }

    // 新前缀优先：BORANLIB_HOST 与 LEGADO_HOST 同时存在时取前者
    #[test]
    fn boranlib_prefix_wins_over_legacy() {
        let map = HashMap::from([("BORANLIB_HOST", "127.0.0.1"), ("LEGADO_HOST", "0.0.0.0")]);
        assert_eq!(
            lookup_prefixed("HOST", lookup_from(&map)).as_deref(),
            Some("127.0.0.1")
        );
    }

    // 新前缀缺失时回落到旧前缀 LEGADO_
    #[test]
    fn legacy_prefix_is_used_when_boranlib_missing() {
        let map = HashMap::from([("LEGADO_PORT", "3000")]);
        assert_eq!(
            lookup_prefixed("PORT", lookup_from(&map)).as_deref(),
            Some("3000")
        );
    }

    // 两套都缺才返回 None（调用方随后用默认值）
    #[test]
    fn missing_both_prefixes_returns_none() {
        let map: HashMap<&str, &str> = HashMap::new();
        assert_eq!(lookup_prefixed("HOST", lookup_from(&map)), None);
    }

    // 新前缀只设了空串时视为“未设置”，继续回落到 LEGADO_
    #[test]
    fn blank_boranlib_value_falls_back_to_legacy() {
        let map = HashMap::from([("BORANLIB_PORT", "   "), ("LEGADO_PORT", "3000")]);
        assert_eq!(
            lookup_prefixed("PORT", lookup_from(&map)).as_deref(),
            Some("3000")
        );
    }

    // 生产判定：显式值优先；未设置时 debug=开发、release=生产。
    #[test]
    fn production_is_resolved_from_env_or_build_profile() {
        assert!(resolve_production(Some("production".into())));
        assert!(resolve_production(Some(" PROD ".into())));
        assert!(resolve_production(Some("release".into())));
        assert!(!resolve_production(Some("dev".into())));
        assert!(!resolve_production(Some("development".into())));
        assert!(!resolve_production(Some("test".into())));
        // 无法识别的值跟随构建档位，避免拼错后意外放宽生产校验。
        assert_eq!(
            resolve_production(Some("staging".into())),
            !cfg!(debug_assertions)
        );
        assert_eq!(resolve_production(None), !cfg!(debug_assertions));
        assert_eq!(
            resolve_production(Some("   ".into())),
            !cfg!(debug_assertions)
        );
    }

    // 生产拒绝默认 / 过短 secret；开发环境允许默认值（只告警）。
    #[test]
    fn production_secret_validation() {
        assert!(validate_production_secret(false, DEFAULT_JWT_SECRET).is_ok());
        assert!(validate_production_secret(false, "short").is_ok());
        assert!(validate_production_secret(true, DEFAULT_JWT_SECRET).is_err());
        assert!(validate_production_secret(true, "short").is_err());
        assert!(validate_production_secret(true, &"a".repeat(MIN_JWT_SECRET_LEN - 1)).is_err());
        assert!(validate_production_secret(true, &"a".repeat(MIN_JWT_SECRET_LEN)).is_ok());
    }

    // CORS 列表：逗号分隔、去空白、去尾部斜杠、去重、忽略空项。
    #[test]
    fn cors_origin_list_is_normalized() {
        assert!(parse_origin_list(None).is_empty());
        assert!(parse_origin_list(Some("  ".into())).is_empty());
        assert_eq!(
            parse_origin_list(Some(
                " https://a.example , http://b.example:8080/,https://a.example ".into()
            )),
            vec!["https://a.example", "http://b.example:8080"]
        );
    }

    // CORS 校验：只接受精确 http(s) origin，拒绝 *、路径、查询串和非 http(s)。
    #[test]
    fn cors_origins_reject_wildcard_and_paths() {
        assert!(validate_cors_origins(&[]).is_ok());
        assert!(validate_cors_origins(&["https://a.example".into()]).is_ok());
        assert!(validate_cors_origins(&["http://127.0.0.1:5173".into()]).is_ok());
        assert!(validate_cors_origins(&["*".into()]).is_err());
        assert!(validate_cors_origins(&["https://a.example/app".into()]).is_err());
        assert!(validate_cors_origins(&["https://a.example?x=1".into()]).is_err());
        assert!(validate_cors_origins(&["ftp://a.example".into()]).is_err());
        assert!(validate_cors_origins(&["not a url".into()]).is_err());
    }
}
