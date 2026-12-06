//! 整机数据导出 / 导入（管理员）：把 `DATA_DIR` 里真正需要迁移的东西打成一个 zip。
//!
//! 包里只放**权威数据**：
//!
//! ```text
//! manifest.json                 格式/版本/统计
//! shared.db                     共享库（账号、书源、规则、搜索任务）
//! library.db                    馆藏状态/采购单/用量
//! users/<uid>.db                每个用户的书架、进度、设置、书签
//! library/collection/<id>/…     永久馆藏书目录（OPF / 正文 / 漫画页）
//! library/temp/<id>/…           临时缓存书目录
//! ```
//!
//! 不导出 `backups/`、`logs/`、`cache/`、`exports/`、`library/index.db` 与
//! 导入暂存区：前四个是运行产物，`index.db` 可从书目录重建，暂存区是半成品。
//!
//! ## 一致性
//!
//! 三个 SQLite 库都用 `VACUUM INTO` 生成独立快照，WAL 中未 checkpoint 的内容也会
//! 包含在快照里；书目录里的每个文件本来就是原子写，因此导出过程中即使有下载任务，
//! 最坏只是少一本正在写入的新书，不会出现半本损坏的书。
//!
//! ## 导入为什么需要重启
//!
//! 服务运行时 `shared.db` / `library.db` / `users/*.db` 都已有连接池，直接替换文件
//! 会让正在读写的连接指向旧 inode。导入只做**校验 + 暂存**，真正替换发生在下一次
//! 进程启动、打开任何数据库之前；旧数据会整体移动到 `backups/pre-restore-<时间>`，
//! 不放回滚补丁代码。

use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Connection, SqliteConnection};

use crate::config::Config;

pub const EXPORT_FORMAT: &str = "oread-data";
pub const EXPORT_VERSION: u32 = 1;
/// 导入暂存的人口。
pub const RESTORE_DIR: &str = ".restore";
/// 单次导入包上限（压缩后）。
pub const MAX_UPLOAD_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 80 * 1024 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 500_000;
/// 导出下载 token 的有效期；浏览器点下载到读完通常只需要几分钟。
const DOWNLOAD_TTL: Duration = Duration::from_secs(2 * 60 * 60);

#[derive(Debug)]
pub enum TransferError {
    BadRequest(String),
    Internal(String),
}

impl std::fmt::Display for TransferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TransferError::BadRequest(m) | TransferError::Internal(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for TransferError {}

fn bad(msg: impl Into<String>) -> TransferError {
    TransferError::BadRequest(msg.into())
}

fn internal(msg: impl Into<String>) -> TransferError {
    TransferError::Internal(msg.into())
}

fn io_err(what: &str, e: io::Error) -> TransferError {
    internal(format!("{what}失败：{e}"))
}

fn zip_err(e: zip::result::ZipError) -> TransferError {
    bad(format!("不是有效的 ZIP：{e}"))
}

pub fn data_dir(cfg: &Config) -> &Path {
    Path::new(&cfg.data_dir)
}

/// 16 字节随机 token 的十六进制（32 字符），用于上传暂存与下载地址。
pub fn new_token() -> Result<String, TransferError> {
    let mut buf = [0u8; 16];
    getrandom::getrandom(&mut buf).map_err(|e| internal(format!("生成随机 token 失败：{e}")))?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

fn valid_token(token: &str) -> bool {
    let token = token.trim();
    token.len() == 32 && token.chars().all(|c| c.is_ascii_hexdigit())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub version: u32,
    pub created_at: String,
    pub app_version: String,
    #[serde(default)]
    pub books: u64,
    #[serde(default)]
    pub users: u64,
    #[serde(default)]
    pub files: u64,
    #[serde(default)]
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportResult {
    pub token: String,
    pub file_name: String,
    pub bytes: u64,
    pub entries: u64,
    pub download_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingImport {
    pub token: String,
    pub original_name: String,
    pub created_at: String,
    pub books: u64,
    pub users: u64,
    pub files: u64,
    pub bytes: u64,
}

// ---------------------------------------------------------------------------
// 下载 token（短时、随机、只在内存里）
// ---------------------------------------------------------------------------

struct DownloadEntry {
    path: PathBuf,
    file_name: String,
    expires: Instant,
}

static DOWNLOADS: Lazy<Mutex<HashMap<String, DownloadEntry>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

fn register_download(token: &str, path: PathBuf, file_name: String) {
    let mut map = DOWNLOADS.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    map.retain(|_, v| v.expires > now && v.path.is_file());
    map.insert(
        token.to_string(),
        DownloadEntry {
            path,
            file_name,
            expires: now + DOWNLOAD_TTL,
        },
    );
}

/// 鉴权中间件用：不消费 token，只回答“这个下载地址现在是否有效”。
pub fn download_token_valid(token: &str) -> bool {
    let token = token.trim();
    if token.is_empty() {
        return false;
    }
    let mut map = DOWNLOADS.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    map.retain(|_, v| v.expires > now && v.path.is_file());
    map.contains_key(token)
}

/// 下载路由用：拿到文件路径与文件名。文件读完后由 HTTP 层删除。
pub fn download_target(token: &str) -> Option<(PathBuf, String)> {
    let mut map = DOWNLOADS.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    map.retain(|_, v| v.expires > now && v.path.is_file());
    map.get(token.trim())
        .map(|v| (v.path.clone(), v.file_name.clone()))
}

// ---------------------------------------------------------------------------
// 导出
// ---------------------------------------------------------------------------

/// 生成完整导出包，返回一次性下载 token。包写在 `DATA_DIR/exports/admin/` 下。
pub async fn create_export(cfg: &Config) -> Result<ExportResult, TransferError> {
    let root = data_dir(cfg).to_path_buf();
    let exports = root.join("exports").join("admin");
    tokio::fs::create_dir_all(&exports)
        .await
        .map_err(|e| io_err("创建导出目录", e))?;
    prune_export_files(&exports).await;

    let token = new_token()?;
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let file_name = format!("oread-data-{stamp}.zip");
    let out = exports.join(format!("{token}.zip"));
    let snapshot = root.join(RESTORE_DIR).join(format!("export-{token}"));

    // 先做库快照；任何一个核心库失败都直接放弃，避免导出“看起来完整”的坏包。
    tokio::fs::create_dir_all(&snapshot)
        .await
        .map_err(|e| io_err("创建导出暂存目录", e))?;
    let mut snaps: Vec<(String, PathBuf)> = Vec::new();
    let mut snap_err = None;
    for name in ["shared.db", "library.db"] {
        let src = root.join(name);
        if !src.is_file() {
            snap_err = Some(internal(format!("缺少 {name}，无法导出")));
            break;
        }
        let dst = snapshot.join(name);
        if let Err(e) = crate::db_guard::snapshot_db(&src, &dst).await {
            snap_err = Some(internal(format!("快照 {name} 失败：{e}")));
            break;
        }
        snaps.push((name.to_string(), dst));
    }
    if snap_err.is_none() {
        // 用户库是账号私有数据；空文件（历史遗留）跳过，单个库失败只告警。
        let users_src = root.join("users");
        if let Ok(mut rd) = tokio::fs::read_dir(&users_src).await {
            while let Ok(Some(ent)) = rd.next_entry().await {
                let path = ent.path();
                if path.extension().is_none_or(|e| e != "db") {
                    continue;
                }
                let Ok(meta) = ent.metadata().await else {
                    continue;
                };
                if meta.len() == 0 {
                    continue;
                }
                let name = format!("users/{}", ent.file_name().to_string_lossy());
                let dst = snapshot.join(&name);
                if let Some(parent) = dst.parent() {
                    let _ = tokio::fs::create_dir_all(parent).await;
                }
                match crate::db_guard::snapshot_db(&path, &dst).await {
                    Ok(()) => snaps.push((name, dst)),
                    Err(e) => {
                        tracing::warn!(path = %path.display(), error = %e, "导出跳过损坏的用户库")
                    }
                }
            }
        }
    }
    if let Some(err) = snap_err {
        let _ = tokio::fs::remove_dir_all(&snapshot).await;
        return Err(err);
    }

    let out_for_task = out.clone();
    let root_for_task = root.clone();
    let built =
        tokio::task::spawn_blocking(move || build_zip(&root_for_task, &snaps, &out_for_task))
            .await
            .map_err(|e| internal(format!("导出任务失败：{e}")))?;
    let _ = tokio::fs::remove_dir_all(&snapshot).await;
    let (_, entries) = built?;
    // 对外报“下载包大小”，与浏览器实际写入磁盘的字节一致；manifest 里的 bytes
    // 仍是解压后的数据量，供迁移后核对。
    let bytes = tokio::fs::metadata(&out)
        .await
        .map(|m| m.len())
        .map_err(|e| io_err("读取导出包大小", e))?;

    // 原子收尾：先写 .part，再 rename，下载端永远看不到半个包。
    register_download(&token, out.clone(), file_name.clone());
    Ok(ExportResult {
        download_url: format!(
            "/api/admin/data/export/download?token={}",
            url::form_urlencoded::byte_serialize(token.as_bytes()).collect::<String>()
        ),
        token,
        file_name,
        bytes,
        entries,
    })
}

fn build_zip(
    root: &Path,
    snaps: &[(String, PathBuf)],
    out: &Path,
) -> Result<(u64, u64), TransferError> {
    let part = out.with_extension("zip.part");
    let file = std::fs::File::create(&part).map_err(|e| io_err("创建导出文件", e))?;
    let mut zip = zip::ZipWriter::new(file);
    let mut files = 0u64;
    let mut bytes = 0u64;

    // 显式写目录条目：即使馆藏为空，导入端也能确认 `library/` 存在。
    for dir in ["library/", "library/collection/", "library/temp/"] {
        zip.add_directory(dir, zip_opts(dir))
            .map_err(|e| internal(format!("写入目录 {dir} 失败：{e}")))?;
    }

    for (name, path) in snaps {
        append_file(&mut zip, name, path, &mut files, &mut bytes)?;
    }

    let library = root.join("library");
    for tier in ["collection", "temp"] {
        let dir = library.join(tier);
        if dir.is_dir() {
            append_tree(&mut zip, &library, &dir, &mut files, &mut bytes)?;
        }
    }

    // manifest 最后写：此时文件数/字节数已经准确，导入端也不要求条目顺序。
    let manifest = Manifest {
        format: EXPORT_FORMAT.into(),
        version: EXPORT_VERSION,
        created_at: chrono::Utc::now().to_rfc3339(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        books: count_dirs(&library.join("collection")) + count_dirs(&library.join("temp")),
        users: snaps
            .iter()
            .filter(|(n, _)| n.starts_with("users/"))
            .count() as u64,
        files: files + 1,
        bytes,
    };
    let text = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| internal(format!("生成 manifest 失败：{e}")))?;
    add_bytes(&mut zip, "manifest.json", &text)?;
    files += 1;

    let mut writer = zip
        .finish()
        .map_err(|e| internal(format!("写入导出包失败：{e}")))?;
    writer.flush().map_err(|e| io_err("刷新导出包", e))?;
    drop(writer);
    std::fs::rename(&part, out).map_err(|e| io_err("完成导出包", e))?;
    Ok((bytes, files))
}

fn zip_opts(name: &str) -> zip::write::SimpleFileOptions {
    // 图片/视频已经压缩，deflate 只会浪费 OpenStick 的 CPU。
    const STORED_EXT: [&str; 10] = [
        "jpg", "jpeg", "png", "webp", "gif", "avif", "bmp", "mp3", "mp4", "cbz",
    ];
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
    zip::write::SimpleFileOptions::default()
        .compression_method(method)
        .unix_permissions(0o644)
        .large_file(true)
}

fn add_bytes(
    zip: &mut zip::ZipWriter<std::fs::File>,
    name: &str,
    data: &[u8],
) -> Result<(), TransferError> {
    zip.start_file(name, zip_opts(name))
        .map_err(|e| internal(format!("写入 {name} 失败：{e}")))?;
    zip.write_all(data)
        .map_err(|e| internal(format!("写入 {name} 失败：{e}")))
}

fn append_file(
    zip: &mut zip::ZipWriter<std::fs::File>,
    name: &str,
    path: &Path,
    files: &mut u64,
    bytes: &mut u64,
) -> Result<(), TransferError> {
    let mut input =
        std::fs::File::open(path).map_err(|e| io_err(&format!("打开 {}", path.display()), e))?;
    let len = input
        .metadata()
        .map_err(|e| io_err(&format!("读取 {}", path.display()), e))?
        .len();
    zip.start_file(name, zip_opts(name))
        .map_err(|e| internal(format!("写入 {name} 失败：{e}")))?;
    io::copy(&mut input, zip).map_err(|e| io_err(&format!("打包 {name}"), e))?;
    *files += 1;
    *bytes += len;
    Ok(())
}

fn append_tree(
    zip: &mut zip::ZipWriter<std::fs::File>,
    base: &Path,
    dir: &Path,
    files: &mut u64,
    bytes: &mut u64,
) -> Result<(), TransferError> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let rd = match std::fs::read_dir(&cur) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_err(&format!("读取目录 {}", cur.display()), e)),
        };
        for ent in rd.flatten() {
            let name = ent.file_name();
            let name = name.to_string_lossy();
            // 内部标记（`.oread-promote` 等）不进导出包。
            if name.starts_with('.') {
                continue;
            }
            let path = ent.path();
            let Ok(ft) = ent.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let Ok(rel) = path.strip_prefix(base) else {
                    continue;
                };
                let Some(rel) = zip_name(rel) else {
                    continue;
                };
                // 书目录里偶尔会有导出中途留下的临时文件；跳过即可，不阻断整包。
                match append_file(zip, &format!("library/{rel}"), &path, files, bytes) {
                    Ok(()) => {}
                    Err(TransferError::Internal(m)) if m.contains("打开") => {
                        tracing::warn!(path = %path.display(), "导出跳过无法读取的文件");
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(())
}

fn zip_name(path: &Path) -> Option<String> {
    let parts: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

async fn prune_export_files(dir: &Path) {
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else {
        return;
    };
    let cutoff = std::time::SystemTime::now() - Duration::from_secs(6 * 60 * 60);
    while let Ok(Some(ent)) = rd.next_entry().await {
        let path = ent.path();
        let Ok(meta) = ent.metadata().await else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if meta.modified().map(|m| m < cutoff).unwrap_or(false) {
            let _ = tokio::fs::remove_file(&path).await;
        }
    }
}

// ---------------------------------------------------------------------------
// 导入：暂存与校验
// ---------------------------------------------------------------------------

fn restore_root(cfg: &Config) -> PathBuf {
    data_dir(cfg).join(RESTORE_DIR)
}

fn pending_path(cfg: &Config) -> PathBuf {
    restore_root(cfg).join("pending.json")
}

pub async fn pending_import(cfg: &Config) -> Option<PendingImport> {
    let text = tokio::fs::read_to_string(pending_path(cfg)).await.ok()?;
    serde_json::from_str(&text).ok()
}

pub async fn cancel_import(cfg: &Config) -> Result<bool, TransferError> {
    let path = pending_path(cfg);
    let Ok(text) = tokio::fs::read_to_string(&path).await else {
        return Ok(false);
    };
    if let Ok(info) = serde_json::from_str::<PendingImport>(&text) {
        if valid_token(&info.token) {
            let _ = tokio::fs::remove_dir_all(restore_root(cfg).join(&info.token)).await;
        }
    }
    let _ = tokio::fs::remove_file(&path).await;
    Ok(true)
}

/// 把上传的 zip 解压到 `.restore/<token>/data` 并校验，成功后写 pending 标记。
pub async fn stage_import(
    cfg: &Config,
    token: &str,
    zip_path: PathBuf,
    original_name: &str,
) -> Result<PendingImport, TransferError> {
    if !valid_token(token) {
        return Err(bad("无效的导入 token"));
    }
    let root = restore_root(cfg);
    let stage = root.join(token);
    let data = stage.join("data");
    let _ = tokio::fs::remove_dir_all(&stage).await;
    tokio::fs::create_dir_all(&data)
        .await
        .map_err(|e| io_err("创建导入暂存目录", e))?;

    let data_for_task = data.clone();
    let zip_for_task = zip_path.clone();
    let free = cfg_free_bytes(cfg);
    let extracted =
        tokio::task::spawn_blocking(move || extract_zip(&zip_for_task, &data_for_task, free))
            .await
            .map_err(|e| internal(format!("解压任务失败：{e}")))?;
    let upload_bytes = tokio::fs::metadata(&zip_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let _ = tokio::fs::remove_file(&zip_path).await;

    let summary = match extracted {
        Ok(v) => v,
        Err(e) => {
            let _ = tokio::fs::remove_dir_all(&stage).await;
            return Err(e);
        }
    };
    if let Err(e) = verify_db(&data.join("shared.db"), &["_sqlx_migrations", "users"]).await {
        let _ = tokio::fs::remove_dir_all(&stage).await;
        return Err(e);
    }
    // 目录以书目录（OPF / oread.json）为权威，`library.db` 只要求书目表；
    // 旧备份即使带已删除的表也能正常导入（多余表不报错）。
    if let Err(e) = verify_db(&data.join("library.db"), &["library_books"]).await {
        let _ = tokio::fs::remove_dir_all(&stage).await;
        return Err(e);
    }

    let info = PendingImport {
        token: token.to_string(),
        original_name: original_name.to_string(),
        created_at: chrono::Utc::now().to_rfc3339(),
        books: summary.books,
        users: summary.users,
        files: summary.files,
        // 上传包的实际大小，和导出接口返回的口径一致。
        bytes: if upload_bytes == 0 {
            summary.bytes
        } else {
            upload_bytes
        },
    };
    // 原子写 pending.json：先临时文件再 rename，避免断电留下半个标记。
    let marker = pending_path(cfg);
    let tmp = root.join("pending.json.part");
    let text =
        serde_json::to_vec_pretty(&info).map_err(|e| internal(format!("写入导入标记失败：{e}")))?;
    tokio::fs::write(&tmp, text)
        .await
        .map_err(|e| io_err("写入导入标记", e))?;
    tokio::fs::rename(&tmp, &marker)
        .await
        .map_err(|e| io_err("提交导入标记", e))?;

    // 旧的暂存目录不再需要（标记只能指向一个包）。
    prune_restore_stages(cfg, token).await;
    Ok(info)
}

fn cfg_free_bytes(cfg: &Config) -> Option<u64> {
    crate::library::free_bytes(data_dir(cfg))
}

#[derive(Debug)]
struct ExtractSummary {
    books: u64,
    users: u64,
    files: u64,
    bytes: u64,
}

#[derive(Deserialize)]
struct ManifestProbe {
    format: String,
    version: u32,
}

fn extract_zip(
    zip_path: &Path,
    dest: &Path,
    free_bytes: Option<u64>,
) -> Result<ExtractSummary, TransferError> {
    let file = std::fs::File::open(zip_path).map_err(|e| io_err("打开导入包", e))?;
    let mut archive = zip::ZipArchive::new(file).map_err(zip_err)?;
    if archive.len() > MAX_ENTRIES {
        return Err(bad(format!("导入包条目过多（{}）", archive.len())));
    }
    if let Some(free) = free_bytes {
        if free < 256 * 1024 * 1024 {
            return Err(bad("磁盘剩余空间不足 256 MiB，无法导入"));
        }
    }

    let mut total = 0u64;
    let mut files = 0u64;
    let mut manifest_ok = false;
    let mut has_shared = false;
    let mut has_library_db = false;
    let mut seen: HashSet<String> = HashSet::new();

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(zip_err)?;
        let raw_name = entry.name().map_err(zip_err)?.into_owned();
        let Some(name) = clean_zip_name(&raw_name) else {
            return Err(bad(format!("导入包含不安全路径：{raw_name}")));
        };
        // 同名条目会让“写入哪个版本”变得不可预测，直接拒绝。
        if !seen.insert(name.clone()) {
            return Err(bad(format!("导入包含重复条目：{name}")));
        }
        if let Some(mode) = entry.unix_mode() {
            if mode & 0o170000 == 0o120000 {
                return Err(bad(format!("导入包含符号链接：{raw_name}")));
            }
        }
        if !allowed_entry(&name) {
            return Err(bad(format!("导入包含未知条目：{name}")));
        }
        if entry.is_dir() {
            if name == "users" || name == "library" || name.starts_with("library/") {
                std::fs::create_dir_all(dest.join(&name))
                    .map_err(|e| io_err(&format!("创建目录 {}", name), e))?;
            }
            continue;
        }
        let size = entry.size();
        if size > MAX_ENTRY_BYTES {
            return Err(bad(format!("条目过大：{name}")));
        }
        total = total.saturating_add(size);
        if total > MAX_TOTAL_BYTES {
            return Err(bad("导入包解压后超过 80 GiB 上限"));
        }
        if let Some(free) = free_bytes {
            // 留 512 MiB 给数据库 WAL 与日志；声明的总量只是下界。
            if total > free.saturating_sub(512 * 1024 * 1024) {
                return Err(bad("磁盘剩余空间不足，导入包解压后会写满磁盘"));
            }
        }

        if name == "manifest.json" {
            let mut text = String::new();
            entry
                .read_to_string(&mut text)
                .map_err(|e| io_err("读取 manifest", e))?;
            let probe: ManifestProbe = serde_json::from_str(&text)
                .map_err(|e| bad(format!("manifest.json 不良构：{e}")))?;
            if probe.format != EXPORT_FORMAT {
                return Err(bad("不是 OREAD 数据导出包"));
            }
            if probe.version > EXPORT_VERSION {
                return Err(bad(format!(
                    "导入包版本 {} 高于当前服务（{}），请先升级服务端",
                    probe.version, EXPORT_VERSION
                )));
            }
            manifest_ok = true;
            continue;
        }

        let out = dest.join(&name);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| io_err(&format!("创建目录 {}", parent.display()), e))?;
        }
        let mut dst = std::fs::File::create(&out)
            .map_err(|e| io_err(&format!("创建 {}", out.display()), e))?;
        // 头部声明多少就只读多少，避免伪造 header 的压缩炸弹。
        let mut limited = entry.by_ref().take(size);
        io::copy(&mut limited, &mut dst).map_err(|e| io_err(&format!("解压 {name}"), e))?;
        dst.flush()
            .map_err(|e| io_err(&format!("写入 {name}"), e))?;
        drop(dst);

        match name.as_str() {
            "shared.db" => has_shared = true,
            "library.db" => has_library_db = true,
            _ => {}
        }
        files += 1;
    }

    if !manifest_ok {
        return Err(bad("导入包缺少 manifest.json"));
    }
    // 空图书馆也是合法状态：只要求两个核心库，`library/` 允许完全不存在。
    if !has_shared || !has_library_db {
        return Err(bad("导入包不完整：需要 shared.db 与 library.db"));
    }

    let books = count_dirs(&dest.join("library").join("collection"))
        + count_dirs(&dest.join("library").join("temp"));
    let users = count_files(&dest.join("users"));
    Ok(ExtractSummary {
        books,
        users,
        files,
        bytes: total,
    })
}

fn clean_zip_name(name: &str) -> Option<String> {
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains('\0') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in name.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return None;
        }
        parts.push(part);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn allowed_entry(name: &str) -> bool {
    if name.starts_with("users/") {
        return name.ends_with(".db") && name.len() > "users/".len() + 3;
    }
    name == "manifest.json"
        || name == "shared.db"
        || name == "library.db"
        || name == "users"
        || name == "library"
        || name.starts_with("library/collection/")
        || name.starts_with("library/temp/")
        || name == "library/collection"
        || name == "library/temp"
}

async fn verify_db(path: &Path, required: &[&str]) -> Result<(), TransferError> {
    let opts = SqliteConnectOptions::new().filename(path).read_only(true);
    let mut conn = SqliteConnection::connect_with(&opts)
        .await
        .map_err(|e| bad(format!("打开导入的 {} 失败：{e}", path.display())))?;
    for table in required {
        let sql =
            format!("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='{table}'");
        let found: i64 = sqlx::query_scalar(&sql)
            .fetch_one(&mut conn)
            .await
            .map_err(|e| bad(format!("检查 {} 表失败：{e}", path.display())))?;
        if found == 0 {
            return Err(bad(format!(
                "导入的 {} 缺少表 {table}，不是完整的 OREAD 数据库",
                path.display()
            )));
        }
    }
    let _ = conn.close().await;
    Ok(())
}

fn count_dirs(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter(|e| e.path().is_dir()).count() as u64)
        .unwrap_or(0)
}

fn count_files(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter(|e| e.path().is_file()).count() as u64)
        .unwrap_or(0)
}

async fn prune_restore_stages(cfg: &Config, keep: &str) {
    let root = restore_root(cfg);
    let Ok(mut rd) = tokio::fs::read_dir(&root).await else {
        return;
    };
    while let Ok(Some(ent)) = rd.next_entry().await {
        let name = ent.file_name().to_string_lossy().to_string();
        if name == keep || !valid_token(&name) {
            continue;
        }
        let path = ent.path();
        if let Ok(meta) = ent.metadata().await {
            if meta.is_dir() {
                let _ = tokio::fs::remove_dir_all(&path).await;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 启动时应用暂存包
// ---------------------------------------------------------------------------

/// 预检失败（标记损坏、暂存目录丢失等）时不替换任何数据，把标记改名留存后继续启动，
/// 避免 systemd 重启时反复失败。只有真正开始移动文件后出错才回滚并中止启动。
async fn abandon_pending(cfg: &Config, reason: &str) -> anyhow::Result<bool> {
    let marker = pending_path(cfg);
    let stamp = crate::db_guard::utc_stamp();
    let dest = marker.with_file_name(format!("pending.failed-{stamp}.json"));
    tracing::error!(
        reason,
        from = %marker.display(),
        to = %dest.display(),
        "导入包预检失败，保留现有数据并跳过本次导入"
    );
    tokio::fs::rename(&marker, &dest)
        .await
        .map_err(|e| anyhow::anyhow!("导入包预检失败（{reason}），且无法移走标记：{e}"))?;
    Ok(false)
}

/// 在打开任何数据库之前调用：若有暂存的导入包，先把当前数据整体移到备份目录，
/// 再把新数据搬到 `DATA_DIR`。返回是否真的替换过。
pub async fn apply_pending_import(cfg: &Config) -> anyhow::Result<bool> {
    let marker = pending_path(cfg);
    if !marker.is_file() {
        return Ok(false);
    }
    let text = match tokio::fs::read_to_string(&marker).await {
        Ok(text) => text,
        Err(e) => return abandon_pending(cfg, &format!("读取导入标记失败：{e}")).await,
    };
    let info: PendingImport = match serde_json::from_str(&text) {
        Ok(info) => info,
        Err(e) => return abandon_pending(cfg, &format!("导入标记损坏：{e}")).await,
    };
    if !valid_token(&info.token) {
        return abandon_pending(cfg, "导入标记里的 token 无效").await;
    }
    let stage_root = restore_root(cfg);
    let staged = stage_root.join(&info.token).join("data");
    if !staged.is_dir() {
        return abandon_pending(cfg, &format!("导入包暂存目录已丢失：{}", staged.display())).await;
    }

    let root = data_dir(cfg).to_path_buf();
    let stamp = crate::db_guard::utc_stamp();
    let backup = crate::db_guard::backup_root(cfg).join(format!("pre-restore-{stamp}"));
    std::fs::create_dir_all(&backup)?;

    // 先移动当前数据；失败时把已移动的再搬回来。
    let mut old_moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let current = [
        "shared.db",
        "shared.db-wal",
        "shared.db-shm",
        "library.db",
        "library.db-wal",
        "library.db-shm",
        "users",
        "library",
    ];
    for name in current {
        let src = root.join(name);
        if !src.exists() {
            continue;
        }
        let dst = backup.join(name);
        if let Err(e) = std::fs::rename(&src, &dst) {
            rollback(&old_moved);
            anyhow::bail!("移动旧数据 {name} 到备份失败：{e}");
        }
        old_moved.push((src, dst));
    }

    let mut new_moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for name in ["shared.db", "library.db", "users", "library"] {
        let src = staged.join(name);
        if !src.exists() {
            continue;
        }
        let dst = root.join(name);
        if let Err(e) = std::fs::rename(&src, &dst) {
            rollback(&new_moved);
            rollback(&old_moved);
            anyhow::bail!("搬运导入数据 {name} 失败：{e}");
        }
        new_moved.push((src, dst));
    }

    // 用户目录允许为空；没有 users/ 时建出来，后续登录仍可正常建库。
    let _ = std::fs::create_dir_all(root.join("users"));

    let _ = std::fs::remove_dir_all(stage_root.join(&info.token));
    let _ = std::fs::remove_file(&marker);
    crate::db_guard::clear_startup_failure(cfg);
    tracing::warn!(
        backup = %backup.display(),
        books = info.books,
        users = info.users,
        "已应用数据导入包，旧数据保留在备份目录"
    );
    Ok(true)
}

fn rollback(moved: &[(PathBuf, PathBuf)]) {
    for (from, to) in moved.iter().rev() {
        if to.exists() {
            let _ = std::fs::rename(to, from);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "oread-transfer-{tag}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        for (name, data) in entries {
            zip.start_file(*name, zip_opts(name)).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    const MANIFEST: &[u8] =
        br#"{"format":"oread-data","version":1,"created_at":"","app_version":"test"}"#;

    #[test]
    fn rejects_zip_path_traversal() {
        for bad in [
            "../evil",
            "/absolute",
            "library/collection/../../evil",
            "users/C:/x.db",
            "library\\collection\\x",
        ] {
            assert!(clean_zip_name(bad).is_none(), "{bad} 应被拒绝");
        }
        assert_eq!(
            clean_zip_name("library/collection/abc/content.opf").as_deref(),
            Some("library/collection/abc/content.opf")
        );
    }

    #[test]
    fn extracts_full_export_layout() {
        let root = temp_dir("extract");
        let zip_path = root.join("data.zip");
        write_zip(
            &zip_path,
            &[
                ("manifest.json", MANIFEST),
                ("shared.db", b"shared"),
                ("library.db", b"library"),
                ("users/1.db", b"user"),
                ("library/collection/a/content.opf", b"opf"),
                ("library/temp/b/0001-001.jpg", b"jpg"),
            ],
        );
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let summary = extract_zip(&zip_path, &dest, None).unwrap();
        assert_eq!(summary.books, 2);
        assert_eq!(summary.users, 1);
        assert!(dest.join("users/1.db").is_file());
        assert!(dest.join("library/collection/a/content.opf").is_file());
        assert!(dest.join("library/temp/b/0001-001.jpg").is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_unknown_or_incomplete_packages() {
        let root = temp_dir("reject");
        let zip_path = root.join("data.zip");
        write_zip(
            &zip_path,
            &[
                ("manifest.json", MANIFEST),
                ("shared.db", b"shared"),
                ("library.db", b"library"),
                ("library/collection/a/x", b"x"),
                ("backups/old.db", b"no"),
            ],
        );
        let dest = root.join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let err = extract_zip(&zip_path, &dest, None).unwrap_err();
        assert!(err.to_string().contains("未知条目"), "{err}");
        std::fs::remove_dir_all(root).unwrap();
    }
}
