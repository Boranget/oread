//! 书源健康状态：把“源还能不能用”从静态文档搬进运行时数据库。
//!
//! 设计要点：
//! - `book_sources.enabled` 是用户意志（想不想用），本模块的 `source_health` 是客观观测（还能不能用）。
//! - 只有**站点侧故障**（连接失败/超时/HTTP 非 2xx）才累加 `consecutive_failures`；
//!   **规则引擎故障**（选择器/JSONPath/JS）记为 `partial`，既不清零也不累加，更不冷却——
//!   引擎问题修一次就好，不能因此把好源判死。
//! - 连续失败达到 [`FAIL_THRESHOLD`] 后写入 `cooldown_until`；搜索默认跳过冷却中的源。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::Error;
use futures::stream::{self, StreamExt};
use serde::Serialize;
use sqlx::{FromRow, SqlitePool};

use crate::entities::BookSource;
use crate::error::AppResult;
use crate::req::SourceUnavailable;
use crate::source_quality::{self, Evaluation, Network, ScoreInput, TierConfig};

// 引擎侧只依赖中立事件模块；这里重新导出，保持既有 `source_health::*` 调用路径。
pub use crate::source_event::{
    classify, classify_search_failure, is_timeout_message, note_rule_error,
    reset_rule_anomalies, rule_anomaly, rule_anomaly_map, FailureKind, Outcome, RuleAnomaly,
    STATUS_FAIL, STATUS_NEVER, STATUS_OK, STATUS_PARTIAL,
};

/// 连续站点失败达到该值后进入冷却。
pub const FAIL_THRESHOLD: i64 = 3;
/// 批量探测的并发上限。
pub const PROBE_CONCURRENCY: usize = 8;
/// 一次批量探测的总时长上限（秒）；超时后其余源保持“未测”。
pub const PROBE_TOTAL_BUDGET_SECS: u64 = 90;
/// 巡检/体检默认使用的探测关键词（只验证“搜索请求能不能通”，不关心命中质量）。
pub const DEFAULT_PROBE_KEY: &str = "测试";
/// `last_error` 落库前的最大字符数。
pub const MAX_ERROR_CHARS: usize = 300;

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[path = "source_health_model.rs"]
mod model;
pub use model::*;
#[path = "source_health_scoring.rs"]
mod scoring;
pub use scoring::*;
#[path = "source_health_policy.rs"]
mod policy;
pub use policy::*;
#[path = "source_health_probe.rs"]
mod probe;
pub use probe::*;

#[allow(clippy::field_reassign_with_default)]
#[cfg(test)]
#[path = "source_health_tests.rs"]
mod tests;
