//! 管理员编辑：直接改书目录里的权威文件。
//!
//! 负责元数据、正文段落/结构化块、封面、漫画单页，以及文字书的章节新建/删除/排序；
//! 不负责拆分/合并已有章节。所有写入都走 [`lock_book`]，并按「正文/图片 → nav → OPF」
//! 的顺序落盘；修订号不匹配时返回冲突，避免两个编辑者互相覆盖。

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::comic::{self, ComicMeta, ComicPage};
use super::read::{blocks_to_html, body_blocks};
use super::{
    atomic_write, lock_book, safe_join, ChapterItem, CoverItem, ImageItem, OpfMeta, Store,
};
use boranlib_ebook::html::{lossy_features, Block};

#[derive(Debug)]
pub enum EditError {
    NotFound(String),
    BadRequest(String),
    Conflict(String),
    Io(io::Error),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::NotFound(m) | EditError::BadRequest(m) | EditError::Conflict(m) => {
                f.write_str(m)
            }
            EditError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl From<io::Error> for EditError {
    fn from(e: io::Error) -> Self {
        EditError::Io(e)
    }
}

impl std::error::Error for EditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EditError::Io(e) => Some(e),
            _ => None,
        }
    }
}

/// 一次元数据编辑。`None` = 保持不变；`Some("")` = 清空。
#[derive(Debug, Clone, Default)]
pub struct MetaFields {
    pub title: Option<String>,
    pub author: Option<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub pubdate: Option<String>,
    pub description: Option<String>,
    pub subjects: Option<Vec<String>>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub isbn: Option<String>,
}

impl MetaFields {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.author.is_none()
            && self.language.is_none()
            && self.publisher.is_none()
            && self.pubdate.is_none()
            && self.description.is_none()
            && self.subjects.is_none()
            && self.series.is_none()
            && self.series_index.is_none()
            && self.isbn.is_none()
    }
}

fn non_empty(v: &str) -> Option<String> {
    let t = v.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn clean_subjects(list: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in list {
        if let Some(tag) = non_empty(item) {
            if !out.contains(&tag) {
                out.push(tag);
            }
        }
    }
    out
}

fn apply_text(meta: &mut OpfMeta, fields: &MetaFields) -> Result<(), EditError> {
    if let Some(v) = &fields.title {
        let title = non_empty(v).ok_or_else(|| EditError::BadRequest("书名不能为空".into()))?;
        meta.title = title;
    }
    if let Some(v) = &fields.author {
        meta.author = non_empty(v);
    }
    if let Some(v) = &fields.language {
        meta.language = non_empty(v).unwrap_or_else(|| super::opf::DEFAULT_LANGUAGE.to_string());
    }
    if let Some(v) = &fields.publisher {
        meta.publisher = non_empty(v);
    }
    if let Some(v) = &fields.pubdate {
        meta.pubdate = non_empty(v);
    }
    if let Some(v) = &fields.description {
        meta.description = non_empty(v);
    }
    if let Some(list) = &fields.subjects {
        meta.subjects = clean_subjects(list);
    }
    if let Some(v) = &fields.series {
        meta.series = non_empty(v);
    }
    if let Some(v) = fields.series_index {
        meta.series_index = Some(v);
    }
    if let Some(v) = &fields.isbn {
        meta.isbn = non_empty(v);
    }
    Ok(())
}

fn apply_comic(meta: &mut ComicMeta, fields: &MetaFields) -> Result<(), EditError> {
    if let Some(v) = &fields.title {
        let title = non_empty(v).ok_or_else(|| EditError::BadRequest("书名不能为空".into()))?;
        meta.title = title;
    }
    if let Some(v) = &fields.author {
        meta.author = non_empty(v);
    }
    if let Some(v) = &fields.language {
        meta.language = non_empty(v);
    }
    if let Some(v) = &fields.publisher {
        meta.publisher = non_empty(v);
    }
    if let Some(v) = &fields.pubdate {
        meta.pubdate = non_empty(v);
    }
    if let Some(v) = &fields.description {
        meta.description = non_empty(v);
    }
    if let Some(list) = &fields.subjects {
        meta.subjects = clean_subjects(list);
    }
    if let Some(v) = &fields.series {
        meta.series = non_empty(v);
    }
    if let Some(v) = fields.series_index {
        meta.series_index = Some(v);
    }
    if let Some(v) = &fields.isbn {
        meta.isbn = non_empty(v);
    }
    Ok(())
}

fn revision_conflict(current: u64) -> EditError {
    EditError::Conflict(format!(
        "书目录已被其他操作更新（当前修订 {current}），请刷新后重试"
    ))
}

pub(super) fn require_revision(current: u64, expected: u64) -> Result<(), EditError> {
    if current == expected {
        Ok(())
    } else {
        Err(revision_conflict(current))
    }
}

/// 保存文字书元数据到 `content.opf`。
pub async fn save_text_meta(
    store: &Store,
    book_url: &str,
    fields: &MetaFields,
) -> Result<OpfMeta, EditError> {
    if fields.is_empty() {
        return Err(EditError::BadRequest("没有可更新的字段".into()));
    }
    let _guard = lock_book(book_url).await;
    let opened = store
        .open_book(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("书目录尚未建立，先打开一次或同步目录".into()))?;
    let mut meta = opened.meta;
    apply_text(&mut meta, fields)?;
    meta.bump();
    store.write_opf(&opened.dir, &meta).await?;
    super::index::sync_book(store, book_url).await;
    Ok(meta)
}

/// 保存漫画元数据到 `oread.json` + `ComicInfo.xml`。
pub async fn save_comic_meta(
    store: &Store,
    book_url: &str,
    fields: &MetaFields,
) -> Result<ComicMeta, EditError> {
    if fields.is_empty() {
        return Err(EditError::BadRequest("没有可更新的字段".into()));
    }
    let _guard = lock_book(book_url).await;
    let opened = store
        .open_comic(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("书目录尚未建立，先打开一次或同步目录".into()))?;
    let mut meta = opened.meta;
    apply_comic(&mut meta, fields)?;
    meta.bump();
    comic::write_meta(&opened.dir, &meta).await?;
    comic::write_comic_info(&opened.dir, &meta).await?;
    super::index::sync_book(store, book_url).await;
    Ok(meta)
}

/// 读一章的结构化正文。占位章/卷标题返回 `None`。
///
/// 同时带回原始 XHTML：`unsupported` 判定要看原始标签（ruby/SVG/表格等），
/// 只看归一化后的块会漏掉已被拍平的结构。
async fn chapter_blocks(
    store: &Store,
    book_url: &str,
    chapter_ref: &str,
) -> Result<Option<(OpfMeta, ChapterItem, String, Vec<Block>)>, EditError> {
    let opened = store
        .open_book(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("书目录尚未建立".into()))?;
    let idx = opened
        .meta
        .chapter_index_by_ref(book_url, chapter_ref)
        .ok_or_else(|| EditError::NotFound("目录里没有这一章".into()))?;
    let item = opened.meta.chapters[idx].clone();
    if item.is_volume {
        return Err(EditError::BadRequest("卷标题没有正文".into()));
    }
    let Some(xhtml) = store.read_chapter(&opened.dir, &item.href).await? else {
        return Ok(None);
    };
    if super::is_pending_html(&xhtml) {
        return Ok(None);
    }
    let blocks = body_blocks(&xhtml, &item.title);
    Ok(Some((opened.meta, item.clone(), xhtml, blocks)))
}

fn paragraphs_of(blocks: Vec<Block>) -> Vec<String> {
    blocks
        .into_iter()
        .flat_map(|b| match b {
            Block::Heading(_, text) | Block::Paragraph(text) | Block::Code(text) => vec![text],
            Block::List(items) => items.into_iter().map(|i| i.text).collect(),
            Block::Table(table) => vec![boranlib_ebook::html::table_to_text(&table)],
            Block::Math { text, .. } => vec![text],
            Block::Divider => Vec::new(),
            Block::Image { .. } => Vec::new(),
        })
        .filter(|text| !text.trim().is_empty())
        .collect()
}

/// 读一章的段落，供旧版纯文本编辑器回显。占位章/卷标题返回 `None`。
pub async fn chapter_paragraphs(
    store: &Store,
    book_url: &str,
    chapter_ref: &str,
) -> Result<Option<(OpfMeta, ChapterItem, Vec<String>)>, EditError> {
    let Some((meta, item, _xhtml, blocks)) = chapter_blocks(store, book_url, chapter_ref).await?
    else {
        return Ok(None);
    };
    Ok(Some((meta, item, paragraphs_of(blocks))))
}

/// 读一章正文并转成编辑器可用的 HTML 片段。保留标题/列表/图片等结构。
///
/// 返回 `unsupported`：TipTap 编辑器没有对应节点（表格/公式）的块名。调用方应把这些
/// 章节切到只读，避免一次打开再保存把结构拍平成段落。
pub async fn chapter_document(
    store: &Store,
    book_url: &str,
    chapter_ref: &str,
) -> Result<Option<(OpfMeta, ChapterItem, String, Vec<String>, Vec<String>)>, EditError> {
    let Some((meta, item, xhtml, blocks)) = chapter_blocks(store, book_url, chapter_ref).await?
    else {
        return Ok(None);
    };
    // 原始标签优先：ruby / SVG / 行内公式会被 to_blocks 拍平，归一化后的块里
    // 已经看不出它们。再补一遍块级兜底，防止解析器新增结构时漏报。
    let mut unsupported: Vec<String> = lossy_features(&xhtml)
        .into_iter()
        .map(str::to_string)
        .collect();
    for b in &blocks {
        let name = match b {
            Block::Table(_) => "表格",
            Block::Math { .. } => "公式",
            _ => continue,
        };
        if !unsupported.iter().any(|n| n == name) {
            unsupported.push(name.to_string());
        }
    }
    let paragraphs = paragraphs_of(blocks.clone());
    Ok(Some((
        meta,
        item,
        blocks_to_html(&blocks),
        paragraphs,
        unsupported,
    )))
}

/// 保存一章结构化正文。`revision` 是编辑开始时读到的修订号，用于乐观锁。
pub async fn save_chapter_blocks(
    store: &Store,
    book_url: &str,
    chapter_ref: &str,
    revision: u64,
    blocks: &[Block],
) -> Result<OpfMeta, EditError> {
    let clean: Vec<Block> = blocks.iter().filter(|b| b.has_content()).cloned().collect();
    if clean.is_empty() {
        return Err(EditError::BadRequest("正文不能为空".into()));
    }
    let _guard = lock_book(book_url).await;
    let opened = store
        .open_book(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("书目录尚未建立".into()))?;
    require_revision(opened.meta.revision, revision)?;
    let idx = opened
        .meta
        .chapter_index_by_ref(book_url, chapter_ref)
        .ok_or_else(|| EditError::NotFound("目录里没有这一章".into()))?;
    let item = opened.meta.chapters[idx].clone();
    if item.is_volume {
        return Err(EditError::BadRequest("卷标题没有正文".into()));
    }
    store
        .write_chapter(&opened.dir, &opened.meta.language, &item, &clean)
        .await?;
    let mut meta = opened.meta;
    meta.bump();
    store.write_nav(&opened.dir, &meta).await?;
    store.write_opf(&opened.dir, &meta).await?;
    super::index::sync_book(store, book_url).await;
    Ok(meta)
}

/// 保存纯文本段落（旧接口）。含插图/列表/代码块的章节仍走文件编辑器，
/// 避免一次纯文本保存把结构化内容抹掉。
pub async fn save_chapter(
    store: &Store,
    book_url: &str,
    chapter_ref: &str,
    revision: u64,
    paragraphs: &[String],
) -> Result<OpfMeta, EditError> {
    if paragraphs.is_empty() {
        return Err(EditError::BadRequest("正文不能为空".into()));
    }
    let opened = store
        .open_book(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("书目录尚未建立".into()))?;
    if let Some(idx) = opened.meta.chapter_index_by_ref(book_url, chapter_ref) {
        let item = &opened.meta.chapters[idx];
        if !item.is_volume {
            if let Some(xhtml) = store.read_chapter(&opened.dir, &item.href).await? {
                let structured = body_blocks(&xhtml, &item.title)
                    .iter()
                    .any(|b| !matches!(b, Block::Heading(..) | Block::Paragraph(..)));
                if structured {
                    return Err(EditError::BadRequest(
                        "本章含插图、列表或代码块，纯文本保存会丢内容；请用正文编辑器或文件编辑器"
                            .into(),
                    ));
                }
            }
        }
    }
    let clean: Vec<String> = paragraphs
        .iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    if clean.is_empty() {
        return Err(EditError::BadRequest("正文不能为空".into()));
    }
    save_chapter_blocks(
        store,
        book_url,
        chapter_ref,
        revision,
        &super::text_blocks(&clean),
    )
    .await
}

fn chapter_ref_of(book_url: &str, item: &ChapterItem) -> String {
    item.url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("local:{book_url}#{}", item.id))
}

/// 章节结构变化后的旧索引映射：下标是旧章号，`None` 表示该章已被删除。
pub type ChapterIndexMap = Vec<Option<usize>>;

/// 新建一章。`after` 为空时追加到末尾；文件序号只增不减。
///
/// 返回旧章号 → 新章号的映射，供调用方同步用户库里的阅读进度/书签。
pub async fn create_chapter(
    store: &Store,
    book_url: &str,
    revision: u64,
    title: &str,
    after: Option<&str>,
) -> Result<(OpfMeta, ChapterItem, ChapterIndexMap), EditError> {
    let title = title.trim();
    let title = if title.is_empty() { "新章节" } else { title };
    let _guard = lock_book(book_url).await;
    let opened = store
        .open_book(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("书目录尚未建立".into()))?;
    require_revision(opened.meta.revision, revision)?;
    let mut meta = opened.meta;
    let old_len = meta.chapters.len();
    let pos = match after.map(str::trim).filter(|s| !s.is_empty()) {
        Some(r) => meta
            .chapter_index_by_ref(book_url, r)
            .map(|i| i + 1)
            .ok_or_else(|| EditError::NotFound("目录里没有用于定位的章节".into()))?,
        None => meta.chapters.len(),
    };
    let mut seq = super::next_chapter_number(&meta.chapters);
    let item = loop {
        let id = format!("ch-{seq:04}");
        let href = format!("chapters/{id}.xhtml");
        if !opened.dir.join("OEBPS").join(&href).exists() {
            break ChapterItem {
                id,
                href,
                title: title.to_string(),
                url: None,
                is_volume: false,
            };
        }
        seq += 1;
    };
    store
        .write_chapter(&opened.dir, &meta.language, &item, &[])
        .await?;
    meta.chapters.insert(pos, item.clone());
    meta.bump();
    store.write_nav(&opened.dir, &meta).await?;
    store.write_opf(&opened.dir, &meta).await?;
    super::index::sync_book(store, book_url).await;
    let map = (0..old_len)
        .map(|i| Some(if i < pos { i } else { i + 1 }))
        .collect();
    Ok((meta, item, map))
}

/// 删除一章并移除它的正文文件。至少保留一章，避免生成空 spine。
pub async fn delete_chapter(
    store: &Store,
    book_url: &str,
    revision: u64,
    chapter_ref: &str,
) -> Result<(OpfMeta, ChapterItem, ChapterIndexMap), EditError> {
    let _guard = lock_book(book_url).await;
    let opened = store
        .open_book(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("书目录尚未建立".into()))?;
    require_revision(opened.meta.revision, revision)?;
    let mut meta = opened.meta;
    let old_len = meta.chapters.len();
    let idx = meta
        .chapter_index_by_ref(book_url, chapter_ref)
        .ok_or_else(|| EditError::NotFound("目录里没有这一章".into()))?;
    if meta.chapters.len() <= 1 {
        return Err(EditError::BadRequest(
            "至少保留一章；要清空请使用文件编辑器".into(),
        ));
    }
    let item = meta.chapters.remove(idx);
    store.remove_file(&opened.dir, &item.href).await?;
    meta.bump();
    store.write_nav(&opened.dir, &meta).await?;
    store.write_opf(&opened.dir, &meta).await?;
    super::index::sync_book(store, book_url).await;
    let map = (0..old_len)
        .map(|i| {
            if i == idx {
                None
            } else if i < idx {
                Some(i)
            } else {
                Some(i - 1)
            }
        })
        .collect();
    Ok((meta, item, map))
}

/// 按前端给出的完整顺序重排 spine。只改 OPF/nav，不重命名任何章节文件。
pub async fn reorder_chapters(
    store: &Store,
    book_url: &str,
    revision: u64,
    chapter_refs: &[String],
) -> Result<(OpfMeta, ChapterIndexMap), EditError> {
    let _guard = lock_book(book_url).await;
    let opened = store
        .open_book(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("书目录尚未建立".into()))?;
    require_revision(opened.meta.revision, revision)?;
    let mut meta = opened.meta;
    if chapter_refs.len() != meta.chapters.len() {
        return Err(EditError::BadRequest(format!(
            "章节数量不一致（收到 {}，目录 {}）",
            chapter_refs.len(),
            meta.chapters.len()
        )));
    }
    let mut pool: HashMap<String, ChapterItem> = HashMap::with_capacity(meta.chapters.len());
    for item in &meta.chapters {
        pool.insert(chapter_ref_of(book_url, item), item.clone());
    }
    let mut ordered = Vec::with_capacity(meta.chapters.len());
    for r in chapter_refs {
        let r = r.trim();
        let item = pool
            .remove(r)
            .ok_or_else(|| EditError::BadRequest(format!("未知章节：{r}")))?;
        ordered.push(item);
    }
    if !pool.is_empty() {
        return Err(EditError::BadRequest("章节顺序缺少条目".into()));
    }
    if ordered == meta.chapters {
        let map = (0..meta.chapters.len()).map(Some).collect();
        return Ok((meta, map));
    }
    // 用 id 建新顺序索引，再反查每个旧章号的新位置。
    let new_index: HashMap<&str, usize> = ordered
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.as_str(), i))
        .collect();
    let map: ChapterIndexMap = meta
        .chapters
        .iter()
        .map(|c| new_index.get(c.id.as_str()).copied())
        .collect();
    meta.chapters = ordered;
    meta.bump();
    store.write_nav(&opened.dir, &meta).await?;
    store.write_opf(&opened.dir, &meta).await?;
    super::index::sync_book(store, book_url).await;
    Ok((meta, map))
}

/// 计算 `from_file` 所在目录到 `target`（均相对 `OEBPS/`）的相对地址。
fn relative_href(from_file: &str, target: &str) -> String {
    let mut from: Vec<&str> = from_file.split('/').collect();
    from.pop();
    let to: Vec<&str> = target.split('/').collect();
    let mut common = 0;
    while common < from.len() && common < to.len() && from[common] == to[common] {
        common += 1;
    }
    let mut out = String::new();
    for _ in common..from.len() {
        out.push_str("../");
    }
    out.push_str(&to[common..].join("/"));
    out
}

/// 把一张新插图写进 `OEBPS/images/` 并登记 OPF manifest。
///
/// 返回 `(meta, item, src)`；`src` 是相对**当前章节文件**的地址，可直接写进
/// XHTML / TipTap。相同内容的图片按 sha256 去重，重复上传不会推进修订号。
pub async fn add_chapter_image(
    store: &Store,
    book_url: &str,
    chapter_ref: &str,
    revision: u64,
    data: &[u8],
) -> Result<(OpfMeta, ImageItem, String), EditError> {
    let (mime, ext) = detect_image(data)?;
    let _guard = lock_book(book_url).await;
    let opened = store
        .open_book(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("书目录尚未建立".into()))?;
    require_revision(opened.meta.revision, revision)?;
    let idx = opened
        .meta
        .chapter_index_by_ref(book_url, chapter_ref)
        .ok_or_else(|| EditError::NotFound("目录里没有这一章".into()))?;
    let chapter = opened.meta.chapters[idx].clone();
    if chapter.is_volume {
        return Err(EditError::BadRequest("卷标题不能插入图片".into()));
    }

    let mut hasher = Sha256::new();
    hasher.update(data);
    let hash = format!("{:x}", hasher.finalize());
    let href = format!("images/{hash}.{ext}");
    let src = relative_href(&chapter.href, &href);

    let mut meta = opened.meta;
    if let Some(existing) = meta.images.iter().find(|i| i.href == href).cloned() {
        ensure_image_file(&opened.dir, &href, data).await?;
        return Ok((meta, existing, src));
    }

    let path = safe_join(&opened.dir.join("OEBPS"), &href)?;
    let exists = tokio::fs::metadata(&path)
        .await
        .map(|m| m.is_file())
        .unwrap_or(false);
    if !exists {
        atomic_write(&path, data).await?;
    }

    // manifest id 用完整 sha256，避免只取前缀时和旧插图撞 id。
    let mut id = format!("img-{hash}");
    if meta.images.iter().any(|i| i.id == id && i.href != href) {
        id = format!("img-{hash}-{}", meta.images.len() + 1);
    }
    let item = ImageItem {
        id,
        href: href.clone(),
        media_type: mime.to_string(),
    };
    meta.images.push(item.clone());
    meta.bump();
    store.write_opf(&opened.dir, &meta).await?;
    super::index::sync_book(store, book_url).await;
    Ok((meta, item, src))
}

/// 图片已登记在 manifest 但文件被手工删掉时补写，避免留下坏引用。
async fn ensure_image_file(dir: &Path, href: &str, data: &[u8]) -> Result<(), EditError> {
    let path = safe_join(&dir.join("OEBPS"), href)?;
    let exists = tokio::fs::metadata(&path)
        .await
        .map(|m| m.is_file())
        .unwrap_or(false);
    if !exists {
        atomic_write(&path, data).await?;
    }
    Ok(())
}

/// 以文件内容判定图片格式，不信任客户端声明的 MIME：避免把 PNG 存成 .jpg、
/// 或把 SVG/HTML 伪装成图片写进书目录。
///
/// 只接受 JPEG/WebP：本仓库的 `image` 依赖只编译了这两种解码器，墨水屏灰度与
/// 长条切片也只处理这两种；收下 PNG/GIF 会在真机上读不出来。
pub(super) fn detect_image(data: &[u8]) -> Result<(&'static str, &'static str), EditError> {
    if data.is_empty() {
        return Err(EditError::BadRequest("图片内容为空".into()));
    }
    let fmt = image::guess_format(data)
        .map_err(|_| EditError::BadRequest("无法识别的图片格式".into()))?;
    match fmt {
        image::ImageFormat::Jpeg => Ok(("image/jpeg", "jpg")),
        image::ImageFormat::WebP => Ok(("image/webp", "webp")),
        _ => Err(EditError::BadRequest(
            "只接受 JPEG / WebP（墨水屏链路只解码这两种，请先转换）".into(),
        )),
    }
}

/// 换文字书封面：写 `OEBPS/images/cover.<ext>` 并更新 OPF。
pub async fn replace_cover(
    store: &Store,
    book_url: &str,
    revision: u64,
    _mime: &str,
    data: &[u8],
) -> Result<(OpfMeta, CoverItem), EditError> {
    let (mime, ext) = detect_image(data)?;
    let _guard = lock_book(book_url).await;
    let opened = store
        .open_book(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("书目录尚未建立".into()))?;
    require_revision(opened.meta.revision, revision)?;
    let href = format!("images/cover.{ext}");
    let path = safe_join(&opened.dir.join("OEBPS"), &href)?;
    atomic_write(&path, data).await?;

    let old = opened.meta.cover.clone();
    let cover = CoverItem {
        href: href.clone(),
        media_type: mime.to_string(),
    };
    let mut meta = opened.meta;
    meta.cover = Some(cover.clone());
    meta.bump();
    store.write_opf(&opened.dir, &meta).await?;
    super::index::sync_book(store, book_url).await;
    // 旧封面文件名不同（例如 png → jpg）时删掉，避免目录里留孤儿文件。
    if let Some(old) = old {
        if old.href != href {
            if let Ok(path) = safe_join(&opened.dir.join("OEBPS"), &old.href) {
                let _ = tokio::fs::remove_file(path).await;
            }
        }
    }
    Ok((meta, cover))
}

fn comic_chapter_index(meta: &ComicMeta, book_url: &str, chapter_ref: &str) -> Option<usize> {
    let chapter_ref = chapter_ref.trim();
    meta.chapters
        .iter()
        .position(|c| c.url.as_deref().map(str::trim) == Some(chapter_ref))
        .or_else(|| {
            let id = crate::ebook_source::local_chapter_id(book_url, chapter_ref)?;
            meta.chapters.iter().position(|c| c.id == id)
        })
}

fn image_dims(data: &[u8]) -> Option<(u32, u32)> {
    let reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

/// 换漫画单页：保持页序号不变，只替换文件与页表里的扩展名/MIME/尺寸。
pub async fn replace_page(
    store: &Store,
    book_url: &str,
    chapter_ref: &str,
    page_href: &str,
    revision: u64,
    _mime: &str,
    data: &[u8],
) -> Result<(ComicMeta, ComicPage), EditError> {
    let (mime, ext) = detect_image(data)?;
    let _guard = lock_book(book_url).await;
    let opened = store
        .open_comic(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("漫画目录尚未建立".into()))?;
    require_revision(opened.meta.revision, revision)?;
    let ci = comic_chapter_index(&opened.meta, book_url, chapter_ref)
        .ok_or_else(|| EditError::NotFound("目录里没有这一话".into()))?;
    let chapter = opened
        .meta
        .chapters
        .get(ci)
        .ok_or_else(|| EditError::NotFound("目录里没有这一话".into()))?;
    if chapter.is_volume {
        return Err(EditError::BadRequest("卷标题没有页面".into()));
    }
    let pi = chapter
        .pages
        .iter()
        .position(|p| p.href == page_href)
        .ok_or_else(|| EditError::NotFound("这一话里没有该页".into()))?;
    let old = chapter.pages[pi].clone();
    let stem = Path::new(&old.href)
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| EditError::BadRequest("页文件名不合法".into()))?;
    let href = format!("{stem}.{ext}");
    atomic_write(&opened.dir.join(&href), data).await?;
    if href != old.href {
        if let Ok(path) = safe_join(&opened.dir, &old.href) {
            let _ = tokio::fs::remove_file(path).await;
        }
    }
    let (width, height) = match image_dims(data) {
        Some((w, h)) => (Some(w), Some(h)),
        None => (None, None),
    };
    let page = ComicPage {
        href,
        mime: mime.to_string(),
        width,
        height,
        bytes: Some(data.len() as u64),
        source_url: None,
    };
    let mut meta = opened.meta;
    if let Some(ch) = meta.chapters.get_mut(ci) {
        if let Some(slot) = ch.pages.get_mut(pi) {
            *slot = page.clone();
        }
    }
    meta.bump();
    comic::write_meta(&opened.dir, &meta).await?;
    comic::write_comic_info(&opened.dir, &meta).await?;
    super::index::sync_book(store, book_url).await;
    Ok((meta, page))
}

/// 把漫画的某一页设为封面。
///
/// 只允许选书目录里真实存在的页：已有章节页，或根目录下的独立封面页。
/// `oread.json` 是权威，`ComicInfo.xml` 同步重写，保证导出 CBZ 时封面一致。
pub async fn set_comic_cover(
    store: &Store,
    book_url: &str,
    revision: u64,
    href: &str,
) -> Result<(ComicMeta, String), EditError> {
    let href = href.trim();
    if href.is_empty() {
        return Err(EditError::BadRequest("封面页不能为空".into()));
    }
    let _guard = lock_book(book_url).await;
    let opened = store
        .open_comic(book_url)
        .await?
        .ok_or_else(|| EditError::NotFound("漫画目录尚未建立".into()))?;
    require_revision(opened.meta.revision, revision)?;
    let in_pages = opened
        .meta
        .chapters
        .iter()
        .flat_map(|c| c.pages.iter())
        .any(|page| page.href == href);
    let exists = safe_join(&opened.dir, href)
        .map(|path| path.is_file())
        .unwrap_or(false);
    if !exists {
        return Err(EditError::NotFound("书目录里没有这一页".into()));
    }
    let valid_standalone_cover =
        comic::is_standalone_cover(href) && comic::page_mime(href) != "application/octet-stream";
    if !in_pages && !valid_standalone_cover {
        return Err(EditError::BadRequest("只能选择章节页或独立封面页".into()));
    }
    // 选章节页做封面时删掉旧的独立封面页：CBZ 阅读器会把根目录图片按文件名
    // 全部展示，留着 `0000-*` 会盖掉新选中的封面。
    if !comic::is_standalone_cover(href) {
        if let Ok(mut rd) = tokio::fs::read_dir(&opened.dir).await {
            while let Ok(Some(entry)) = rd.next_entry().await {
                let name = entry.file_name().to_string_lossy().into_owned();
                if comic::is_standalone_cover(&name) {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                }
            }
        }
    }
    let mut meta = opened.meta;
    meta.cover = Some(href.to_string());
    meta.bump();
    comic::write_meta(&opened.dir, &meta).await?;
    comic::write_comic_info(&opened.dir, &meta).await?;
    super::index::sync_book(store, book_url).await;
    Ok((meta, href.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_store::Tier;
    use std::path::PathBuf;

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("oread-edit-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 1×1 PNG：本仓库未编译 PNG 解码器，用来验证上传会被明确拒绝。
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xB5,
        0x1C, 0x0C, 0x02, 0x00, 0x00, 0x00, 0x0B, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0x64,
        0x60, 0x00, 0x00, 0x00, 0x06, 0x00, 0x02, 0x30, 0x81, 0xD0, 0x2F, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    /// 运行期生成 1×1 JPEG，验证换页后的宽高与扩展名都来自真实内容。
    fn jpeg_1x1() -> Vec<u8> {
        let mut buf = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 80);
        enc.encode(&[0u8, 0, 0], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        buf
    }

    async fn text_book(root: &Path) -> (Store, String, PathBuf) {
        let store = Store::at(root.join("library"));
        store.create_layout().unwrap();
        let book_url = "https://example.com/book/edit".to_string();
        let mut meta = OpfMeta::new(&book_url, "书");
        let item = ChapterItem {
            id: "ch-0001".into(),
            href: "chapters/ch-0001-kai-duan.xhtml".into(),
            title: "开端".into(),
            url: Some("https://example.com/book/edit/1".into()),
            is_volume: false,
        };
        meta.chapters.push(item.clone());
        let dir = store.ensure_skeleton(Tier::Temp, &meta).await.unwrap();
        store
            .write_chapter(
                &dir,
                "zh",
                &item,
                &crate::library_store::text_blocks(&["第一段".into(), "第二段".into()]),
            )
            .await
            .unwrap();
        meta.bump();
        store.write_opf(&dir, &meta).await.unwrap();
        (store, book_url, dir)
    }

    #[tokio::test]
    async fn chapter_edit_round_trip_and_revision_guard() {
        let root = temp_root("chapter");
        let (store, book_url, _dir) = text_book(&root).await;
        let chapter_url = "https://example.com/book/edit/1";

        let (meta, item, paragraphs) = chapter_paragraphs(&store, &book_url, chapter_url)
            .await
            .unwrap()
            .expect("已缓存章节应可编辑");
        assert_eq!(item.title, "开端");
        assert_eq!(paragraphs, vec!["第一段", "第二段"]);

        let err = save_chapter(
            &store,
            &book_url,
            chapter_url,
            meta.revision + 1,
            &["改".into()],
        )
        .await
        .unwrap_err();
        assert!(matches!(err, EditError::Conflict(_)), "旧修订号必须拒绝");

        let after = save_chapter(
            &store,
            &book_url,
            chapter_url,
            meta.revision,
            &["新第一段".into(), "新第二段".into()],
        )
        .await
        .unwrap();
        assert!(after.revision > meta.revision);

        let (_, _, paragraphs) = chapter_paragraphs(&store, &book_url, chapter_url)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(paragraphs, vec!["新第一段", "新第二段"]);

        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn chapter_create_edit_reorder_and_delete() {
        let root = temp_root("chapter-crud");
        let (store, book_url, dir) = text_book(&root).await;
        let meta = store.open_book(&book_url).await.unwrap().unwrap().meta;

        let (meta, item, created_map) =
            create_chapter(&store, &book_url, meta.revision, "新章", None)
                .await
                .unwrap();
        assert_eq!(item.id, "ch-0002");
        assert_eq!(meta.chapters.len(), 2);
        assert_eq!(meta.chapters[1].id, "ch-0002");
        assert_eq!(created_map, vec![Some(0)]);
        assert!(dir.join("OEBPS").join(&item.href).is_file());

        // 富文本保存：标题与列表必须经过服务端重新解析后落盘。
        let new_ref = chapter_ref_of(&book_url, &item);
        let html = "<h3>小标题</h3><ul><li>甲</li><li>乙</li></ul>";
        let blocks = boranlib_ebook::html::to_blocks(html);
        let meta = save_chapter_blocks(&store, &book_url, &new_ref, meta.revision, &blocks)
            .await
            .unwrap();
        let (_, _, loaded, paragraphs, unsupported) = chapter_document(&store, &book_url, &new_ref)
            .await
            .unwrap()
            .unwrap();
        assert!(loaded.contains("<h3>小标题</h3>"), "html={loaded}");
        assert_eq!(paragraphs, vec!["小标题", "甲", "乙"]);
        assert!(unsupported.is_empty(), "unsupported={unsupported:?}");

        // 重排：只改 spine，不改任何文件名。
        let old = meta.chapters[0].clone();
        let old_ref = chapter_ref_of(&book_url, &old);
        let (meta, order_map) = reorder_chapters(
            &store,
            &book_url,
            meta.revision,
            &[new_ref.clone(), old_ref.clone()],
        )
        .await
        .unwrap();
        assert_eq!(meta.chapters[0].id, "ch-0002");
        assert_eq!(meta.chapters[1].id, old.id);
        assert_eq!(order_map, vec![Some(1), Some(0)]);
        assert!(dir.join("OEBPS").join(&old.href).is_file());

        // 删除原章节：OPF 条目与正文文件一起移除。
        let (meta, _, delete_map) = delete_chapter(&store, &book_url, meta.revision, &old_ref)
            .await
            .unwrap();
        assert_eq!(meta.chapters.len(), 1);
        assert_eq!(delete_map, vec![Some(0), None]);
        assert!(!dir.join("OEBPS").join(&old.href).exists());

        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn table_chapter_is_read_only() {
        let root = temp_root("chapter-table");
        let (store, book_url, _dir) = text_book(&root).await;
        let meta = store.open_book(&book_url).await.unwrap().unwrap().meta;
        let chapter_ref = chapter_ref_of(&book_url, &meta.chapters[0]);

        let blocks = boranlib_ebook::html::to_blocks(
            "<table><tr><th>列</th><th>值</th></tr><tr><td>甲</td><td>乙</td></tr></table>",
        );
        assert!(matches!(blocks.as_slice(), [Block::Table(_)]), "{blocks:?}");
        let meta = save_chapter_blocks(&store, &book_url, &chapter_ref, meta.revision, &blocks)
            .await
            .unwrap();

        let (_, _, loaded, _, unsupported) = chapter_document(&store, &book_url, &chapter_ref)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unsupported, vec!["表格"]);
        assert!(loaded.contains("<table"), "html={loaded}");
        assert_eq!(meta.chapters.len(), 1);

        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn ruby_and_svg_chapters_are_read_only() {
        let root = temp_root("chapter-lossy");
        let (store, book_url, dir) = text_book(&root).await;
        let meta = store.open_book(&book_url).await.unwrap().unwrap().meta;
        let chapter = meta.chapters[0].clone();
        let chapter_ref = chapter_ref_of(&book_url, &chapter);
        tokio::fs::write(
            dir.join("OEBPS").join(&chapter.href),
            "<html><body><p>漢<ruby>字<rt>じ</rt></ruby></p><svg><text>图</text></svg></body></html>",
        )
        .await
        .unwrap();

        let (_, _, _, _, unsupported) = chapter_document(&store, &book_url, &chapter_ref)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unsupported, vec!["注音", "SVG"]);

        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn chapter_image_is_written_registered_and_deduped() {
        let root = temp_root("chapter-image");
        let (store, book_url, dir) = text_book(&root).await;
        let meta = store.open_book(&book_url).await.unwrap().unwrap().meta;
        let chapter_ref = chapter_ref_of(&book_url, &meta.chapters[0]);
        let jpeg = jpeg_1x1();

        let (after, item, src) =
            add_chapter_image(&store, &book_url, &chapter_ref, meta.revision, &jpeg)
                .await
                .unwrap();
        assert_eq!(item.media_type, "image/jpeg");
        assert!(item.href.starts_with("images/"));
        assert!(item.href.ends_with(".jpg"));
        assert_eq!(src, format!("../{}", item.href));
        assert!(after.revision > meta.revision);
        assert!(dir.join("OEBPS").join(&item.href).is_file());
        let manifest = store
            .read_opf(&dir)
            .await
            .unwrap()
            .images
            .iter()
            .any(|i| i.href == item.href && i.id == item.id);
        assert!(manifest, "新插图必须登记进 OPF manifest");

        // 同一内容重复上传：复用条目，不再推进修订号。
        let (again, same, same_src) =
            add_chapter_image(&store, &book_url, &chapter_ref, after.revision, &jpeg)
                .await
                .unwrap();
        assert_eq!(again.revision, after.revision);
        assert_eq!(same.href, item.href);
        assert_eq!(same_src, src);

        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn cover_replaces_file_and_detects_format() {
        let root = temp_root("cover");
        let (store, book_url, dir) = text_book(&root).await;
        let meta = store.open_book(&book_url).await.unwrap().unwrap().meta;

        let (after, cover) =
            replace_cover(&store, &book_url, meta.revision, "image/jpeg", &jpeg_1x1())
                .await
                .unwrap();
        assert_eq!(cover.href, "images/cover.jpg");
        assert_eq!(cover.media_type, "image/jpeg");
        assert!(after.revision > meta.revision);
        assert!(dir.join("OEBPS/images/cover.jpg").is_file());

        // 非图片内容与未编译解码器的格式都必须拒绝，不能写进书目录。
        for bad in [b"<html>".as_slice(), PNG_1X1] {
            let err = replace_cover(&store, &book_url, after.revision, "image/jpeg", bad)
                .await
                .unwrap_err();
            assert!(matches!(err, EditError::BadRequest(_)));
        }

        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn comic_page_replacement_keeps_stem_and_updates_page() {
        let root = temp_root("page");
        let store = Store::at(root.join("library"));
        store.create_layout().unwrap();
        let book_url = "https://example.com/comic/edit";
        let dir = store.ensure_dirs(Tier::Temp, book_url).await.unwrap();
        let mut meta = comic::ComicMeta::new(book_url, "漫画");
        meta.chapters.push(comic::ComicChapter {
            id: "ch-0001".into(),
            title: "第一话".into(),
            url: Some("https://example.com/comic/edit/1".into()),
            is_volume: false,
            pages: vec![comic::ComicPage {
                href: "0001-001.webp".into(),
                mime: "image/webp".into(),
                width: Some(800),
                height: Some(1200),
                bytes: Some(3),
                source_url: None,
            }],
        });
        comic::write_meta(&dir, &meta).await.unwrap();
        tokio::fs::write(dir.join("0001-001.webp"), b"old")
            .await
            .unwrap();

        let revision = comic::read_meta(&dir, book_url).await.unwrap().revision;
        let (after, page) = replace_page(
            &store,
            book_url,
            "https://example.com/comic/edit/1",
            "0001-001.webp",
            revision,
            "image/webp",
            &jpeg_1x1(),
        )
        .await
        .unwrap();
        assert_eq!(page.href, "0001-001.jpg");
        assert_eq!(page.mime, "image/jpeg");
        assert_eq!(
            (page.width, page.height),
            (Some(1), Some(1)),
            "page={page:?}"
        );
        assert!(!dir.join("0001-001.webp").exists(), "旧扩展名文件应删除");
        assert!(dir.join("0001-001.jpg").is_file());
        assert_eq!(after.chapters[0].pages[0].href, "0001-001.jpg");

        std::fs::remove_dir_all(root).ok();
    }

    #[tokio::test]
    async fn comic_cover_can_be_chosen_from_existing_pages() {
        let root = temp_root("comic-cover");
        let store = Store::at(root.join("library"));
        store.create_layout().unwrap();
        let book_url = "https://example.com/comic/cover";
        let dir = store.ensure_dirs(Tier::Temp, book_url).await.unwrap();
        let jpeg = jpeg_1x1();
        for name in ["0000-001.jpg", "0001-001.jpg", "0001-002.jpg"] {
            tokio::fs::write(dir.join(name), &jpeg).await.unwrap();
        }
        let mut meta = comic::ComicMeta::new(book_url, "漫画");
        meta.chapters.push(comic::ComicChapter {
            id: "ch-0001".into(),
            title: "第一话".into(),
            url: Some("https://example.com/comic/cover/1".into()),
            is_volume: false,
            pages: ["0001-001.jpg", "0001-002.jpg"]
                .into_iter()
                .map(|href| comic::ComicPage {
                    href: href.into(),
                    mime: "image/jpeg".into(),
                    width: None,
                    height: None,
                    bytes: None,
                    source_url: None,
                })
                .collect(),
        });
        meta.cover = Some("0000-001.jpg".into());
        comic::write_meta(&dir, &meta).await.unwrap();
        comic::write_comic_info(&dir, &meta).await.unwrap();
        let revision = meta.revision;

        let (after, href) = set_comic_cover(&store, book_url, revision, "0001-002.jpg")
            .await
            .unwrap();
        assert_eq!(href, "0001-002.jpg");
        assert_eq!(after.cover.as_deref(), Some("0001-002.jpg"));
        assert!(!dir.join("0000-001.jpg").exists(), "旧独立封面应删除");
        let info = tokio::fs::read_to_string(dir.join(comic::COMIC_INFO_FILE))
            .await
            .unwrap();
        assert!(info.contains("<PageCount>2</PageCount>"));
        assert!(info.contains(r#"<Page Image="1" Type="FrontCover"/>"#));

        // 不存在的页必须拒绝，且不能改掉现有封面。
        let err = set_comic_cover(&store, book_url, after.revision, "0001-009.jpg")
            .await
            .unwrap_err();
        assert!(matches!(err, EditError::NotFound(_)));
        assert_eq!(
            comic::read_meta(&dir, book_url)
                .await
                .unwrap()
                .cover
                .as_deref(),
            Some("0001-002.jpg")
        );

        std::fs::remove_dir_all(root).ok();
    }
}
