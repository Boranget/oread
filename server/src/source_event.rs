//! 抓取引擎与源健康之间的中立事件/结果模型。
//!
//! `web_book`（抓取引擎）只依赖这里的纯数据类型与「记录事件」入口，
//! 不再反向依赖 `source_health`（健康存储、评分、冷却策略）。
//! `source_health` 负责消费这些结果并落库；探测方向仍是 `source_health -> web_book`，
//! 依赖因此变成单向。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use anyhow::Error;
use serde::Serialize;

use crate::query_class::QueryClass;
use crate::req::SourceUnavailable;

pub const STATUS_OK: &str = "ok";
pub const STATUS_PARTIAL: &str = "partial";
pub const STATUS_FAIL: &str = "fail";
pub const STATUS_NEVER: &str = "never";

/// 一次探测的结果（尚未落库）。
#[derive(Debug, Clone)]
pub struct Outcome {
    pub source_url: String,
    pub status: &'static str,
    pub latency_ms: i64,
    pub error: Option<String>,
    /// 本次搜索解析出的条目数（书名过滤之前）；体检时同样记录，但不算真实使用。
    pub hits: i64,
    /// 其中书名真的包含关键词的条数。只有它能证明「搜到了这本书」，
    /// 是搜索产出率（yield）的分子；`usage=false` 时不参与统计。
    pub kept_hits: i64,
    /// 规则解析是否成功（拿得到结构化结果）。
    pub parsed: bool,
    /// true = 真实搜索使用；false = 导入/巡检体检。
    pub usage: bool,
    /// 本次查询的分类；只用于按 (源, 查询类) 归集产出证据。
    pub query_class: QueryClass,
    /// 静态规则完整度（0–1），用于评分。
    pub rule_complete: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// 站点不可达（连接失败/超时/HTTP 非成功）。
    Site,
    /// 规则引擎不支持的失败（选择器/JSONPath/JS）。
    Engine,
}

/// 把一次失败归类为“站点故障”或“引擎故障”。
/// 只有 `req::fetch*` 路径会带 [`SourceUnavailable`] 标记，其余（解析/规则）一律按引擎处理。
pub fn classify(err: &Error) -> FailureKind {
    if err.downcast_ref::<SourceUnavailable>().is_some() {
        FailureKind::Site
    } else {
        FailureKind::Engine
    }
}

/// 失败文案是否属于「超时」（单源预算用尽或底层请求超时）。
pub fn is_timeout_message(msg: &str) -> bool {
    msg.contains("超时")
}

/// 搜索失败的三元归类：`(健康状态, 错误 kind, 是否计入搜索统计)`。
///
/// - **超时**：`partial` + 不计统计。16 路并发 + 单源预算下超时是「未知」，
///   既不能累计连续失败（会 24h 冷却/隔离），也不能算一次 0 命中
///   （否则冷门关键词搜两轮就把正常源打成隔离）。
/// - **站点故障**（连接失败/HTTP 非成功）：`fail` + 计入，这是明确的站点问题。
/// - **引擎故障**（选择器/JSONPath/JS）：`partial` + 计入，留证据但不判死站点。
///
/// 两段式 job 与 legacy/`/k` 的批量路径共用这一口径，避免同一站点在不同入口
/// 得到不同的健康判定。
pub fn classify_search_failure(msg: &str, engine: bool) -> (&'static str, &'static str, bool) {
    if is_timeout_message(msg) {
        (STATUS_PARTIAL, "timeout", false)
    } else if engine {
        (STATUS_PARTIAL, "engine", true)
    } else {
        (STATUS_FAIL, "site", true)
    }
}

// ---------------- 字段级规则异常台账（进程内） ----------------
///
/// 与 `last_status = partial` 的区别：partial 只表示「这个源在引擎层出过故障」，
/// 而这里精确记录**哪个字段的规则求值抛了异常**（如 JS TypeError），用于排障与
/// `/api/sources` 展示。不落库、不参与冷却，进程重启即清空。
#[derive(Debug, Clone, Default, Serialize)]
pub struct RuleAnomaly {
    pub count: i64,
    pub last_field: String,
    pub last_error: String,
    pub last_at: i64,
}

const MAX_ERROR_CHARS: usize = 300;

static RULE_ANOMALIES: OnceLock<Mutex<HashMap<String, RuleAnomaly>>> = OnceLock::new();

fn rule_anomalies() -> &'static Mutex<HashMap<String, RuleAnomaly>> {
    RULE_ANOMALIES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn truncate_error(msg: &str) -> String {
    let mut out: String = msg.chars().take(MAX_ERROR_CHARS).collect();
    if msg.chars().count() > MAX_ERROR_CHARS {
        out.push('…');
    }
    out
}

/// 记录一次字段级规则求值异常。字段异常只意味着该字段返回空值，
/// **不改变源的健康状态**（由调用方继续按“必需字段为空”的语义处理）。
pub fn note_rule_error(source_url: &str, field: &str, error: &str) {
    let mut map = match rule_anomalies().lock() {
        Ok(m) => m,
        Err(p) => p.into_inner(),
    };
    let e = map.entry(source_url.to_string()).or_default();
    e.count = e.count.saturating_add(1);
    e.last_field = field.to_string();
    e.last_error = truncate_error(error);
    e.last_at = now_ms();
}

pub fn rule_anomaly(source_url: &str) -> Option<RuleAnomaly> {
    let map = match rule_anomalies().lock() {
        Ok(m) => m,
        Err(p) => p.into_inner(),
    };
    map.get(source_url).cloned()
}

pub fn rule_anomaly_map() -> HashMap<String, RuleAnomaly> {
    let map = match rule_anomalies().lock() {
        Ok(m) => m,
        Err(p) => p.into_inner(),
    };
    map.clone()
}

/// 清空台账；`source_urls` 为空时清全部（供健康状态重置使用）。
pub fn reset_rule_anomalies(source_urls: &[String]) {
    let mut map = match rule_anomalies().lock() {
        Ok(m) => m,
        Err(p) => p.into_inner(),
    };
    if source_urls.is_empty() {
        map.clear();
    } else {
        for u in source_urls {
            map.remove(u);
        }
    }
}
