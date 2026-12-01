//! 馆藏正文体检 / 净化：把替换规则从「阅读时输出」改为「落库文件维护」。
//!
//! 管理员勾选规则与书籍后，先扫描 XHTML 章节里的命中，再决定是否写回书目录。
//! 写入复用 `library_store::files` 的原子写、OPF 修订号推进与索引同步。

use std::collections::HashSet;

use axum::{extract::State, routing::post, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::{ensure_admin, AuthUser, UserDb};
use crate::entities::ReplaceRule;
use crate::error::{AppError, AppResult};
use crate::library_store::files::{self, FileKind, PurifyRule};
use crate::routes::{replace, AppState};

const MAX_BOOKS: usize = 50;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/library/content/scan", post(scan))
        .route("/api/library/content/clean", post(clean))
}

#[derive(Deserialize)]
struct ContentReq {
    #[serde(default, alias = "book_ids")]
    book_urls: Vec<String>,
    #[serde(default)]
    rule_ids: Option<Vec<i64>>,
}

#[derive(Serialize)]
struct RuleResult {
    id: Option<i64>,
    name: String,
    hits: usize,
    changed_files: Vec<String>,
    error: Option<String>,
}

#[derive(Serialize)]
struct Sample {
    rule: String,
    path: String,
    line: usize,
    text: String,
    matched: String,
    replacement: String,
}

#[derive(Serialize)]
struct BookResult {
    book_url: String,
    name: String,
    hits: usize,
    applied: bool,
    revision: u64,
    changed_files: Vec<String>,
    rules: Vec<RuleResult>,
    samples: Vec<Sample>,
    truncated: bool,
    error: Option<String>,
}

async fn scan(
    State(s): State<AppState>,
    u: AuthUser,
    db: UserDb,
    Json(q): Json<ContentReq>,
) -> AppResult<Json<Value>> {
    run(s, u, db, q, true).await
}

async fn clean(
    State(s): State<AppState>,
    u: AuthUser,
    db: UserDb,
    Json(q): Json<ContentReq>,
) -> AppResult<Json<Value>> {
    run(s, u, db, q, false).await
}

async fn run(
    s: AppState,
    u: AuthUser,
    db: UserDb,
    q: ContentReq,
    dry_run: bool,
) -> AppResult<Json<Value>> {
    ensure_admin(&u)?;
    let mut urls: Vec<String> = Vec::new();
    for raw in q.book_urls {
        let url = raw.trim();
        if url.is_empty() || urls.iter().any(|x| x == url) {
            continue;
        }
        urls.push(url.to_string());
    }
    if urls.is_empty() {
        return Err(AppError::BadRequest("请至少选择一本书".into()));
    }
    if urls.len() > MAX_BOOKS {
        return Err(AppError::BadRequest(format!(
            "一次最多处理 {MAX_BOOKS} 本书"
        )));
    }

    let id_set: Option<HashSet<i64>> = q.rule_ids.map(|v| v.into_iter().collect());
    let all_rules = replace::active_rules(&db.0).await;
    if all_rules.is_empty() {
        return Err(AppError::BadRequest(
            "没有已启用的替换规则，请先新建或启用规则".into(),
        ));
    }

    let store = s.store();
    let mut books = Vec::with_capacity(urls.len());
    for url in urls {
        books.push(run_book(&s, &store, &url, &all_rules, id_set.as_ref(), dry_run).await);
    }
    Ok(Json(json!({
        "ok": true,
        "dry_run": dry_run,
        "books": books,
    })))
}

async fn run_book(
    s: &AppState,
    store: &crate::library_store::Store,
    book_url: &str,
    all_rules: &[ReplaceRule],
    id_set: Option<&HashSet<i64>>,
    dry_run: bool,
) -> BookResult {
    let status: Result<Option<(Option<String>, i64)>, sqlx::Error> =
        sqlx::query_as("SELECT origin, book_source_type FROM library_books WHERE book_url = ?1")
            .bind(book_url)
            .fetch_optional(&s.library)
            .await;
    let (origin, source_type) = match status {
        Ok(Some(row)) => row,
        Ok(None) => return err_book(book_url, String::new(), "书不在馆藏库中"),
        Err(e) => return err_book(book_url, String::new(), format!("读取书籍信息失败：{e}")),
    };
    let file = crate::library_store::meta::read(store, book_url)
        .await
        .ok()
        .flatten();
    let name = file
        .as_ref()
        .and_then(|m| m.real_title())
        .unwrap_or(crate::library_store::meta::UNTITLED)
        .to_string();
    let kind = file.as_ref().map(|m| m.kind);
    let origin = origin.unwrap_or_default();
    if source_type == 2 || kind == Some("comic") {
        return err_book(book_url, name, "漫画没有可净化的文字正文");
    }

    let (opf, files) = match files::list_files(store, book_url).await {
        Ok(v) => v,
        Err(e) => return err_book(book_url, name, e.to_string()),
    };
    let paths: Vec<String> = files
        .into_iter()
        .filter(|f| f.kind == FileKind::Text)
        .map(|f| f.path)
        .filter(|p| (p.ends_with(".xhtml") || p.ends_with(".html")) && !p.ends_with("/nav.xhtml"))
        .collect();
    if paths.is_empty() {
        return err_book(book_url, name, "书目录里没有可净化的 XHTML 章节");
    }

    let mut rules = Vec::new();
    for r in all_rules {
        if !rule_applies(r, &name, &origin) {
            continue;
        }
        if let Some(set) = id_set {
            match r.id {
                Some(id) if set.contains(&id) => {}
                _ => continue,
            }
        }
        rules.push(PurifyRule {
            id: r.id,
            name: r.name.clone().unwrap_or_else(|| r.pattern.clone()),
            pattern: r.pattern.clone(),
            replacement: r.replacement.clone(),
            regex: r.is_regex,
        });
    }
    if rules.is_empty() {
        return err_book(book_url, name, "没有适用于该书的正文规则");
    }

    match files::purify_all(store, book_url, opf.revision, &rules, Some(&paths), dry_run).await {
        Ok(out) => BookResult {
            book_url: book_url.to_string(),
            name,
            hits: out.total,
            applied: out.applied,
            revision: out.revision,
            changed_files: out.changed_files,
            rules: out
                .rules
                .into_iter()
                .map(|r| RuleResult {
                    id: r.id,
                    name: r.name,
                    hits: r.hits,
                    changed_files: r.changed_files,
                    error: r.error,
                })
                .collect(),
            samples: out
                .hits
                .into_iter()
                .map(|h| Sample {
                    rule: h.rule,
                    path: h.path,
                    line: h.line,
                    text: h.text,
                    matched: h.matched,
                    replacement: h.replacement,
                })
                .collect(),
            truncated: out.truncated,
            error: None,
        },
        Err(e) => err_book(book_url, name, e.to_string()),
    }
}

fn rule_applies(rule: &ReplaceRule, book: &str, origin: &str) -> bool {
    if !rule.is_enabled || !rule.scope_content || rule.pattern.trim().is_empty() {
        return false;
    }
    if let Some(scope) = rule.scope.as_deref() {
        if !scope.trim().is_empty() && !replace::scope_hit(&rule.scope, book, origin) {
            return false;
        }
    }
    !replace::scope_hit(&rule.exclude_scope, book, origin)
}

fn err_book(book_url: &str, name: String, msg: impl Into<String>) -> BookResult {
    BookResult {
        book_url: book_url.to_string(),
        name,
        hits: 0,
        applied: false,
        revision: 0,
        changed_files: Vec::new(),
        rules: Vec::new(),
        samples: Vec::new(),
        truncated: false,
        error: Some(msg.into()),
    }
}
