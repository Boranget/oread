//! 漫画目录：**解压后的 CBZ + 一份 `oread.json` 目录边车**。
//!
//! 漫画本身保持 CBZ 的扁平布局（`0001-001.jpg`、`0001-002.jpg` …），这样
//! 「导出 = 原样打包」。但 CBZ 标准没有章节标题、章节 URL 与卷标记，因此我们在
//! 书根目录额外写一份 `oread.json`，只保存**目录语义**，不复制任何图片字节。
//!
//! `oread.json` 缺失时（例如早期迁移的目录、或用户手工放进来的 CBZ），按文件名
//! 前缀 `NNNN-MMM.ext` 反推章节，保证目录仍然可读；`ComicInfo.xml` 继续作为
//! 标准元数据文件存在，二者不互相替代。

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{atomic_write, safe_join};

/// 目录边车文件名。
pub const META_FILE: &str = "oread.json";
/// 标准漫画元数据文件。
pub const COMIC_INFO_FILE: &str = "ComicInfo.xml";

/// 本地图片 URL 的 scheme。图片代理见到它就直接读书目录，不发起任何网络请求。
pub const LOCAL_IMAGE_SCHEME: &str = "oread-img://";

/// 独立封面页的文件名前缀：`0000-001.jpg`。
///
/// 书源封面不是正文页，但 CBZ 阅读器会把目录里的图片全部按文件名顺序展示；
/// 用 `0000-` 前缀可以保证它排在 `0001-...` 之前，同时不占用任何章节序号。
pub const COVER_PREFIX: &str = "0000-";

/// 是否是独立封面页（不是章节页）。
pub fn is_standalone_cover(href: &str) -> bool {
    Path::new(href)
        .file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.starts_with(COVER_PREFIX))
        .unwrap_or(false)
}

/// 漫画书目录的语义投影（`oread.json`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComicMeta {
    #[serde(default = "meta_version")]
    pub version: u32,
    #[serde(default)]
    pub book_url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
    #[serde(default)]
    pub pubdate: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub subjects: Vec<String>,
    #[serde(default)]
    pub series: Option<String>,
    #[serde(default)]
    pub series_index: Option<f64>,
    #[serde(default)]
    pub isbn: Option<String>,
    /// 封面页在书目录里的相对路径（`0001-001.jpg`）。缺省时阅读器/书卡按第一页。
    #[serde(default)]
    pub cover: Option<String>,
    /// 与文字书 OPF 的 `oread:revision` 同义：保存时递增，索引可据此判脏。
    #[serde(default)]
    pub revision: u64,
    /// 秒级 UTC 时间戳（与 OPF 的 `dcterms:modified` 同格式）。
    #[serde(default)]
    pub modified: String,
    #[serde(default)]
    pub chapters: Vec<ComicChapter>,
}

/// 漫画的一章。`id` 与文件名序号无关，只用于稳定引用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComicChapter {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// 书源章节 URL；本地新建/无源章节为空。
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub is_volume: bool,
    #[serde(default)]
    pub pages: Vec<ComicPage>,
}

/// 漫画的一页。`href` 相对书根目录（CBZ 扁平布局）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComicPage {
    pub href: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub bytes: Option<u64>,
    /// 原始图片 URL，仅用于后续补图/换源排查，不影响阅读。
    #[serde(default)]
    pub source_url: Option<String>,
}

impl ComicMeta {
    pub fn new(book_url: &str, title: &str) -> Self {
        Self {
            version: meta_version(),
            book_url: book_url.to_string(),
            title: title.to_string(),
            author: None,
            language: None,
            publisher: None,
            pubdate: None,
            description: None,
            subjects: Vec::new(),
            series: None,
            series_index: None,
            isbn: None,
            cover: None,
            revision: 0,
            modified: super::opf::now_modified(),
            chapters: Vec::new(),
        }
    }

    /// 保存前推进修订号与修改时间。
    pub fn bump(&mut self) {
        self.revision = self.revision.saturating_add(1);
        self.modified = super::opf::now_modified();
    }

    pub fn chapter_by_url(&self, url: &str) -> Option<&ComicChapter> {
        let url = url.trim();
        self.chapters
            .iter()
            .find(|c| c.url.as_deref().map(str::trim) == Some(url))
    }

    pub fn chapter_by_id(&self, id: &str) -> Option<&ComicChapter> {
        self.chapters.iter().find(|c| c.id == id)
    }
}

fn meta_version() -> u32 {
    1
}

/// 目录是否是漫画书：有标准 ComicInfo.xml 或我们的边车即可。
pub fn is_comic_dir(dir: &Path) -> bool {
    dir.join(COMIC_INFO_FILE).is_file() || dir.join(META_FILE).is_file()
}

/// 写出 `oread.json`。调用方负责先 [`ComicMeta::bump`]。
pub async fn write_meta(dir: &Path, meta: &ComicMeta) -> io::Result<()> {
    let text = serde_json::to_string_pretty(meta)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    atomic_write(&dir.join(META_FILE), text.as_bytes()).await
}

/// 图片 MIME → 文件扩展名；未知按 jpg 处理（与迁移口径一致）。
pub fn ext_for_mime(mime: &str) -> &'static str {
    let m = mime.to_ascii_lowercase();
    if m.contains("png") {
        "png"
    } else if m.contains("webp") {
        "webp"
    } else if m.contains("gif") {
        "gif"
    } else if m.contains("avif") {
        "avif"
    } else {
        "jpg"
    }
}

/// 整数时去掉 `.0`，漫画标准里 `Number` 是字符串，避免写成 `2.0`。
fn number_text(v: f64) -> String {
    if v.fract().abs() < f64::EPSILON {
        format!("{}", v as i64)
    } else {
        let mut s = format!("{v:.3}");
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
        s
    }
}

/// 生成标准 `ComicInfo.xml`。
///
/// 采用 ComicInfo 行业标准字段：`Title` / `Series` / `Number` / `Writer` / `Genre` /
/// `ISBN` / `Summary` / `Publisher` / `LanguageISO` / `Year-Month-Day` / `PageCount`，
/// 并给每一页写 `Pages/Page`（封面标 `FrontCover`，其余标 `Story`），尽量让外部阅读器
/// 拿到完整页表；不支持的字段不凭空编造。
pub fn to_comic_info(meta: &ComicMeta) -> String {
    use std::fmt::Write as _;
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <ComicInfo xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\">\n",
    );
    let mut field = |name: &str, value: Option<&str>| {
        if let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) {
            let _ = writeln!(
                s,
                "  <{name}>{}</{name}>",
                boranlib_ebook::xml::xml_escape(v)
            );
        }
    };
    field("Title", Some(meta.title.as_str()));
    field("Writer", meta.author.as_deref());
    field("Series", meta.series.as_deref());
    if let Some(index) = meta.series_index.filter(|v| v.is_finite() && *v >= 0.0) {
        field("Number", Some(&number_text(index)));
    }
    if !meta.subjects.is_empty() {
        let genre = meta
            .subjects
            .iter()
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        field("Genre", Some(&genre));
    }
    field("ISBN", meta.isbn.as_deref());
    field("Summary", meta.description.as_deref());
    field("Publisher", meta.publisher.as_deref());
    field("LanguageISO", meta.language.as_deref());
    if let Some(pubdate) = meta.pubdate.as_deref().map(str::trim) {
        let mut parts = pubdate.split('-');
        if let Some(year) = parts.next().filter(|v| !v.is_empty()) {
            field("Year", Some(year));
            if let Some(month) = parts.next().filter(|v| !v.is_empty()) {
                field("Month", Some(month));
                if let Some(day) = parts.next().filter(|v| !v.is_empty()) {
                    field("Day", Some(day));
                }
            }
        }
    }
    let pages: Vec<&ComicPage> = meta.chapters.iter().flat_map(|c| c.pages.iter()).collect();
    let cover = meta
        .cover
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty());
    // 封面可以是章节里的一页，也可以是根目录下的独立封面页（`0000-001.jpg`）。
    // 后者不在章节页表里，导出时必须补成第 0 页，否则标准阅读器找不到封面。
    let standalone = cover
        .filter(|cover| !pages.iter().any(|page| page.href == *cover))
        .map(str::to_string);
    let offset = usize::from(standalone.is_some());
    let cover_index = cover
        .and_then(|cover| pages.iter().position(|page| page.href == cover))
        .map(|index| index + offset);
    let total = pages.len() + offset;
    let _ = writeln!(s, "  <PageCount>{total}</PageCount>");
    if total > 0 {
        s.push_str("  <Pages>\n");
        if standalone.is_some() {
            s.push_str("    <Page Image=\"0\" Type=\"FrontCover\"/>\n");
        }
        for (index, page) in pages.iter().enumerate() {
            let index = index + offset;
            let kind = if cover_index == Some(index) {
                "FrontCover"
            } else {
                "Story"
            };
            let _ = write!(s, "    <Page Image=\"{index}\" Type=\"{kind}\"");
            if let Some(w) = page.width.filter(|v| *v > 0) {
                let _ = write!(s, " ImageWidth=\"{w}\"");
            }
            if let Some(h) = page.height.filter(|v| *v > 0) {
                let _ = write!(s, " ImageHeight=\"{h}\"");
            }
            if let Some(bytes) = page.bytes.filter(|v| *v > 0) {
                let _ = write!(s, " ImageSize=\"{bytes}\"");
            }
            s.push_str("/>\n");
        }
        s.push_str("  </Pages>\n");
    }
    s.push_str("</ComicInfo>\n");
    s
}

/// 写出 `ComicInfo.xml`。标准阅读器只看这个文件，因此每次目录/页表变化都刷新。
pub async fn write_comic_info(dir: &Path, meta: &ComicMeta) -> io::Result<()> {
    atomic_write(&dir.join(COMIC_INFO_FILE), to_comic_info(meta).as_bytes()).await
}

/// 读 `oread.json`；不存在时按 CBZ 文件名与 ComicInfo.xml 反推一份。
pub async fn read_meta(dir: &Path, book_url_hint: &str) -> io::Result<ComicMeta> {
    match tokio::fs::read_to_string(dir.join(META_FILE)).await {
        Ok(text) => {
            let mut meta =
                parse_meta(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            if meta.book_url.trim().is_empty() {
                meta.book_url = book_url_hint.trim().to_string();
            }
            if meta.title.trim().is_empty() {
                meta.title = book_url_hint.trim().to_string();
            }
            Ok(meta)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => synth_meta(dir, book_url_hint).await,
        Err(e) => Err(e),
    }
}

pub fn parse_meta(text: &str) -> Result<ComicMeta, String> {
    serde_json::from_str(text).map_err(|e| format!("oread.json 不良构: {e}"))
}

/// 没有边车时，从 ComicInfo.xml 与文件名反推。
async fn synth_meta(dir: &Path, book_url: &str) -> io::Result<ComicMeta> {
    let info = read_comic_info(dir).await;
    let title = info
        .title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| book_url.to_string());
    let mut meta = ComicMeta::new(book_url, &title);
    meta.author = info.writer;
    meta.series = info.series;
    meta.series_index = info.series_index;
    meta.description = info.summary;
    meta.language = info.language;
    meta.publisher = info.publisher;
    meta.pubdate = info.pubdate;
    meta.subjects = info.subjects;
    meta.isbn = info.isbn;

    let mut files = list_image_files(dir).await?;
    files.sort();
    // 独立封面页 `0000-*` 不属于任何章节：否则会被反推成「第 0 章」，
    // 阅读时多出一章只有封面的内容。
    let standalone_cover = files.iter().find(|file| is_standalone_cover(file)).cloned();
    files.retain(|file| !is_standalone_cover(file));
    if files.is_empty() {
        meta.cover = standalone_cover;
        return Ok(meta);
    }

    // 标准命名 `0001-001.jpg`：前 4 位是章节序号。没有这个形状时整本算一章。
    let grouped = files.iter().any(|f| chapter_key(f).is_some());
    if grouped {
        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for file in files {
            let key = chapter_key(&file).unwrap_or_else(|| "0001".to_string());
            groups.entry(key).or_default().push(file);
        }
        for (key, pages) in groups {
            let n: u32 = key.parse().unwrap_or(1);
            meta.chapters.push(ComicChapter {
                id: format!("ch-{n:04}"),
                title: format!("第 {n} 章"),
                url: None,
                is_volume: false,
                pages: pages.into_iter().map(page_of).collect(),
            });
        }
    } else {
        meta.chapters.push(ComicChapter {
            id: "ch-0001".into(),
            title: "第 1 章".into(),
            url: None,
            is_volume: false,
            pages: files.into_iter().map(page_of).collect(),
        });
    }
    // 与导入路径保持一致：独立封面页优先，其次 ComicInfo 指定的 FrontCover，
    // 最后回退到第一页。独立封面占第 0 页，映射 FrontCover 时要减去这个偏移。
    let offset = usize::from(standalone_cover.is_some());
    meta.cover = standalone_cover
        .or_else(|| {
            info.front_cover.and_then(|idx| {
                idx.checked_sub(offset).and_then(|idx| {
                    meta.chapters
                        .iter()
                        .flat_map(|c| c.pages.iter())
                        .nth(idx)
                        .map(|p| p.href.clone())
                })
            })
        })
        .or_else(|| {
            meta.chapters
                .iter()
                .find_map(|c| c.pages.first().map(|p| p.href.clone()))
        });
    Ok(meta)
}

fn chapter_key(file: &str) -> Option<String> {
    let stem = Path::new(file).file_stem()?.to_str()?;
    let (head, tail) = stem.split_once('-')?;
    // 迁移命名固定 `{章:04}-{页:03}`；超过 9999 章时前缀会自然变长，这里放宽到 6 位。
    if (4..=6).contains(&head.len()) && head.chars().all(|c| c.is_ascii_digit()) && !tail.is_empty()
    {
        Some(head.to_string())
    } else {
        None
    }
}

fn page_of(href: String) -> ComicPage {
    ComicPage {
        mime: page_mime(&href).to_string(),
        href,
        width: None,
        height: None,
        bytes: None,
        source_url: None,
    }
}

async fn list_image_files(dir: &Path) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut rd = tokio::fs::read_dir(dir).await?;
    while let Some(entry) = rd.next_entry().await? {
        if !entry.file_type().await?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if page_mime(&name) != "application/octet-stream" {
            out.push(name);
        }
    }
    Ok(out)
}

#[derive(Default)]
pub(super) struct ComicInfo {
    pub(super) title: Option<String>,
    pub(super) writer: Option<String>,
    pub(super) series: Option<String>,
    pub(super) series_index: Option<f64>,
    pub(super) summary: Option<String>,
    pub(super) language: Option<String>,
    pub(super) publisher: Option<String>,
    pub(super) pubdate: Option<String>,
    pub(super) subjects: Vec<String>,
    pub(super) isbn: Option<String>,
    /// `<Pages><Page Image="0" Type="FrontCover"/></Pages>` 指定的封面页（0 基）。
    pub(super) front_cover: Option<usize>,
}

async fn read_comic_info(dir: &Path) -> ComicInfo {
    let Ok(xml) = tokio::fs::read_to_string(dir.join(COMIC_INFO_FILE)).await else {
        return ComicInfo::default();
    };
    parse_comic_info(&xml)
}

pub(super) fn parse_comic_info(xml: &str) -> ComicInfo {
    let Ok(package) = sxd_document::parser::parse(&boranlib_ebook::xml::strip_doctype_and_bom(xml))
    else {
        return ComicInfo::default();
    };
    let doc = package.as_document();
    let Some(root) = doc
        .root()
        .children()
        .into_iter()
        .filter_map(|c| c.element())
        .find(|e| e.name().local_part() == "ComicInfo")
    else {
        return ComicInfo::default();
    };
    let mut info = ComicInfo::default();
    let (mut year, mut month, mut day) = (None, None, None);
    let mut penciller = None;
    for child in root.children().into_iter().filter_map(|c| c.element()) {
        if child.name().local_part() == "Pages" {
            for page in child.children().into_iter().filter_map(|c| c.element()) {
                if page.name().local_part() != "Page" {
                    continue;
                }
                let mut image = None;
                let mut kind = None;
                for attr in page.attributes() {
                    match attr.name().local_part() {
                        "Image" => image = attr.value().trim().parse::<usize>().ok(),
                        "Type" => kind = Some(attr.value().trim().to_ascii_lowercase()),
                        _ => {}
                    }
                }
                if kind.as_deref() == Some("frontcover") {
                    info.front_cover = image;
                    break;
                }
            }
            continue;
        }
        let text = text_of(child);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        match child.name().local_part() {
            "Title" => info.title = Some(text.to_string()),
            "Writer" => info.writer = Some(text.to_string()),
            "Penciller" => penciller = Some(text.to_string()),
            "Series" => info.series = Some(text.to_string()),
            "Number" => info.series_index = text.parse::<f64>().ok(),
            "Genre" => {
                info.subjects = text
                    .split([',', ';', '，', '；'])
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            "ISBN" => info.isbn = Some(text.to_string()),
            "Summary" => info.summary = Some(text.to_string()),
            "LanguageISO" => info.language = Some(text.to_string()),
            "Publisher" => info.publisher = Some(text.to_string()),
            "Year" => year = Some(text.to_string()),
            "Month" => month = Some(text.to_string()),
            "Day" => day = Some(text.to_string()),
            _ => {}
        }
    }
    // 有些源只有 Penciller 没有 Writer；作者字段仍然应该有值。
    if info.writer.is_none() {
        info.writer = penciller;
    }
    info.pubdate = compose_pubdate(year, month, day);
    info
}

fn compose_pubdate(
    year: Option<String>,
    month: Option<String>,
    day: Option<String>,
) -> Option<String> {
    let year = year?;
    let mut out = year;
    if let Some(month) = month {
        out.push('-');
        out.push_str(&month);
        if let Some(day) = day {
            out.push('-');
            out.push_str(&day);
        }
    }
    Some(out)
}

fn text_of(el: sxd_document::dom::Element<'_>) -> String {
    use sxd_document::dom::ChildOfElement;
    let mut out = String::new();
    for child in el.children() {
        match child {
            ChildOfElement::Text(t) => out.push_str(t.text()),
            ChildOfElement::Element(e) => out.push_str(&text_of(e)),
            _ => {}
        }
    }
    out
}

/// 读一页原始字节；路径相对书根目录，越界/绝对路径一律拒绝。
pub async fn read_page(dir: &Path, href: &str) -> io::Result<Option<Vec<u8>>> {
    let path = safe_join(dir, href)?;
    match tokio::fs::read(&path).await {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// 按扩展名给出 MIME；未知扩展返回 `application/octet-stream`。
pub fn page_mime(href: &str) -> &'static str {
    let ext = Path::new(href)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        _ => "application/octet-stream",
    }
}

/// 只读图片头解析宽高；失败返回 `None`（不阻塞阅读）。
pub fn page_dims(path: &Path) -> Option<(u32, u32)> {
    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

/// 在阻塞线程里解析宽高，避免图片头读取卡住 async runtime。
pub async fn page_dims_async(path: PathBuf) -> Option<(u32, u32)> {
    tokio::task::spawn_blocking(move || page_dims(&path))
        .await
        .ok()
        .flatten()
}

/// 拼一个本地图片 URL。`book_id` 是书目录名（sha256 十六进制）。
pub fn local_image_url(book_id: &str, href: &str) -> String {
    format!(
        "{LOCAL_IMAGE_SCHEME}{book_id}/{}",
        super::path_to_href(href)
    )
}

/// 带修订号的本地图片 URL。修订号变化后 URL 变化，图片缓存与 ETag 自动失效，
/// 换页/换封面后不会继续拿到旧字节。
pub fn local_image_url_v(book_id: &str, href: &str, revision: u64) -> String {
    format!(
        "{LOCAL_IMAGE_SCHEME}{book_id}/{}?v={revision}",
        super::path_to_href(href)
    )
}

/// 解析本地图片 URL → `(book_id, href)`；不是本地 URL 返回 `None`。
/// 忽略 `?v=` 之类的查询串，href 永远是目录内、已解码的相对路径。
pub fn parse_local_image_url(url: &str) -> Option<(String, String)> {
    let rest = url.trim().strip_prefix(LOCAL_IMAGE_SCHEME)?;
    let rest = rest.split(['?', '#']).next()?;
    let (id, href) = rest.split_once('/')?;
    if id.is_empty()
        || href.is_empty()
        || !id.chars().all(|c| c.is_ascii_hexdigit())
        || href.contains("..")
        || href.starts_with('/')
    {
        return None;
    }
    Some((id.to_string(), super::href_to_path(href)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_url_round_trip() {
        let url = local_image_url("abc123", "0001-001.jpg");
        assert_eq!(
            parse_local_image_url(&url),
            Some(("abc123".into(), "0001-001.jpg".into()))
        );
        let versioned = local_image_url_v("abc123", "0001-001.jpg", 7);
        assert_eq!(
            parse_local_image_url(&versioned),
            Some(("abc123".into(), "0001-001.jpg".into())),
            "查询串只用于缓存失效，不进入文件路径"
        );
        let spaced = local_image_url_v("abc123", "OEBPS/Text/a b.png", 1);
        assert!(spaced.contains("a%20b.png"));
        assert_eq!(
            parse_local_image_url(&spaced),
            Some(("abc123".into(), "OEBPS/Text/a b.png".into()))
        );
        assert!(parse_local_image_url("https://x/a.jpg").is_none());
        assert!(parse_local_image_url("oread-img://abc/../x.jpg").is_none());
        assert!(parse_local_image_url("oread-img://abc").is_none());
    }

    #[test]
    fn parses_comic_info_fields() {
        let xml = r#"<?xml version="1.0"?><ComicInfo><Title>书名</Title><Writer>作者</Writer>
            <Series>系列</Series><Number>3.5</Number><Genre>科幻, 冒险</Genre>
            <ISBN>978-7-111-11111-1</ISBN><Summary>简介</Summary>
            <LanguageISO>zh</LanguageISO></ComicInfo>"#;
        let info = parse_comic_info(xml);
        assert_eq!(info.title.as_deref(), Some("书名"));
        assert_eq!(info.writer.as_deref(), Some("作者"));
        assert_eq!(info.series.as_deref(), Some("系列"));
        assert_eq!(info.series_index, Some(3.5));
        assert_eq!(info.subjects, vec!["科幻".to_string(), "冒险".to_string()]);
        assert_eq!(info.isbn.as_deref(), Some("978-7-111-11111-1"));
        assert_eq!(info.summary.as_deref(), Some("简介"));
        assert_eq!(info.language.as_deref(), Some("zh"));
    }

    #[test]
    fn comic_info_round_trips_standard_metadata() {
        let mut meta = ComicMeta::new("https://x/book", "漫画");
        meta.author = Some("作者".into());
        meta.series = Some("系列".into());
        meta.series_index = Some(2.0);
        meta.subjects = vec!["科幻".into(), "冒险".into()];
        meta.isbn = Some("978-7-111-11111-1".into());
        meta.description = Some("简介".into());
        meta.publisher = Some("出版社".into());
        meta.language = Some("zh".into());
        meta.pubdate = Some("2024-05-06".into());
        meta.chapters.push(ComicChapter {
            id: "ch-0001".into(),
            title: "第一章".into(),
            url: None,
            is_volume: false,
            pages: vec![
                ComicPage {
                    href: "0001-001.jpg".into(),
                    mime: "image/jpeg".into(),
                    width: Some(800),
                    height: Some(1200),
                    bytes: Some(1234),
                    source_url: None,
                },
                page_of("0001-002.jpg".into()),
            ],
        });
        meta.cover = Some("0001-001.jpg".into());
        let out = to_comic_info(&meta);
        assert!(out.contains("<Number>2</Number>"));
        assert!(out.contains("<Genre>科幻, 冒险</Genre>"));
        assert!(out.contains("<ISBN>978-7-111-11111-1</ISBN>"));
        assert!(out.contains(r#"<Page Image="0" Type="FrontCover" ImageWidth="800" ImageHeight="1200" ImageSize="1234"/>"#));
        assert!(out.contains(r#"<Page Image="1" Type="Story"/>"#));

        let parsed = parse_comic_info(&out);
        assert_eq!(parsed.series_index, Some(2.0));
        assert_eq!(
            parsed.subjects,
            vec!["科幻".to_string(), "冒险".to_string()]
        );
        assert_eq!(parsed.isbn, meta.isbn);
        assert_eq!(parsed.front_cover, Some(0));
    }

    #[test]
    fn meta_json_round_trip() {
        let mut meta = ComicMeta::new("https://x/book", "漫画");
        meta.chapters.push(ComicChapter {
            id: "ch-0001".into(),
            title: "第一章".into(),
            url: Some("https://x/c1".into()),
            is_volume: false,
            pages: vec![ComicPage {
                href: "0001-001.jpg".into(),
                mime: "image/jpeg".into(),
                width: Some(1200),
                height: Some(1800),
                bytes: Some(123),
                source_url: Some("https://cdn/1.jpg".into()),
            }],
        });
        let text = serde_json::to_string(&meta).unwrap();
        let back = parse_meta(&text).unwrap();
        assert_eq!(back, meta);
    }

    #[test]
    fn parses_and_writes_front_cover() {
        let xml = r#"<ComicInfo><Title>书名</Title>
            <Pages><Page Image="2" Type="FrontCover"/></Pages></ComicInfo>"#;
        let info = parse_comic_info(xml);
        assert_eq!(info.front_cover, Some(2));

        let mut meta = ComicMeta::new("https://x/book", "漫画");
        meta.chapters.push(ComicChapter {
            id: "ch-0001".into(),
            title: "第一章".into(),
            url: None,
            is_volume: false,
            pages: ["0001-001.jpg", "0001-002.jpg", "0001-003.jpg"]
                .into_iter()
                .map(|href| page_of(href.to_string()))
                .collect(),
        });
        meta.cover = Some("0001-003.jpg".into());
        let out = to_comic_info(&meta);
        assert!(out.contains(r#"<Page Image="2" Type="FrontCover"/>"#));
        assert_eq!(parse_comic_info(&out).front_cover, Some(2));
    }

    #[test]
    fn chapter_key_requires_standard_prefix() {
        assert_eq!(chapter_key("0001-001.jpg"), Some("0001".into()));
        assert_eq!(chapter_key("001-001.jpg"), None);
        assert_eq!(chapter_key("cover.jpg"), None);
    }

    #[test]
    fn standalone_cover_is_page_zero_in_comic_info() {
        assert!(is_standalone_cover("0000-001.jpg"));
        assert!(!is_standalone_cover("0001-001.jpg"));

        let mut meta = ComicMeta::new("https://x/book", "漫画");
        meta.chapters.push(ComicChapter {
            id: "ch-0001".into(),
            title: "第一章".into(),
            url: None,
            is_volume: false,
            pages: ["0001-001.jpg", "0001-002.jpg"]
                .into_iter()
                .map(|href| page_of(href.to_string()))
                .collect(),
        });
        meta.cover = Some("0000-001.jpg".into());
        let out = to_comic_info(&meta);
        assert!(out.contains("<PageCount>3</PageCount>"));
        assert!(out.contains(r#"<Page Image="0" Type="FrontCover"/>"#));
        assert!(out.contains(r#"<Page Image="1" Type="Story"/>"#));
        assert!(out.contains(r#"<Page Image="2" Type="Story"/>"#));
        assert_eq!(parse_comic_info(&out).front_cover, Some(0));
    }

    #[tokio::test]
    async fn synthesizes_toc_for_plain_cbz_dir() {
        let dir = std::env::temp_dir().join(format!(
            "oread-comic-synth-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(COMIC_INFO_FILE),
            "<ComicInfo><Title>手工漫画</Title><Writer>作者</Writer></ComicInfo>",
        )
        .unwrap();
        for name in ["0001-001.jpg", "0001-002.png", "0002-001.webp"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }

        let meta = read_meta(&dir, "https://x/book").await.unwrap();
        assert_eq!(meta.title, "手工漫画");
        assert_eq!(meta.author.as_deref(), Some("作者"));
        assert_eq!(meta.book_url, "https://x/book");
        assert_eq!(meta.chapters.len(), 2);
        assert_eq!(meta.chapters[0].title, "第 1 章");
        assert_eq!(meta.chapters[0].pages.len(), 2);
        assert_eq!(meta.chapters[1].pages[0].href, "0002-001.webp");
        assert_eq!(meta.chapters[1].pages[0].mime, "image/webp");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn synth_skips_standalone_cover_chapter() {
        let dir = std::env::temp_dir().join(format!(
            "oread-comic-cover-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(COMIC_INFO_FILE),
            "<ComicInfo><Title>带封面</Title><Pages><Page Image=\"0\" Type=\"FrontCover\"/></Pages></ComicInfo>",
        )
        .unwrap();
        for name in ["0000-001.jpg", "0001-001.jpg", "0001-002.jpg"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }

        let meta = read_meta(&dir, "https://x/book").await.unwrap();
        assert_eq!(meta.chapters.len(), 1, "独立封面不能变成第 0 章");
        assert_eq!(meta.chapters[0].pages.len(), 2);
        assert_eq!(meta.cover.as_deref(), Some("0000-001.jpg"));

        let _ = std::fs::remove_dir_all(dir);
    }
}
