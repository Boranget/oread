//! 元数据唯一权威：书目录里的 `content.opf` / `oread.json`。
//!
//! `library.db` 只保留馆藏状态（tier / 来源 / 时间 / 占用），不再存书名、
//! 作者等书目字段。所有元数据读取与写入都必须经过这里：
//!
//! ```text
//! 首次触碰（搜索/详情/目录/入馆） → ensure() 建骨架或补空字段
//! 管理员编辑                     → write_fields() 覆盖指定字段
//! 列表 / 搜索 / 采购单            → read() / title_of()，回退 index.db
//! ```
//!
//! 规则：
//! - 只补空字段和占位书名（空、等于 book_url、`未命名书籍`），绝不覆盖管理员改过的值；
//! - 目录不存在时按 seed 建一份最小但合法的书目录；
//! - 写入先落文件，再刷新 `index.db`；`library.db` 不参与元数据。

use std::collections::HashMap;
use std::io;

use sqlx::SqlitePool;

use super::{comic, edit, index, lock_book, OpfMeta, Store, Tier};
use crate::entities::Book;

/// 还没有真实书名时的占位标题。写进 OPF，而不是把 URL 当书名。
pub const UNTITLED: &str = "未命名书籍";

/// 首次触碰一本书时能拿到的种子元数据。
#[derive(Debug, Clone, Default)]
pub struct Seed {
    pub title: Option<String>,
    pub author: Option<String>,
    pub intro: Option<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub pubdate: Option<String>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub subjects: Vec<String>,
    pub isbn: Option<String>,
    pub is_comic: bool,
    /// 目录还不存在时用哪一层建骨架；缺省临时层。
    pub tier: Option<Tier>,
}

impl Seed {
    /// 从搜索/详情返回的 `Book` 转成种子。只带详情规则能给出的字段。
    pub fn from_book(b: &Book) -> Self {
        Self {
            title: b.name.clone(),
            author: b.author.clone(),
            intro: b.intro.clone(),
            is_comic: b.book_source_type == 2,
            ..Default::default()
        }
    }

    /// 书目录还不存在时使用的标题：真实书名优先，否则统一占位。
    pub fn skeleton_title(&self) -> String {
        match self.title.as_deref().map(str::trim) {
            Some(t) if !is_placeholder(t, "") => t.to_string(),
            _ => UNTITLED.to_string(),
        }
    }

    fn real_title(&self) -> Option<&str> {
        self.title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty() && *t != UNTITLED)
    }
}

/// 从书目录读出的元数据（与数据库无关）。
#[derive(Debug, Clone)]
pub struct FileMeta {
    pub book_url: String,
    pub title: String,
    pub author: Option<String>,
    pub intro: Option<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub pubdate: Option<String>,
    pub series: Option<String>,
    pub series_index: Option<f64>,
    pub subjects: Vec<String>,
    pub isbn: Option<String>,
    /// `text` / `comic`
    pub kind: &'static str,
    pub cover_url: Option<String>,
    pub revision: u64,
    pub chapter_count: i64,
}

impl FileMeta {
    /// 目录里仍然是占位书名（URL / 未命名）时返回 `None`。
    pub fn real_title(&self) -> Option<&str> {
        let t = self.title.trim();
        (!t.is_empty() && !is_placeholder(t, &self.book_url)).then_some(t)
    }
}

/// 书名是否是占位值：空、等于 book_url、或统一占位。
pub fn is_placeholder(title: &str, book_url: &str) -> bool {
    let t = title.trim();
    let url = book_url.trim();
    t.is_empty() || t == UNTITLED || (!url.is_empty() && t == url)
}

fn non_empty(v: &str) -> Option<&str> {
    let t = v.trim();
    (!t.is_empty()).then_some(t)
}

fn cover_url(book_id: &str, href: &str, revision: u64, comic_book: bool) -> String {
    if comic_book {
        comic::local_image_url_v(book_id, href, revision)
    } else {
        comic::local_image_url_v(book_id, &format!("OEBPS/{href}"), revision)
    }
}

/// 从馆藏索引取本地封面 URL（`oread-img://`）；目录不存在或没有封面时返回 `None`。
///
/// 书架/API 用它覆盖 `book_meta.cover_url` 里可能过期的远端地址：只要书目录里
/// 有封面（EPUB OPF / 漫画 `oread.json`），就优先用本地封面，避免展示会 403 或
/// 相对路径失效的书源原始地址。
pub async fn local_cover_url(store: &Store, book_url: &str) -> Option<String> {
    let index = index::shared(store.root()).await.ok()?;
    let row = index.get(book_url).await.ok().flatten()?;
    let href = row.cover_href?;
    let book_id = Store::book_id(book_url);
    Some(cover_url(
        &book_id,
        &href,
        row.revision,
        row.kind == "comic",
    ))
}

/// 读一本书的元数据：文字书读 OPF，漫画读 `oread.json`。
///
/// 只有空骨架（没有 OPF / 漫画元数据）时返回 `None`。
pub async fn read(store: &Store, book_url: &str) -> io::Result<Option<FileMeta>> {
    if let Some(opened) = store.open_book(book_url).await? {
        let m = opened.meta;
        let cover = m
            .cover
            .as_ref()
            .map(|c| cover_url(&Store::book_id(&m.book_url), &c.href, m.revision, false));
        return Ok(Some(FileMeta {
            book_url: m.book_url,
            title: m.title,
            author: m.author,
            intro: m.description,
            language: non_empty(&m.language).map(str::to_string),
            publisher: m.publisher,
            pubdate: m.pubdate,
            series: m.series,
            series_index: m.series_index,
            subjects: m.subjects,
            isbn: m.isbn,
            kind: "text",
            cover_url: cover,
            revision: m.revision,
            chapter_count: m.chapters.iter().filter(|c| !c.is_volume).count() as i64,
        }));
    }
    if let Some(opened) = store.open_comic(book_url).await? {
        let m = opened.meta;
        let cover = m
            .cover
            .as_deref()
            .map(|href| cover_url(&Store::book_id(&m.book_url), href, m.revision, true));
        return Ok(Some(FileMeta {
            book_url: m.book_url,
            title: m.title,
            author: m.author,
            intro: m.description,
            language: m.language,
            publisher: m.publisher,
            pubdate: m.pubdate,
            series: m.series,
            series_index: m.series_index,
            subjects: m.subjects,
            isbn: m.isbn,
            kind: "comic",
            cover_url: cover,
            revision: m.revision,
            chapter_count: m.chapters.iter().filter(|c| !c.is_volume).count() as i64,
        }));
    }
    Ok(None)
}

/// 只取书名：优先 `index.db`，索引缺行时读一次书目录。
pub async fn title_of(store: &Store, book_url: &str) -> Option<String> {
    if let Ok(index) = index::shared(store.root()).await {
        if let Ok(Some(row)) = index.get(book_url).await {
            if !is_placeholder(&row.title, book_url) {
                return Some(row.title);
            }
        }
    }
    read(store, book_url)
        .await
        .ok()
        .flatten()
        .and_then(|m| m.real_title().map(str::to_string))
}

/// 批量取书名，供采购单列表使用。返回 `book_url -> 书名`，不含占位值。
pub async fn titles(store: &Store, book_urls: &[String]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if book_urls.is_empty() {
        return out;
    }
    let mut missing: Vec<&String> = Vec::new();
    if let Ok(index) = index::shared(store.root()).await {
        for url in book_urls {
            match index.get(url).await {
                Ok(Some(row)) if !is_placeholder(&row.title, url) => {
                    out.insert(url.clone(), row.title);
                }
                _ => missing.push(url),
            }
        }
    } else {
        missing.extend(book_urls.iter());
    }
    for url in missing {
        if let Ok(Some(m)) = read(store, url).await {
            if let Some(t) = m.real_title() {
                out.insert(url.clone(), t.to_string());
            }
        }
    }
    out
}

/// 确保书目录存在并补上种子里的空字段。
///
/// 返回是否真的写了文件。已有真实书名/作者等字段不会被覆盖。
pub async fn ensure(store: &Store, book_url: &str, seed: &Seed) -> io::Result<bool> {
    let book_url = book_url.trim();
    if book_url.is_empty() {
        return Ok(false);
    }
    let _guard = lock_book(book_url).await;
    if let Some(opened) = store.open_book(book_url).await? {
        let mut meta = opened.meta;
        if !fill_text(&mut meta, seed, book_url) {
            return Ok(false);
        }
        meta.bump();
        store.write_nav(&opened.dir, &meta).await?;
        store.write_opf(&opened.dir, &meta).await?;
        index::sync_book(store, book_url).await;
        return Ok(true);
    }
    if let Some(opened) = store.open_comic(book_url).await? {
        let mut meta = opened.meta;
        if !fill_comic(&mut meta, seed, book_url) {
            return Ok(false);
        }
        meta.bump();
        comic::write_meta(&opened.dir, &meta).await?;
        comic::write_comic_info(&opened.dir, &meta).await?;
        index::sync_book(store, book_url).await;
        return Ok(true);
    }
    create_skeleton(store, book_url, seed).await?;
    Ok(true)
}

/// 建一份最小书目录：文字书写 OPF + 占位章，漫画写 `oread.json` + `ComicInfo.xml`。
async fn create_skeleton(store: &Store, book_url: &str, seed: &Seed) -> io::Result<()> {
    let tier = match store.find(book_url) {
        Some((tier, _)) => tier,
        None => seed.tier.unwrap_or(Tier::Temp),
    };
    let title = seed.skeleton_title();
    if seed.is_comic {
        let dir = store.dir_for(tier, book_url);
        tokio::fs::create_dir_all(&dir).await?;
        let mut meta = comic::ComicMeta::new(book_url, &title);
        fill_comic(&mut meta, seed, book_url);
        comic::write_meta(&dir, &meta).await?;
        comic::write_comic_info(&dir, &meta).await?;
    } else {
        let mut meta = OpfMeta::new(book_url, &title);
        fill_text(&mut meta, seed, book_url);
        store.ensure_skeleton(tier, &meta).await?;
    }
    index::sync_book(store, book_url).await;
    Ok(())
}

/// 管理员编辑：先确保目录存在，再按字段覆盖（允许清空）。
pub async fn write_fields(
    store: &Store,
    book_url: &str,
    seed: &Seed,
    fields: &edit::MetaFields,
) -> Result<(), edit::EditError> {
    // 目录不存在时先建骨架；编辑一本书不应该因为“还没打开过”失败。
    ensure(store, book_url, seed).await?;
    match edit::save_text_meta(store, book_url, fields).await {
        Ok(_) => Ok(()),
        Err(edit::EditError::NotFound(_)) => {
            edit::save_comic_meta(store, book_url, fields).await?;
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// 把文件里的标签/标识同步到 `library.db` 的扩展表（供搜索与详情展示）。
///
/// 扩展表是派生缓存：只由文件刷新，任何路径都不再反向覆盖书目录。
pub async fn sync_extras(pool: &SqlitePool, store: &Store, book_url: &str) -> anyhow::Result<()> {
    let Some(meta) = read(store, book_url).await? else {
        return Ok(());
    };
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM library_tags WHERE book_url = ?1")
        .bind(book_url)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM library_identifiers WHERE book_url = ?1")
        .bind(book_url)
        .execute(&mut *tx)
        .await?;
    for tag in &meta.subjects {
        let tag = tag.trim();
        if tag.is_empty() {
            continue;
        }
        sqlx::query("INSERT OR IGNORE INTO library_tags (book_url, tag) VALUES (?1, ?2)")
            .bind(book_url)
            .bind(tag)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(isbn) = meta
        .isbn
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sqlx::query(
            "INSERT OR IGNORE INTO library_identifiers (book_url, scheme, value) \
             VALUES (?1, 'isbn', ?2)",
        )
        .bind(book_url)
        .bind(isbn)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// 写入后统一刷新派生数据：索引 + 标签/标识缓存。
pub async fn after_write(pool: &SqlitePool, store: &Store, book_url: &str) {
    index::sync_book(store, book_url).await;
    if let Err(e) = sync_extras(pool, store, book_url).await {
        tracing::warn!(book = %book_url, error = %e, "sync metadata extras failed");
    }
}

fn fill_text(meta: &mut OpfMeta, seed: &Seed, book_url: &str) -> bool {
    let mut changed = false;
    if is_placeholder(&meta.title, book_url) {
        if let Some(title) = seed.real_title() {
            meta.title = title.to_string();
            changed = true;
        }
    }
    macro_rules! fill_opt {
        ($field:expr, $value:expr) => {
            if $field.as_deref().map(str::trim).unwrap_or("").is_empty() {
                if let Some(v) = $value.as_deref().and_then(non_empty) {
                    $field = Some(v.to_string());
                    changed = true;
                }
            }
        };
    }
    fill_opt!(meta.author, seed.author);
    fill_opt!(meta.description, seed.intro);
    fill_opt!(meta.publisher, seed.publisher);
    fill_opt!(meta.pubdate, seed.pubdate);
    fill_opt!(meta.series, seed.series);
    fill_opt!(meta.isbn, seed.isbn);
    if meta.series_index.is_none() {
        if let Some(index) = seed.series_index.filter(|v| v.is_finite() && *v >= 0.0) {
            meta.series_index = Some(index);
            changed = true;
        }
    }
    if meta.subjects.is_empty() && !seed.subjects.is_empty() {
        meta.subjects = clean_subjects(&seed.subjects);
        changed = true;
    }
    if meta.language.trim().is_empty() {
        if let Some(lang) = seed.language.as_deref().and_then(non_empty) {
            meta.language = lang.to_string();
            changed = true;
        }
    }
    changed
}

fn fill_comic(meta: &mut comic::ComicMeta, seed: &Seed, book_url: &str) -> bool {
    let mut changed = false;
    if is_placeholder(&meta.title, book_url) {
        if let Some(title) = seed.real_title() {
            meta.title = title.to_string();
            changed = true;
        }
    }
    macro_rules! fill_opt {
        ($field:expr, $value:expr) => {
            if $field.as_deref().map(str::trim).unwrap_or("").is_empty() {
                if let Some(v) = $value.as_deref().and_then(non_empty) {
                    $field = Some(v.to_string());
                    changed = true;
                }
            }
        };
    }
    fill_opt!(meta.author, seed.author);
    fill_opt!(meta.description, seed.intro);
    fill_opt!(meta.publisher, seed.publisher);
    fill_opt!(meta.pubdate, seed.pubdate);
    fill_opt!(meta.series, seed.series);
    fill_opt!(meta.isbn, seed.isbn);
    fill_opt!(meta.language, seed.language);
    if meta.series_index.is_none() {
        if let Some(index) = seed.series_index.filter(|v| v.is_finite() && *v >= 0.0) {
            meta.series_index = Some(index);
            changed = true;
        }
    }
    if meta.subjects.is_empty() && !seed.subjects.is_empty() {
        meta.subjects = clean_subjects(&seed.subjects);
        changed = true;
    }
    changed
}

fn clean_subjects(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in list {
        let tag = tag.trim();
        if tag.is_empty() {
            continue;
        }
        if !out.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
            out.push(tag.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_store::opf::OpfMeta;

    fn seed(title: Option<&str>, author: Option<&str>) -> Seed {
        Seed {
            title: title.map(str::to_string),
            author: author.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn placeholder_detection_covers_url_and_untitled() {
        assert!(is_placeholder("", "https://a"));
        assert!(is_placeholder(UNTITLED, "https://a"));
        assert!(is_placeholder("https://a", "https://a"));
        assert!(!is_placeholder("十日终焉", "https://a"));
        assert!(!is_placeholder("https://a", ""));
    }

    #[test]
    fn fill_replaces_only_placeholder_title() {
        let mut meta = OpfMeta::new("https://a", "https://a");
        assert!(fill_text(
            &mut meta,
            &seed(Some("十日终焉"), Some("杀虫队队员")),
            "https://a"
        ));
        assert_eq!(meta.title, "十日终焉");
        assert_eq!(meta.author.as_deref(), Some("杀虫队队员"));

        // 管理员改过的书名不会被后续抓取覆盖。
        let mut edited = OpfMeta::new("https://a", "我的书名");
        assert!(!fill_text(
            &mut edited,
            &seed(Some("别的书名"), None),
            "https://a"
        ));
        assert_eq!(edited.title, "我的书名");
    }

    #[test]
    fn fill_keeps_existing_fields() {
        let mut meta = OpfMeta::new("https://a", "书名");
        meta.author = Some("原作者".into());
        assert!(!fill_text(
            &mut meta,
            &seed(None, Some("新作者")),
            "https://a"
        ));
        assert_eq!(meta.author.as_deref(), Some("原作者"));
    }
}
