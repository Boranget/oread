//! 书籍修复工作流：导出修复包 → 外部工具/AI 修改 → 上传暂存 → 校验差异 →
//! 管理员确认 → 备份后原子替换 → 可回滚。
//!
//! 修复包不是 EPUB 往返：它包含一份 `repair.json` 和书目录原样的 `book/` 子树。
//! 这样章节 id、阅读顺序、`book-url` 都能逐项核对，阅读进度不会因为重新导入而错位。
//!
//! 安全边界：
//! - 上传包按 ZIP 安全规则解压（路径穿越、盘符、Windows 保留名、压缩炸弹、符号链接）；
//! - 修复包只允许 `repair.json` 与 `book/` 两项根节点；
//! - 校验使用与「Check book」同一套规则，并额外拒绝脚本、事件属性和外网资源；
//! - 章节 id / 来源 URL / 卷标记必须与当前书一致，否则禁止应用；
//! - 应用前把当前目录移进 `.repair/history/<book>/<时间>/book/`，替换失败自动换回；
//! - 永不自动应用：必须有管理员显式点击，且修订号匹配。

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use once_cell::sync::Lazy;
use regex::Regex;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::edit::EditError;
use super::files::{self, CheckIssue};
use super::{atomic_write, import, index, lock_book, usage, OpfMeta, Store};

pub const REPAIR_DIR: &str = ".repair";
pub const SCHEMA: &str = "oread.repair/v1";
const JOBS_DIR: &str = "jobs";
const HISTORY_DIR: &str = "history";
const AGENT_DIR: &str = "agent";
/// 外部/AI 的修复令牌默认 24 小时有效；管理员可随时吊销。
const AGENT_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const PACKAGE_FILE: &str = "package.zip";
const REPORT_FILE: &str = "job.json";

pub const MAX_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;
const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_RATIO: u64 = 200;
const MAX_RATIO_MIN_BYTES: u64 = 8 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_REPORT_CHANGES: usize = 500;
/// 未应用的暂存修复包保留 24 小时，避免上传失败/中断的包长期占空间。
const JOB_TTL: Duration = Duration::from_secs(24 * 60 * 60);

pub const INSTRUCTIONS: &str = "Repair only the files under book/. Keep the EPUB \
directory layout, OEBPS/content.opf book-url, chapter ids, chapter order and \
oread:chapter-url values unchanged. Do not add scripts, iframes, event handlers, or \
network resources. Return a ZIP containing repair.json at the root and the complete \
book/ directory. Do not bump oread:revision yourself; the server does that on apply.";

#[derive(Debug)]
pub enum RepairError {
    BadRequest(String),
    NotFound(String),
    Conflict(String),
    Io(io::Error),
    Internal(String),
}

impl std::fmt::Display for RepairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RepairError::BadRequest(m)
            | RepairError::NotFound(m)
            | RepairError::Conflict(m)
            | RepairError::Internal(m) => f.write_str(m),
            RepairError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RepairError {}

impl From<io::Error> for RepairError {
    fn from(e: io::Error) -> Self {
        RepairError::Io(e)
    }
}

impl From<EditError> for RepairError {
    fn from(e: EditError) -> Self {
        match e {
            EditError::NotFound(m) => RepairError::NotFound(m),
            EditError::BadRequest(m) => RepairError::BadRequest(m),
            EditError::Conflict(m) => RepairError::Conflict(m),
            EditError::Io(e) => RepairError::Io(e),
        }
    }
}

fn bad(msg: impl Into<String>) -> RepairError {
    RepairError::BadRequest(msg.into())
}

fn internal(msg: impl Into<String>) -> RepairError {
    RepairError::Internal(msg.into())
}

// ---------------------------------------------------------------------------
// 修复包清单与报告
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairManifest {
    #[serde(default = "default_schema")]
    pub schema: String,
    pub book_url: String,
    #[serde(default)]
    pub book_id: String,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub created_at: String,
    /// 外部分析/修复工具的自述，例如模型名和一次修复的摘要。
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub instructions: String,
}

fn default_schema() -> String {
    SCHEMA.to_string()
}

fn default_kind() -> String {
    "text".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairIssue {
    pub severity: String,
    pub code: String,
    #[serde(default)]
    pub path: Option<String>,
    pub message: String,
}

impl RepairIssue {
    fn new(severity: &str, code: impl Into<String>, path: Option<String>, message: String) -> Self {
        Self {
            severity: severity.to_string(),
            code: code.into(),
            path,
            message,
        }
    }

    fn from_check(issue: CheckIssue) -> Self {
        Self {
            severity: issue.severity.to_string(),
            code: issue.code,
            path: issue.path,
            message: issue.message,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileChange {
    /// `added` / `removed` / `modified`
    pub kind: String,
    pub path: String,
    #[serde(default)]
    pub old_size: Option<u64>,
    #[serde(default)]
    pub new_size: Option<u64>,
    #[serde(default)]
    pub old_chars: Option<u64>,
    #[serde(default)]
    pub new_chars: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobReport {
    pub job_id: String,
    pub manifest: RepairManifest,
    pub book_url: String,
    pub book_id: String,
    pub title: String,
    pub base_revision: u64,
    pub current_revision: u64,
    pub checked_files: usize,
    pub package_bytes: u64,
    pub book_bytes: u64,
    pub changes: Vec<FileChange>,
    #[serde(default)]
    pub changes_truncated: bool,
    pub issues: Vec<RepairIssue>,
    pub created_at: String,
}

impl JobReport {
    pub fn blocked(&self) -> bool {
        self.issues.iter().any(|i| i.severity == "error")
    }

    pub fn error_count(&self) -> usize {
        self.issues.iter().filter(|i| i.severity == "error").count()
    }

    pub fn warning_count(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == "warning")
            .count()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub history_id: String,
    pub job_id: String,
    pub book_url: String,
    pub title: String,
    pub applied_at: String,
    pub base_revision: u64,
    pub applied_revision: u64,
    /// `applied` / `prepared` / `rolled_back`
    pub status: String,
    #[serde(default)]
    pub rolled_back_at: Option<String>,
    /// 回滚后推进到的修订号；保留 `applied_revision` 作为原始应用记录。
    #[serde(default)]
    pub rollback_revision: Option<u64>,
}

/// 一次发给外部/AI 工具的窄权限修复任务。
///
/// 令牌只绑定一本书、一个基线修订号，只能下载修复包、提交暂存包和查看状态；
/// 没有应用、删除、改元数据的权限。`token_hash` 不进入任何 API 响应。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSession {
    pub session_id: String,
    pub token_hash: String,
    pub book_url: String,
    pub book_id: String,
    pub title: String,
    pub base_revision: u64,
    pub created_at: String,
    pub expires_at_ms: u64,
    /// `issued` / `submitted` / `abandoned` / `revoked`
    pub status: String,
    #[serde(default)]
    pub job_id: Option<String>,
    #[serde(default)]
    pub last_download_at: Option<String>,
    #[serde(default)]
    pub last_submit_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AgentGrant {
    pub token: String,
    pub session: AgentSession,
}

#[derive(Debug, Clone, Copy)]
pub struct ExportReport {
    pub entries: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct ApplyOutcome {
    pub revision: u64,
    pub changed_files: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct RollbackOutcome {
    pub revision: u64,
}

// ---------------------------------------------------------------------------
// 路径与时间
// ---------------------------------------------------------------------------

pub fn repair_root(store: &Store) -> PathBuf {
    store.root().join(REPAIR_DIR)
}

pub fn job_dir(store: &Store, job_id: &str) -> PathBuf {
    repair_root(store).join(JOBS_DIR).join(job_id)
}

fn history_root(store: &Store, book_id: &str) -> PathBuf {
    repair_root(store).join(HISTORY_DIR).join(book_id)
}

fn history_dir(store: &Store, book_id: &str, history_id: &str) -> PathBuf {
    history_root(store, book_id).join(history_id)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// 32 位十六进制任务号，直接当作目录名；调用方传入时必须校验。
pub fn new_job_id() -> Result<String, RepairError> {
    let mut buf = [0u8; 16];
    getrandom::getrandom(&mut buf)
        .map_err(|e| RepairError::Internal(format!("生成修复任务号失败：{e}")))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

fn valid_job_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

fn validate_job_id(id: &str) -> Result<(), RepairError> {
    if valid_job_id(id) {
        Ok(())
    } else {
        Err(bad("修复任务号不合法"))
    }
}

fn valid_history_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

// ---------------------------------------------------------------------------
// 导出修复包
// ---------------------------------------------------------------------------

/// 把当前书目录打包成修复包。漫画暂不支持：漫画的页表和 `oread.json`
/// 与 EPUB 目录语义不同，先保证文字书的修复链路可靠。
pub async fn export_package(
    store: &Store,
    book_url: &str,
    out: &Path,
) -> Result<ExportReport, RepairError> {
    let book_url = book_url.trim();
    if book_url.is_empty() {
        return Err(bad("book_url 不能为空"));
    }
    let Some(opened) = store.open_book(book_url).await? else {
        if store.open_comic(book_url).await?.is_some() {
            return Err(RepairError::Conflict(
                "漫画修复暂未开放；请先用「导出 CBZ」把文件交给外部工具处理".into(),
            ));
        }
        return Err(RepairError::NotFound("书目录不存在".into()));
    };
    let manifest = RepairManifest {
        schema: SCHEMA.into(),
        book_url: book_url.to_string(),
        book_id: Store::book_id(book_url),
        revision: opened.meta.revision,
        title: opened.meta.title.clone(),
        kind: "text".into(),
        created_at: now_rfc3339(),
        agent: None,
        summary: None,
        instructions: INSTRUCTIONS.into(),
    };
    let dir = opened.dir.clone();
    let out = out.to_path_buf();
    tokio::task::spawn_blocking(move || write_package(&dir, &manifest, &out))
        .await
        .map_err(|e| internal(format!("打包修复包失败：{e}")))?
}

fn write_package(
    book_dir: &Path,
    manifest: &RepairManifest,
    out: &Path,
) -> Result<ExportReport, RepairError> {
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    let part = out.with_extension("zip.part");
    let file = fs::File::create(&part)?;
    let mut zip = zip::ZipWriter::new(file);

    let manifest_bytes = serde_json::to_vec_pretty(manifest)
        .map_err(|e| internal(format!("生成 repair.json 失败：{e}")))?;
    zip.start_file("repair.json", zip_opts("repair.json"))
        .map_err(|e| internal(format!("写入 repair.json 失败：{e}")))?;
    zip.write_all(&manifest_bytes)
        .map_err(|e| internal(format!("写入 repair.json 失败：{e}")))?;

    let mut items = Vec::new();
    collect_export_files(book_dir, "", &mut items)?;
    items.sort_by(|a, b| a.0.cmp(&b.0));
    let entries = items.len() + 1;
    for (rel, path) in items {
        let name = format!("book/{rel}");
        zip.start_file(&name, zip_opts(&name))
            .map_err(|e| internal(format!("写入 {name} 失败：{e}")))?;
        let mut src = fs::File::open(&path)?;
        io::copy(&mut src, &mut zip).map_err(|e| internal(format!("写入 {name} 失败：{e}")))?;
    }
    let bytes = zip
        .finish()
        .map_err(|e| internal(format!("完成修复包失败：{e}")))?
        .metadata()?
        .len();
    fs::rename(&part, out)?;
    Ok(ExportReport { entries, bytes })
}

fn collect_export_files(
    root: &Path,
    rel: &str,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), RepairError> {
    let dir = if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.contains(".tmp-") {
            continue;
        }
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            return Err(bad(format!("书目录含符号链接，拒绝打包：{name}")));
        }
        let child_rel = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if ft.is_dir() {
            collect_export_files(root, &child_rel, out)?;
        } else if ft.is_file() {
            out.push((child_rel, entry.path()));
        }
    }
    Ok(())
}

fn zip_opts(name: &str) -> zip::write::SimpleFileOptions {
    const STORED_EXT: [&str; 8] = ["jpg", "jpeg", "png", "webp", "gif", "avif", "bmp", "ttf"];
    let ext = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let method = if STORED_EXT.contains(&ext.as_str()) {
        zip::CompressionMethod::Stored
    } else {
        zip::CompressionMethod::Deflated
    };
    zip::write::SimpleFileOptions::default().compression_method(method)
}

// ---------------------------------------------------------------------------
// 上传、解压、校验
// ---------------------------------------------------------------------------

/// 清理超过 TTL 的未应用暂存包。失败不影响当前上传。
pub async fn prune_jobs(store: &Store) {
    let root = repair_root(store).join(JOBS_DIR);
    let Ok(mut rd) = tokio::fs::read_dir(&root).await else {
        return;
    };
    let now = SystemTime::now();
    while let Ok(Some(entry)) = rd.next_entry().await {
        let stale = entry
            .metadata()
            .await
            .and_then(|m| m.modified())
            .map(|t| now.duration_since(t).unwrap_or_default() > JOB_TTL)
            .unwrap_or(false);
        if stale {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
}

/// 解压上传的修复包并生成校验报告。调用方负责先把 ZIP 流式写进
/// `job_dir(store, job_id)/package.zip`。
pub async fn inspect_job(store: &Store, job_id: &str) -> Result<JobReport, RepairError> {
    validate_job_id(job_id)?;
    let dir = job_dir(store, job_id);
    let package = dir.join(PACKAGE_FILE);
    let package_bytes = tokio::fs::metadata(&package)
        .await
        .map_err(|_| RepairError::NotFound("修复包不存在或上传未完成".into()))?
        .len();
    if package_bytes == 0 {
        return Err(bad("修复包是空文件"));
    }
    if package_bytes > MAX_PACKAGE_BYTES {
        return Err(bad(format!(
            "修复包超过 {} MiB 上限",
            MAX_PACKAGE_BYTES / 1024 / 1024
        )));
    }

    let book_dir = dir.join("book");
    if book_dir.exists() {
        tokio::fs::remove_dir_all(&book_dir).await?;
    }
    let package_for_task = package.clone();
    let book_for_task = book_dir.clone();
    let manifest =
        tokio::task::spawn_blocking(move || extract_package(&package_for_task, &book_for_task))
            .await
            .map_err(|e| internal(format!("解压修复包失败：{e}")))??;

    let report = validate_job(store, job_id, manifest, package_bytes).await?;
    let raw = serde_json::to_vec_pretty(&report)
        .map_err(|e| internal(format!("序列化校验报告失败：{e}")))?;
    tokio::fs::write(dir.join(REPORT_FILE), raw).await?;
    Ok(report)
}

async fn validate_job(
    store: &Store,
    job_id: &str,
    manifest: RepairManifest,
    package_bytes: u64,
) -> Result<JobReport, RepairError> {
    if manifest.schema != SCHEMA {
        return Err(bad(format!(
            "repair.json schema 必须是 {SCHEMA}，收到 {}",
            manifest.schema
        )));
    }
    let book_url = manifest.book_url.trim().to_string();
    if book_url.is_empty() {
        return Err(bad("repair.json 缺少 book_url"));
    }
    if !manifest.book_id.trim().is_empty() && manifest.book_id.trim() != Store::book_id(&book_url) {
        return Err(bad("repair.json 的 book_id 与 book_url 不一致"));
    }
    if !manifest.kind.trim().is_empty() && manifest.kind.trim() != "text" {
        return Err(bad("当前只接受文字书（kind=text）的修复包"));
    }
    let Some(current) = store.open_book(&book_url).await? else {
        if store.open_comic(&book_url).await?.is_some() {
            return Err(bad("漫画修复暂未开放"));
        }
        return Err(RepairError::NotFound("目标书目录不存在".into()));
    };

    let job = job_dir(store, job_id);
    let staged_dir = job.join("book");
    let staged_meta = store
        .read_opf(&staged_dir)
        .await
        .map_err(|e| bad(format!("修复包的 book/ 不是可打开的 EPUB 目录：{e}")))?;

    let mut issues = Vec::new();
    let opf_raw = tokio::fs::read_to_string(staged_dir.join("OEBPS").join("content.opf")).await?;
    if !opf_raw.contains("property=\"oread:revision\"") {
        issues.push(RepairIssue::new(
            "error",
            "oread_revision_missing",
            Some("OEBPS/content.opf".into()),
            "修复包的 content.opf 缺少 oread:revision，无法安全推进修订号".into(),
        ));
    }
    if manifest.revision != current.meta.revision {
        issues.push(RepairIssue::new(
            "error",
            "stale_revision",
            Some("repair.json".into()),
            format!(
                "修复包基于修订号 {}，当前书是 {}；请重新导出修复包再修改",
                manifest.revision, current.meta.revision
            ),
        ));
    }
    compare_structure(&current.meta, &staged_meta, &mut issues);
    compare_metadata(&current.meta, &staged_meta, &mut issues);

    let check = files::check_book_dir(&staged_dir, &book_url).await?;
    issues.extend(check.issues.into_iter().map(RepairIssue::from_check));

    let diff_dir = staged_dir.clone();
    let (changes, changes_truncated, book_bytes) =
        tokio::task::spawn_blocking(move || diff_dirs(&current.dir, &diff_dir))
            .await
            .map_err(|e| internal(format!("比较修复包失败：{e}")))??;
    let issues = tokio::task::spawn_blocking(move || {
        let mut issues = issues;
        scan_active_content(&staged_dir, &mut issues);
        issues
    })
    .await
    .map_err(|e| internal(format!("检查活动内容失败：{e}")))?;

    let mut issues = issues;
    issues.sort_by(|a, b| {
        (a.severity != "error")
            .cmp(&(b.severity != "error"))
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.code.cmp(&b.code))
    });

    Ok(JobReport {
        job_id: job_id.to_string(),
        book_url: book_url.clone(),
        book_id: Store::book_id(&book_url),
        title: if manifest.title.trim().is_empty() {
            current.meta.title.clone()
        } else {
            manifest.title.clone()
        },
        base_revision: manifest.revision,
        current_revision: current.meta.revision,
        checked_files: check.checked_files,
        package_bytes,
        book_bytes,
        changes,
        changes_truncated,
        issues,
        created_at: now_rfc3339(),
        manifest,
    })
}

fn compare_structure(current: &OpfMeta, staged: &OpfMeta, issues: &mut Vec<RepairIssue>) {
    if current.chapters.len() != staged.chapters.len() {
        issues.push(RepairIssue::new(
            "error",
            "chapter_count_changed",
            Some("OEBPS/content.opf".into()),
            format!(
                "章节数从 {} 变成 {}；修复包不得增删章节",
                current.chapters.len(),
                staged.chapters.len()
            ),
        ));
    }
    let n = current.chapters.len().min(staged.chapters.len());
    for i in 0..n {
        let a = &current.chapters[i];
        let b = &staged.chapters[i];
        if a.id != b.id {
            issues.push(RepairIssue::new(
                "error",
                "chapter_id_changed",
                Some(format!("OEBPS/{}", b.href)),
                format!("第 {} 章 id 从 {} 变成 {}", i + 1, a.id, b.id),
            ));
        }
        if a.is_volume != b.is_volume {
            issues.push(RepairIssue::new(
                "error",
                "chapter_volume_changed",
                Some(format!("OEBPS/{}", b.href)),
                format!("第 {} 章的「卷」标记发生变化", i + 1),
            ));
        }
        if a.url.as_deref().map(str::trim) != b.url.as_deref().map(str::trim) {
            issues.push(RepairIssue::new(
                "error",
                "chapter_url_changed",
                Some(format!("OEBPS/{}", b.href)),
                format!("第 {} 章的来源 URL 发生变化，会打断阅读进度映射", i + 1),
            ));
        }
    }
}

fn compare_metadata(current: &OpfMeta, staged: &OpfMeta, issues: &mut Vec<RepairIssue>) {
    let mut changed = Vec::new();
    if current.title != staged.title {
        changed.push("书名");
    }
    if current.author != staged.author {
        changed.push("作者");
    }
    if current.language != staged.language {
        changed.push("语言");
    }
    if current.publisher != staged.publisher {
        changed.push("出版社");
    }
    if !changed.is_empty() {
        issues.push(RepairIssue::new(
            "warning",
            "metadata_changed",
            Some("OEBPS/content.opf".into()),
            format!("应用后{}会变化，请确认这是修复需要的", changed.join("、")),
        ));
    }
}

fn extract_package(package: &Path, book_dir: &Path) -> Result<RepairManifest, RepairError> {
    let file = fs::File::open(package)?;
    let mut zip =
        zip::ZipArchive::new(file).map_err(|e| bad(format!("修复包不是有效的 ZIP：{e}")))?;
    if zip.len() > MAX_ENTRIES {
        return Err(bad(format!(
            "修复包条目过多（{}，上限 {MAX_ENTRIES}）",
            zip.len()
        )));
    }

    let mut manifest: Option<RepairManifest> = None;
    let mut seen: HashSet<String> = HashSet::new();
    let mut total = 0u64;
    fs::create_dir_all(book_dir)?;

    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| bad(format!("读取 ZIP 条目失败：{e}")))?;
        let raw_name = entry
            .name()
            .map_err(|e| bad(format!("ZIP 条目名无法解码：{e}")))?
            .to_string();
        if entry.is_dir() {
            continue;
        }
        if entry.encrypted() {
            return Err(bad(format!("修复包含加密条目：{raw_name}")));
        }
        if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(bad(format!("修复包含符号链接：{raw_name}")));
        }
        import::validate_entry_name(&raw_name).map_err(|e| bad(e.to_string()))?;
        let name = import::normalize_zip_path(&raw_name);
        if name.is_empty() {
            continue;
        }
        if name.split('/').any(|seg| seg.starts_with('.')) || name.contains(".tmp-") {
            return Err(bad(format!("修复包含隐藏/临时文件：{name}")));
        }
        let key = name.to_ascii_lowercase();
        if !seen.insert(key) {
            return Err(bad(format!("修复包含重复条目：{name}")));
        }

        let size = entry.size();
        let compressed = entry.compressed_size();
        if size > MAX_ENTRY_BYTES {
            return Err(bad(format!("单文件过大：{name}（{size} 字节）")));
        }
        if size > MAX_RATIO_MIN_BYTES && (compressed == 0 || size / compressed > MAX_RATIO) {
            return Err(bad(format!(
                "压缩比异常，疑似压缩炸弹：{name}（{compressed} → {size} 字节）"
            )));
        }
        total = total.saturating_add(size);
        if total > MAX_TOTAL_BYTES {
            return Err(bad("修复包解压后总大小超过 2 GiB 上限"));
        }

        if name == "repair.json" {
            if manifest.is_some() {
                return Err(bad("修复包含多份 repair.json"));
            }
            let bytes = read_zip_entry(&mut entry, MAX_MANIFEST_BYTES)?;
            manifest = Some(
                serde_json::from_slice(&bytes)
                    .map_err(|e| bad(format!("repair.json 格式不合法：{e}")))?,
            );
            continue;
        }
        let Some(rel) = name.strip_prefix("book/") else {
            return Err(bad(format!(
                "修复包根目录只允许 repair.json 和 book/，收到：{name}"
            )));
        };
        if rel.is_empty() {
            return Err(bad("修复包含空的 book/ 条目"));
        }
        validate_rel_path(rel)?;
        let dest = book_dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = fs::File::create(&dest)?;
        copy_limited(&mut entry, &mut out, MAX_ENTRY_BYTES)
            .map_err(|e| bad(format!("解压 {name} 失败：{e}")))?;
    }

    manifest.ok_or_else(|| bad("修复包缺少 repair.json"))
}

fn copy_limited<R: Read, W: Write>(reader: &mut R, out: &mut W, max: u64) -> io::Result<u64> {
    let mut total = 0u64;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > max {
            return Err(io::Error::other("解压后的文件超过上限"));
        }
        out.write_all(&buf[..n])?;
    }
    Ok(total)
}

fn read_zip_entry<R: Read>(reader: &mut R, max: u64) -> Result<Vec<u8>, RepairError> {
    let mut out = Vec::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if out.len() as u64 + n as u64 > max {
            return Err(bad("repair.json 过大"));
        }
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

fn validate_rel_path(rel: &str) -> Result<(), RepairError> {
    let path = Path::new(rel);
    if path.is_absolute() {
        return Err(bad(format!("修复包路径非法：{rel}")));
    }
    for part in path.components() {
        if matches!(
            part,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(bad(format!("修复包路径越界：{rel}")));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 差异与活动内容
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fingerprint {
    size: u64,
    chars: Option<u64>,
    hash: [u8; 32],
}

fn diff_dirs(old: &Path, new: &Path) -> Result<(Vec<FileChange>, bool, u64), RepairError> {
    let old_files = fingerprint_tree(old)?;
    let new_files = fingerprint_tree(new)?;
    let mut changes = Vec::new();
    let mut truncated = false;
    let mut keys: Vec<&String> = old_files.keys().chain(new_files.keys()).collect();
    keys.sort();
    keys.dedup();
    for path in keys {
        let a = old_files.get(path);
        let b = new_files.get(path);
        let change = match (a, b) {
            (None, Some(b)) => Some(FileChange {
                kind: "added".into(),
                path: path.clone(),
                old_size: None,
                new_size: Some(b.size),
                old_chars: None,
                new_chars: b.chars,
            }),
            (Some(a), None) => Some(FileChange {
                kind: "removed".into(),
                path: path.clone(),
                old_size: Some(a.size),
                new_size: None,
                old_chars: a.chars,
                new_chars: None,
            }),
            (Some(a), Some(b)) if a != b => Some(FileChange {
                kind: "modified".into(),
                path: path.clone(),
                old_size: Some(a.size),
                new_size: Some(b.size),
                old_chars: a.chars,
                new_chars: b.chars,
            }),
            _ => None,
        };
        if let Some(change) = change {
            if changes.len() >= MAX_REPORT_CHANGES {
                truncated = true;
                continue;
            }
            changes.push(change);
        }
    }
    let bytes = new_files.values().map(|f| f.size).sum();
    Ok((changes, truncated, bytes))
}

fn fingerprint_tree(root: &Path) -> Result<BTreeMap<String, Fingerprint>, RepairError> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.contains(".tmp-") {
                continue;
            }
            let ft = entry.file_type()?;
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let path = entry.path();
            let rel = path
                .strip_prefix(root)
                .map_err(|_| internal("计算相对路径失败"))?
                .to_string_lossy()
                .replace('\\', "/");
            let data = fs::read(&path)?;
            let size = data.len() as u64;
            let chars = if is_text_path(&rel) && size <= files::MAX_TEXT_BYTES {
                std::str::from_utf8(&data)
                    .ok()
                    .map(|s| s.chars().count() as u64)
            } else {
                None
            };
            let hash: [u8; 32] = Sha256::digest(&data).into();
            out.insert(rel, Fingerprint { size, chars, hash });
        }
    }
    Ok(out)
}

fn is_text_path(path: &str) -> bool {
    matches!(
        Path::new(path)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "xhtml" | "html" | "css" | "xml" | "opf" | "ncx" | "svg" | "txt"
    )
}

static RE_SCRIPT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?is)<script\b").expect("valid script regex"));
static RE_IFRAME: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?is)<(iframe|object|embed)\b").expect("valid frame regex"));
static RE_HANDLER: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?is)\son[a-z]+\s*=").expect("valid handler regex"));
static RE_JS_URL: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?is)(?:href|src|xlink:href)\s*=\s*["']\s*javascript:"#)
        .expect("valid javascript url regex")
});
static RE_REMOTE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?is)(?:src|xlink:href)\s*=\s*["']\s*(?:https?:)?//"#)
        .expect("valid remote resource regex")
});
static RE_CSS_REMOTE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?is)(?:@import\s+|url\()\s*["']?\s*(?:https?:)?//"#)
        .expect("valid css remote regex")
});
static ALL_ELEMENTS: Lazy<Selector> =
    Lazy::new(|| Selector::parse("*").expect("valid all-elements selector"));

/// 浏览器解析 URL 前会忽略空白与控制字符，`java\nscript:` 同样是危险链接。
fn is_script_url(raw: &str) -> bool {
    let compact: String = raw
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && !c.is_control())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    compact.starts_with("javascript:") || compact.starts_with("vbscript:")
}

/// 用与图书导入相同的 DOM 解析器检查 XHTML/SVG，避免正则漏掉
/// `srcset`、`poster`、`link href`、内联 style 与实体编码的 `javascript:`。
fn dom_active_codes(text: &str) -> Vec<&'static str> {
    let doc = Html::parse_document(text);
    let mut codes = Vec::new();
    for el in doc.select(&ALL_ELEMENTS) {
        for (key, value) in el.value().attrs() {
            let name = key.rsplit(':').next().unwrap_or(key).to_ascii_lowercase();
            let url_attr = matches!(
                name.as_str(),
                "href"
                    | "src"
                    | "data"
                    | "poster"
                    | "action"
                    | "formaction"
                    | "background"
                    | "cite"
                    | "longdesc"
            );
            if url_attr && is_script_url(value) {
                codes.push("active_javascript_url");
            }
            if name == "srcset" {
                for part in value.split(',') {
                    if part.split_whitespace().next().is_some_and(is_script_url) {
                        codes.push("active_javascript_url");
                    }
                }
            }
        }
    }
    codes
}

fn scan_active_content(book_dir: &Path, issues: &mut Vec<RepairIssue>) {
    let mut stack = vec![book_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.contains(".tmp-") {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(entry.path());
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let path = entry.path();
            let rel = path
                .strip_prefix(book_dir)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| name.clone());
            if !is_text_path(&rel) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() > files::MAX_TEXT_BYTES {
                issues.push(RepairIssue::new(
                    "error",
                    "text_file_too_large",
                    Some(rel),
                    "文本文件超过 8 MiB，拒绝应用".into(),
                ));
                continue;
            }
            let Ok(data) = fs::read(&path) else {
                continue;
            };
            let Ok(text) = std::str::from_utf8(&data) else {
                issues.push(RepairIssue::new(
                    "error",
                    "text_not_utf8",
                    Some(rel),
                    "文本文件不是 UTF-8，拒绝应用".into(),
                ));
                continue;
            };
            let ext = Path::new(&rel)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let mut codes: Vec<&str> = Vec::new();
            if RE_SCRIPT.is_match(text) {
                codes.push("active_script");
            }
            if RE_IFRAME.is_match(text) {
                codes.push("active_frame");
            }
            if RE_HANDLER.is_match(text) {
                codes.push("active_event_handler");
            }
            if RE_JS_URL.is_match(text) {
                codes.push("active_javascript_url");
            }
            // XHTML/SVG 走与导入相同的 DOM 校验：srcset、poster、link href、内联 style
            // 以及实体编码的 URL 正则都容易漏，必须按解析后的属性判断。
            if matches!(ext.as_str(), "xhtml" | "html" | "svg") {
                if import::validate_xhtml_resources(text, &rel).is_err() {
                    codes.push("external_resource");
                }
                codes.extend(dom_active_codes(text));
            } else if ext == "css" && import::validate_css(text, &rel).is_err() {
                codes.push("external_resource");
            }
            if RE_REMOTE.is_match(text) || (ext == "css" && RE_CSS_REMOTE.is_match(text)) {
                codes.push("external_resource");
            }
            codes.sort_unstable();
            codes.dedup();
            for code in codes {
                issues.push(RepairIssue::new(
                    "error",
                    code,
                    Some(rel.clone()),
                    match code {
                        "active_script" => "修复包包含 <script>，不允许应用".into(),
                        "active_frame" => "修复包包含 iframe/object/embed，不允许应用".into(),
                        "active_event_handler" => "修复包包含 on…= 事件属性，不允许应用".into(),
                        "active_javascript_url" => "修复包包含 javascript: 链接，不允许应用".into(),
                        _ => "修复包引用了外网资源或站外路径，离线阅读不可用".into(),
                    },
                ));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 读取、丢弃、应用
// ---------------------------------------------------------------------------

pub async fn read_report(store: &Store, job_id: &str) -> Result<JobReport, RepairError> {
    validate_job_id(job_id)?;
    let path = job_dir(store, job_id).join(REPORT_FILE);
    let raw = tokio::fs::read(&path)
        .await
        .map_err(|_| RepairError::NotFound("修复任务不存在或已过期".into()))?;
    serde_json::from_slice(&raw).map_err(|e| internal(format!("读取修复报告失败：{e}")))
}

/// 列出某本书尚未应用的修复包（管理员直接上传或 AI 令牌提交的都在这里）。
/// 应用/放弃后任务目录会被删除，所以这里天然只剩待审核项。
pub async fn list_pending_jobs(
    store: &Store,
    book_url: &str,
) -> Result<Vec<JobReport>, RepairError> {
    let book_url = book_url.trim();
    if book_url.is_empty() {
        return Err(bad("book_url 不能为空"));
    }
    let root = repair_root(store).join(JOBS_DIR);
    let mut out = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(&root).await else {
        return Ok(out);
    };
    while let Ok(Some(entry)) = rd.next_entry().await {
        let Ok(raw) = tokio::fs::read(entry.path().join(REPORT_FILE)).await else {
            continue;
        };
        let Ok(report) = serde_json::from_slice::<JobReport>(&raw) else {
            continue;
        };
        if report.book_url == book_url {
            out.push(report);
        }
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    out.truncate(20);
    Ok(out)
}

pub async fn discard_job(store: &Store, job_id: &str) -> Result<(), RepairError> {
    validate_job_id(job_id)?;
    let dir = job_dir(store, job_id);
    if !dir.is_dir() {
        return Err(RepairError::NotFound("修复任务不存在或已过期".into()));
    }
    tokio::fs::remove_dir_all(&dir).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 外部/AI 工具的一次性令牌
// ---------------------------------------------------------------------------

fn agent_root(store: &Store) -> PathBuf {
    repair_root(store).join(AGENT_DIR)
}

fn agent_session_dir(store: &Store, session_id: &str) -> PathBuf {
    agent_root(store).join(session_id)
}

fn hash_token(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

fn random_hex(bytes: usize) -> Result<String, RepairError> {
    let mut buf = vec![0u8; bytes];
    getrandom::getrandom(&mut buf)
        .map_err(|e| RepairError::Internal(format!("生成修复令牌失败：{e}")))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// 令牌格式：`rp_<session_id>_<secret>`。session_id 直接定位目录，
/// secret 只存哈希，泄漏 `meta.json` 也无法反推出令牌。
fn parse_agent_token(token: &str) -> Option<(&str, &str)> {
    let rest = token.trim().strip_prefix("rp_")?;
    let (session_id, secret) = rest.split_once('_')?;
    let hex = |s: &str| s.chars().all(|c| c.is_ascii_hexdigit());
    if valid_job_id(session_id) && secret.len() == 64 && hex(secret) {
        Some((session_id, secret))
    } else {
        None
    }
}

async fn read_agent_session(store: &Store, session_id: &str) -> Result<AgentSession, RepairError> {
    if !valid_job_id(session_id) {
        return Err(bad("修复令牌不合法"));
    }
    let path = agent_session_dir(store, session_id).join("meta.json");
    let raw = tokio::fs::read(&path)
        .await
        .map_err(|_| RepairError::NotFound("修复令牌不存在或已过期".into()))?;
    serde_json::from_slice(&raw).map_err(|e| internal(format!("读取修复令牌失败：{e}")))
}

async fn write_agent_session(store: &Store, session: &AgentSession) -> Result<(), RepairError> {
    let dir = agent_session_dir(store, &session.session_id);
    tokio::fs::create_dir_all(&dir).await?;
    let raw = serde_json::to_vec_pretty(session)
        .map_err(|e| internal(format!("序列化修复令牌失败：{e}")))?;
    atomic_write(&dir.join("meta.json"), &raw).await?;
    Ok(())
}

/// 管理员为当前书签发一个 AI/外部工具修复令牌。
pub async fn create_agent_session(
    store: &Store,
    book_url: &str,
) -> Result<AgentGrant, RepairError> {
    let book_url = book_url.trim();
    let Some(opened) = store.open_book(book_url).await? else {
        if store.open_comic(book_url).await?.is_some() {
            return Err(RepairError::Conflict(
                "漫画修复暂未开放，暂不能签发修复令牌".into(),
            ));
        }
        return Err(RepairError::NotFound("书目录不存在".into()));
    };
    prune_agent_sessions(store).await;
    let session_id = new_job_id()?;
    let secret = random_hex(32)?;
    let token = format!("rp_{session_id}_{secret}");
    let session = AgentSession {
        session_id,
        token_hash: hash_token(&token),
        book_url: book_url.to_string(),
        book_id: Store::book_id(book_url),
        title: opened.meta.title.clone(),
        base_revision: opened.meta.revision,
        created_at: now_rfc3339(),
        expires_at_ms: now_ms() + AGENT_TTL.as_millis() as u64,
        status: "issued".into(),
        job_id: None,
        last_download_at: None,
        last_submit_at: None,
    };
    write_agent_session(store, &session).await?;
    Ok(AgentGrant { token, session })
}

/// 校验令牌并返回会话。过期/吊销/放弃都会拒绝。
pub async fn resolve_agent(
    store: &Store,
    token: &str,
) -> Result<(AgentSession, PathBuf), RepairError> {
    let (session_id, _) = parse_agent_token(token)
        .ok_or_else(|| RepairError::BadRequest("修复令牌格式不合法".into()))?;
    let session = read_agent_session(store, session_id).await?;
    if session.token_hash != hash_token(token.trim()) {
        return Err(RepairError::NotFound("修复令牌不存在或已过期".into()));
    }
    if session.status == "revoked" || session.status == "abandoned" {
        return Err(RepairError::Conflict("修复令牌已失效".into()));
    }
    if now_ms() > session.expires_at_ms {
        return Err(RepairError::Conflict(
            "修复令牌已过期，请让管理员重新生成".into(),
        ));
    }
    let dir = agent_session_dir(store, session_id);
    Ok((session, dir))
}

/// 令牌下载修复包：只允许下载基线修订号对应的版本。
pub async fn agent_export_package(
    store: &Store,
    session: &AgentSession,
    out: &Path,
) -> Result<ExportReport, RepairError> {
    let Some(current) = store.open_book(&session.book_url).await? else {
        return Err(RepairError::NotFound("书目录不存在".into()));
    };
    if current.meta.revision != session.base_revision {
        return Err(RepairError::Conflict(
            "书在签发令牌后已被修改，请让管理员重新生成修复令牌".into(),
        ));
    }
    export_package(store, &session.book_url, out).await
}

/// 记录令牌下载时间；写失败不影响下载本身。
pub async fn mark_agent_download(store: &Store, session: &mut AgentSession) {
    session.last_download_at = Some(now_rfc3339());
    if let Err(e) = write_agent_session(store, session).await {
        tracing::warn!(session = %session.session_id, error = %e, "repair token download marker failed");
    }
}

/// 提交成功后把令牌指向新任务；旧任务（重复提交时）清掉。
pub async fn attach_agent_job(
    store: &Store,
    session: &mut AgentSession,
    job_id: &str,
) -> Result<(), RepairError> {
    validate_job_id(job_id)?;
    if session.status == "revoked" || session.status == "abandoned" {
        return Err(RepairError::Conflict("修复令牌已失效".into()));
    }
    let old = session.job_id.replace(job_id.to_string());
    session.status = "submitted".into();
    session.last_submit_at = Some(now_rfc3339());
    write_agent_session(store, session).await?;
    if let Some(old) = old {
        if old != job_id && valid_job_id(&old) {
            let _ = tokio::fs::remove_dir_all(job_dir(store, &old)).await;
        }
    }
    Ok(())
}

/// AI/外部工具令牌不允许改元数据：把元数据变更从提醒提升为错误，
/// 并重写暂存报告，让管理员看到的就是“不能应用”，而不是只靠口头约定。
pub async fn block_agent_metadata_changes(
    store: &Store,
    report: &mut JobReport,
) -> Result<(), RepairError> {
    let mut changed = false;
    for issue in &mut report.issues {
        if issue.code == "metadata_changed" && issue.severity != "error" {
            issue.severity = "error".into();
            issue.message = "AI 修复令牌不能修改书名/作者等元数据；请撤销这些改动后重新提交".into();
            changed = true;
        }
    }
    if !changed {
        return Ok(());
    }
    let raw =
        serde_json::to_vec(report).map_err(|e| internal(format!("序列化修复报告失败：{e}")))?;
    let path = job_dir(store, &report.job_id).join(REPORT_FILE);
    atomic_write(&path, &raw).await?;
    Ok(())
}

/// 外部工具主动放弃：令牌失效并清理暂存包。
pub async fn abandon_agent(store: &Store, session: &mut AgentSession) -> Result<(), RepairError> {
    session.status = "abandoned".into();
    write_agent_session(store, session).await?;
    if let Some(job_id) = &session.job_id {
        if valid_job_id(job_id) {
            let _ = tokio::fs::remove_dir_all(job_dir(store, job_id)).await;
        }
    }
    Ok(())
}

/// 管理员吊销令牌；已提交的暂存包一并清理，避免留下无人审核的任务。
pub async fn revoke_agent_session(store: &Store, session_id: &str) -> Result<(), RepairError> {
    let mut session = read_agent_session(store, session_id).await?;
    session.status = "revoked".into();
    write_agent_session(store, &session).await?;
    if let Some(job_id) = &session.job_id {
        if valid_job_id(job_id) {
            let _ = tokio::fs::remove_dir_all(job_dir(store, job_id)).await;
        }
    }
    Ok(())
}

/// 清理过期超过 7 天的令牌目录；未过期的任务不碰。
pub async fn prune_agent_sessions(store: &Store) {
    let root = agent_root(store);
    let Ok(mut rd) = tokio::fs::read_dir(&root).await else {
        return;
    };
    let cutoff = now_ms().saturating_sub(7 * 24 * 60 * 60 * 1000);
    while let Ok(Some(entry)) = rd.next_entry().await {
        let Ok(raw) = tokio::fs::read(entry.path().join("meta.json")).await else {
            continue;
        };
        let Ok(session) = serde_json::from_slice::<AgentSession>(&raw) else {
            continue;
        };
        if session.expires_at_ms < cutoff {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
}

/// 应用修复：必须显式传入当前修订号。成功后书目录修订号 +1，索引与统计刷新。
pub async fn apply_job(
    store: &Store,
    pool: &sqlx::SqlitePool,
    job_id: &str,
    expected_revision: u64,
) -> Result<ApplyOutcome, RepairError> {
    let report = read_report(store, job_id).await?;
    if report.blocked() {
        return Err(RepairError::Conflict(format!(
            "修复包有 {} 个错误，不能应用；请重新上传修正后的包",
            report.error_count()
        )));
    }
    let book_url = report.book_url.clone();
    let _guard = lock_book(&book_url).await;

    let Some(current) = store.open_book(&book_url).await? else {
        return Err(RepairError::NotFound("目标书目录不存在".into()));
    };
    if current.meta.revision != expected_revision {
        return Err(RepairError::Conflict(format!(
            "当前修订号是 {}，你确认的是 {}；请刷新后重新审核",
            current.meta.revision, expected_revision
        )));
    }
    if current.meta.revision != report.base_revision {
        return Err(RepairError::Conflict(
            "修复包基于旧修订号，请重新导出后修改".into(),
        ));
    }
    let job = job_dir(store, job_id);
    let staged = job.join("book");
    if !staged.is_dir() {
        return Err(RepairError::NotFound("修复包的 book/ 目录不存在".into()));
    }

    let new_rev = current.meta.revision.saturating_add(1);
    // 先在暂存区推进修订号；失败时图书馆里的书一个字节都没动。
    files::bump_opf_file(&staged, new_rev).await?;

    let (_tier, current_dir) = store
        .find(&book_url)
        .ok_or_else(|| RepairError::NotFound("目标书目录不存在".into()))?;
    let stamp = now_ms();
    let history_id = format!("{stamp}-{job_id}");
    let entry = history_dir(store, &report.book_id, &history_id);
    let backup = entry.join("book");
    tokio::fs::create_dir_all(&entry).await?;
    let mut meta = HistoryEntry {
        history_id: history_id.clone(),
        job_id: job_id.to_string(),
        book_url: book_url.clone(),
        title: report.title.clone(),
        applied_at: now_rfc3339(),
        base_revision: report.base_revision,
        applied_revision: new_rev,
        status: "prepared".into(),
        rolled_back_at: None,
        rollback_revision: None,
    };
    write_history_meta(&entry, &meta).await?;

    if let Err(e) = rename_retry(&current_dir, &backup).await {
        let _ = tokio::fs::remove_dir_all(&entry).await;
        return Err(RepairError::Io(e));
    }
    if let Err(e) = rename_retry(&staged, &current_dir).await {
        // 换入失败：立即把原书换回，保证图书馆可用。
        let _ = rename_retry(&backup, &current_dir).await;
        let _ = tokio::fs::remove_dir_all(&entry).await;
        return Err(RepairError::Io(e));
    }

    // 保留上传包与报告供事后审计；随后清掉暂存任务。
    let _ = tokio::fs::copy(job.join(PACKAGE_FILE), entry.join(PACKAGE_FILE)).await;
    let _ = tokio::fs::copy(job.join(REPORT_FILE), entry.join(REPORT_FILE)).await;
    let _ = tokio::fs::remove_dir_all(&job).await;

    meta.status = "applied".into();
    write_history_meta(&entry, &meta).await?;

    index::sync_book(store, &book_url).await;
    if let Err(e) = usage::refresh_rollup(pool, store, &book_url).await {
        tracing::warn!(book = %book_url, error = %e, "repair apply: usage refresh failed");
    }
    Ok(ApplyOutcome {
        revision: new_rev,
        changed_files: report.changes.len(),
    })
}

async fn write_history_meta(entry: &Path, meta: &HistoryEntry) -> Result<(), RepairError> {
    let raw = serde_json::to_vec_pretty(meta)
        .map_err(|e| internal(format!("序列化修复历史失败：{e}")))?;
    atomic_write(&entry.join("meta.json"), &raw).await?;
    Ok(())
}

pub async fn list_history(
    store: &Store,
    book_url: &str,
) -> Result<(u64, Vec<HistoryEntry>), RepairError> {
    let book_url = book_url.trim();
    let Some(current) = store.open_book(book_url).await? else {
        return Err(RepairError::NotFound("书目录不存在".into()));
    };
    let root = history_root(store, &Store::book_id(book_url));
    let mut entries = Vec::new();
    let Ok(mut rd) = tokio::fs::read_dir(&root).await else {
        return Ok((current.meta.revision, entries));
    };
    while let Ok(Some(item)) = rd.next_entry().await {
        if !item.file_type().await.map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let Ok(raw) = tokio::fs::read(item.path().join("meta.json")).await else {
            continue;
        };
        let Ok(meta) = serde_json::from_slice::<HistoryEntry>(&raw) else {
            continue;
        };
        if valid_history_id(&meta.history_id) {
            entries.push(meta);
        }
    }
    entries.sort_by(|a, b| b.history_id.cmp(&a.history_id));
    Ok((current.meta.revision, entries))
}

/// 回滚到某次应用前的备份。回滚本身也推进修订号，避免缓存继续命中旧内容。
pub async fn rollback(
    store: &Store,
    pool: &sqlx::SqlitePool,
    book_url: &str,
    history_id: &str,
    expected_revision: u64,
) -> Result<RollbackOutcome, RepairError> {
    if !valid_history_id(history_id) {
        return Err(bad("修复历史编号不合法"));
    }
    let book_url = book_url.trim();
    let _guard = lock_book(book_url).await;
    let Some(current) = store.open_book(book_url).await? else {
        return Err(RepairError::NotFound("书目录不存在".into()));
    };
    if current.meta.revision != expected_revision {
        return Err(RepairError::Conflict(format!(
            "当前修订号是 {}，你确认的是 {}；请刷新后重试",
            current.meta.revision, expected_revision
        )));
    }

    let book_id = Store::book_id(book_url);
    let entry = history_dir(store, &book_id, history_id);
    let meta_path = entry.join("meta.json");
    let raw = tokio::fs::read(&meta_path)
        .await
        .map_err(|_| RepairError::NotFound("修复历史不存在".into()))?;
    let mut meta: HistoryEntry =
        serde_json::from_slice(&raw).map_err(|e| internal(format!("读取修复历史失败：{e}")))?;
    if meta.book_url.trim() != book_url {
        return Err(bad("修复历史与当前书不匹配"));
    }
    if meta.status != "applied" {
        return Err(RepairError::Conflict(
            "这条修复历史已经回滚或尚未完成".into(),
        ));
    }
    let backup = entry.join("book");
    if !backup.is_dir() {
        return Err(RepairError::NotFound("修复备份不存在，无法回滚".into()));
    }

    let (_tier, current_dir) = store
        .find(book_url)
        .ok_or_else(|| RepairError::NotFound("书目录不存在".into()))?;
    let replaced = entry.join(format!("replaced-{}", now_ms()));
    rename_retry(&current_dir, &replaced).await?;
    if let Err(e) = rename_retry(&backup, &current_dir).await {
        let _ = rename_retry(&replaced, &current_dir).await;
        return Err(RepairError::Io(e));
    }

    let new_rev = current.meta.revision.saturating_add(1);
    if let Err(e) = files::bump_opf_file(&current_dir, new_rev).await {
        // 回滚后的目录无法推进修订号：换回回滚前状态，避免半成品。
        let _ = rename_retry(&current_dir, &backup).await;
        let _ = rename_retry(&replaced, &current_dir).await;
        return Err(e.into());
    }

    meta.status = "rolled_back".into();
    meta.rolled_back_at = Some(now_rfc3339());
    meta.rollback_revision = Some(new_rev);
    write_history_meta(&entry, &meta).await?;

    index::sync_book(store, book_url).await;
    if let Err(e) = usage::refresh_rollup(pool, store, book_url).await {
        tracing::warn!(book = %book_url, error = %e, "repair rollback: usage refresh failed");
    }
    Ok(RollbackOutcome { revision: new_rev })
}

/// Windows 上杀软/索引服务会短暂占用目录，rename 需要退避重试。
async fn rename_retry(from: &Path, to: &Path) -> io::Result<()> {
    let mut delay = Duration::from_millis(20);
    let mut last = None;
    for _ in 0..6 {
        match tokio::fs::rename(from, to).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_millis(500));
            }
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("rename failed")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "boranlib-repair-{tag}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn package_with_entry(root: &Path, name: &str) -> PathBuf {
        let package = root.join("package.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&package).unwrap());
        let manifest = serde_json::json!({
            "schema": SCHEMA,
            "book_url": "https://local.test/x",
            "book_id": Store::book_id("https://local.test/x"),
            "revision": 0,
            "title": "x",
            "kind": "text",
        });
        zip.start_file("repair.json", zip_opts("repair.json"))
            .unwrap();
        zip.write_all(manifest.to_string().as_bytes()).unwrap();
        zip.start_file(name, zip_opts(name)).unwrap();
        zip.write_all(b"<html/>").unwrap();
        zip.finish().unwrap();
        package
    }

    #[test]
    fn extract_rejects_path_traversal() {
        let root = temp_dir("traversal");
        let package = package_with_entry(&root, "book/../evil.xhtml");
        let err = extract_package(&package, &root.join("book")).unwrap_err();
        assert!(matches!(err, RepairError::BadRequest(_)), "{err}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn extract_rejects_unknown_root_entries() {
        let root = temp_dir("root-entry");
        let package = package_with_entry(&root, "notes.txt");
        let err = extract_package(&package, &root.join("book")).unwrap_err();
        assert!(matches!(err, RepairError::BadRequest(_)), "{err}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn scan_rejects_alternate_remote_attributes_and_encoded_javascript() {
        let root = temp_dir("active-content");
        fs::create_dir_all(root.join("OEBPS")).unwrap();
        fs::write(
            root.join("OEBPS/ch.xhtml"),
            r#"<html><body>
<link rel="stylesheet" href="https://evil.example/a.css"/>
<img srcset="https://evil.example/b.png 1x"/>
<video poster="https://evil.example/c.jpg"></video>
<div style="background-image:url(https://evil.example/d.png)">x</div>
<a href="java&#x73;cript:alert(1)">x</a>
<img src="https&#58;//evil.example/e.png"/>
</body></html>"#,
        )
        .unwrap();
        fs::write(
            root.join("OEBPS/ok.xhtml"),
            r#"<html><body><img src="Images/a.png"/><a href="../nav.xhtml#t">ok</a></body></html>"#,
        )
        .unwrap();

        let mut issues = Vec::new();
        scan_active_content(&root, &mut issues);
        let codes: HashSet<&str> = issues.iter().map(|i| i.code.as_str()).collect();
        assert!(codes.contains("external_resource"), "{issues:?}");
        assert!(codes.contains("active_javascript_url"), "{issues:?}");
        assert!(
            !issues
                .iter()
                .any(|i| i.path.as_deref() == Some("OEBPS/ok.xhtml")),
            "本地相对资源不应误报：{issues:?}"
        );
        let _ = fs::remove_dir_all(root);
    }
}
