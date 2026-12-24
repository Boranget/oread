//! /k 的 shelf 部分（move-only 从 kindle.rs 拆出）。

use sqlx::SqlitePool;

use axum::extract::{Form, Query, State};
use axum::http::{header::SET_COOKIE, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;

use crate::auth::{self, AuthUser, UserDb};
use crate::entities::{BookChapter, BookSource};
use crate::error::{AppError, AppResult};
use crate::library_query::LibraryRepo;
use crate::models::BookshelfItem;
use crate::routes::bookshelf::{dedup_shelf, SHELF_LIST_SQL};
use crate::state::AppState;

use super::kindle_pages::{
    empty_shelf, err_to_page, esc, fit_px, page, qenc, qlink, remember_fs, resolve_fs, shelf_grid,
    shelf_header, shelf_pager, toc_bg_html, toc_pager, visible_chapters, with_vp,
};
use super::kindle_vp::toc_page_size;
use super::{load_book_meta, vp_of, FsQ, LoginQ, TocQ};

/// 目录：与 SPA / 后台 worker 共用 [`crate::service::toc::load_toc`]；
/// `/k` 策略为 TTL 缓存 + 旧目录降级、不套替换规则、不补分卷，
/// 目录即书命中时合成馆藏书源并把类型校正为漫画/正文。
pub(super) async fn ensure_chapters(
    s: &AppState,
    db: &SqlitePool,
    source_url: &str,
    book_url: &str,
) -> AppResult<(BookSource, Vec<BookChapter>)> {
    crate::service::toc::load_toc(
        s,
        db,
        source_url,
        book_url,
        crate::service::toc::TocPolicy::kindle(),
    )
    .await
}

// ---------------- 登录 / 注销 ----------------

pub(super) async fn login_form(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Response {
    let num = |k: &str| q.get(k).and_then(|v| v.parse::<i64>().ok());
    let vp = vp_of(&s, &headers, num("vw"), num("vh"));
    let err = if q.get("err").map(|v| v == "1").unwrap_or(false) {
        format!(
            "<p style=\"font-size:{f24}px;line-height:{l36}px;color:#333;margin-top:{mt}px\">账号或密码错误，请重试</p>",
            f24 = vp.px(24),
            l36 = vp.px(36),
            mt = vp.len(16)
        )
    } else {
        String::new()
    };
    // 一栏到底的卡片：标签在上、输入框占满卡片内容宽，窄屏与 Kindle 共用同一套结构。
    // 卡片宽度：手机用版心内容宽（318），Kindle 用 720，居中放置，任何视口都不横向溢出。
    let card_w = if vp.narrow() {
        vp.content_w()
    } else {
        vp.len(720)
    };
    let card_pad = vp.len(40).max(vp.pad());
    let field = format!(
        "font-size:{f}px;height:{h}px;line-height:{h}px;border:1px solid #000;padding:0 {pad}px;background:#fff;color:#000;font-family:serif;width:100%",
        f = vp.px(26),
        h = vp.tap(64),
        pad = vp.px(14)
    );
    let label = format!(
        "font-size:{f}px;line-height:{l}px;color:#333",
        f = vp.px(22),
        l = vp.px(34)
    );
    let btn_h = vp.tap(72);
    let btn_w = if vp.narrow() {
        "100%".to_string()
    } else {
        format!("{}px", vp.len(240))
    };
    let btn = format!(
        "font-size:{f}px;height:{h}px;line-height:{h}px;border:1px solid #000;background:#000;color:#fff;padding:0 {pad}px;font-family:serif;width:{bw}",
        f = vp.px(26),
        h = btn_h,
        pad = vp.px(14),
        bw = btn_w
    );
    let gap = vp.len(10);
    let row_gap = vp.len(24);
    let err_html = if err.is_empty() {
        String::new()
    } else {
        format!(
            "<div style=\"font-size:{f}px;line-height:{l}px;color:#000;border-left:{bw}px solid #000;padding-left:{pl}px;margin-bottom:{mb}px\">{err}</div>",
            f = vp.px(22),
            l = vp.px(34),
            bw = vp.len(6).max(3),
            pl = vp.px(14),
            mb = vp.len(24),
            err = err
        )
    };
    page(
        "登录",
        2,
        &format!(
            "<div style=\"padding:{pad}px\">\
             <div style=\"text-align:center;margin-top:{top}px\">\
             <div style=\"font-size:{bf}px;line-height:{bl}px;font-weight:700;letter-spacing:{ls}px\">Boranlib</div>\
             <div style=\"font-size:{sf}px;line-height:{sl}px;color:#555;margin-top:{smt}px\">个人图书馆 · Kindle 极简阅读</div></div>\
             <form method=\"post\" action=\"/k/login\">\
             <table width=\"{cw}\" align=\"center\" cellpadding=\"0\" cellspacing=\"0\" style=\"margin-top:{cmt}px;border:1px solid #000\">\
             <tr><td style=\"padding:{cp}px\">\
             <table width=\"100%\" cellpadding=\"0\" cellspacing=\"0\">\
             <tr><td>{err}</td></tr>\
             <tr><td style=\"{label}\">账号</td></tr>\
             <tr><td style=\"padding-top:{gap}px\"><input type=\"text\" name=\"username\" autocomplete=\"username\" style=\"{field}\"></td></tr>\
             <tr><td style=\"{label};padding-top:{row_gap}px\">密码</td></tr>\
             <tr><td style=\"padding-top:{gap}px\"><input type=\"password\" name=\"password\" autocomplete=\"current-password\" style=\"{field}\"></td></tr>\
             <tr><td style=\"padding-top:{row_gap}px\"><input type=\"submit\" value=\"登录\" style=\"{btn}\"></td></tr>\
             </table></td></tr></table></form>\
             <div style=\"text-align:center;margin-top:{fmt}px;font-size:{ff}px;line-height:{fl}px;color:#555\">没有账号？请联系管理员开通。</div>\
             </div>",
            pad = vp.pad(),
            top = if vp.narrow() { vp.len(56) } else { vp.len(160) },
            bf = vp.px(52),
            bl = vp.px(64),
            ls = vp.len(2),
            sf = vp.px(24),
            sl = vp.px(36),
            smt = vp.len(8),
            cw = card_w,
            cmt = if vp.narrow() { vp.len(32) } else { vp.len(56) },
            cp = card_pad,
            label = label,
            field = field,
            btn = btn,
            gap = gap,
            row_gap = row_gap,
            err = err_html,
            fmt = vp.len(36),
            ff = vp.px(20),
            fl = vp.px(30)
        ),
        vp,
    )
}

pub(super) async fn login_post(
    State(s): State<AppState>,
    headers: HeaderMap,
    Form(q): Form<LoginQ>,
) -> Response {
    // 与 Web 登录共用同一认证用例；禁用账号与普通账号一样失败（不泄漏具体原因）
    let user = match auth::authenticate(&s.shared, &q.username, &q.password).await {
        Ok(user) => user,
        Err(_) => {
            let mut res = Response::new(axum::body::Body::empty());
            *res.status_mut() = StatusCode::SEE_OTHER;
            res.headers_mut().insert(
                axum::http::header::LOCATION,
                HeaderValue::from_static("/k/login?err=1"),
            );
            return res;
        }
    };
    let token = match auth::create_token_days(
        user.id,
        &user.username,
        &user.role,
        user.token_version,
        &s.cfg.jwt_secret,
        30,
    ) {
        Ok(t) => t,
        Err(e) => return err_to_page(e, vp_of(&s, &headers, None, None)),
    };
    let cookie = format!(
        "k_session={}; Path=/; HttpOnly; Max-Age={}; SameSite=Lax",
        token,
        60 * 60 * 24 * 30
    );
    let mut res = Response::new(axum::body::Body::empty());
    *res.status_mut() = StatusCode::SEE_OTHER;
    res.headers_mut()
        .insert(axum::http::header::LOCATION, HeaderValue::from_static("/k"));
    res.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie).unwrap_or(HeaderValue::from_static("")),
    );
    res
}

pub(super) async fn logout() -> Response {
    let mut res = Response::new(axum::body::Body::empty());
    *res.status_mut() = StatusCode::SEE_OTHER;
    res.headers_mut().insert(
        axum::http::header::LOCATION,
        HeaderValue::from_static("/k/login"),
    );
    res.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_static("k_session=; Path=/; HttpOnly; Max-Age=0"),
    );
    res
}

// ---------------- 书架 ----------------

/// `/k` 书架只展示永久馆藏（借阅关系）。
///
/// `bookshelf` 里可能残留旧版「加入书架」产生的试读行或已移出馆藏的行；
/// 这些书没有馆藏目录，点开也读不到正文，不能出现在 Kindle 书架上。
/// 读取馆藏失败时保留原列表，宁可多显示也不把书架清空。
pub(super) async fn retain_collection_books(rows: &mut Vec<BookshelfItem>, repo: &dyn LibraryRepo) {
    let ids: Vec<String> = rows.iter().map(|r| r.book_id.clone()).collect();
    let Ok(books) = repo.books_by_urls(&ids).await else {
        return;
    };
    rows.retain(|r| {
        books
            .get(&r.book_id)
            .is_some_and(|b| b.tier == crate::library::TIER_COLLECTION)
    });
}

pub(super) async fn shelf(
    State(s): State<AppState>,
    u: AuthUser,
    db: UserDb,
    headers: HeaderMap,
    Query(q): Query<FsQ>,
) -> Response {
    let vp = vp_of(&s, &headers, q.vw, q.vh);
    let (fs, explicit) = resolve_fs(&headers, q.fs);
    let mut rows: Vec<BookshelfItem> = match sqlx::query_as::<_, BookshelfItem>(SHELF_LIST_SQL)
        .fetch_all(&db.0)
        .await
    {
        Ok(r) => r,
        Err(e) => return err_to_page(AppError::Sqlx(e), vp),
    };
    // 同一本书可能从不同书源加入（book_id 不同）：书架只保留一条。
    dedup_shelf(&mut rows);
    // 与 SPA 书架同口径：只列永久馆藏。
    retain_collection_books(&mut rows, &*s.library_repo).await;
    // 书目录里有封面就优先用本地 `oread-img://`，不依赖 DB 里可能过期的远端地址。
    let store = s.store();
    for row in rows.iter_mut() {
        if let Some(local) = crate::library_store::meta::local_cover_url(&store, &row.book_id).await
        {
            row.cover = Some(local);
        }
    }

    let total_books = rows.len();
    // 封面网格：列数/封面尺寸/行高都由视口宽高实算（1072 宽约 5 列、每页 10–15 本）
    let grid = vp.shelf_grid();
    let per_page = grid.per_page.max(1);
    let t_pages = total_books.div_ceil(per_page).max(1);
    let sp = q.sp.unwrap_or(1).clamp(1, t_pages as i64) as usize;
    let start = (sp - 1) * per_page;
    let end = (start + per_page).min(total_books);
    let list = if rows.is_empty() {
        format!(
            "<div style=\"margin-left:{pad}px\">{empty}</div>",
            pad = vp.pad(),
            empty = empty_shelf(fs, vp)
        )
    } else {
        shelf_grid(&rows[start..end], &grid, fs, vp)
    };

    let prev = if sp > 1 {
        Some(with_vp(&format!("/k?fs={}&sp={}", fs, sp - 1), vp))
    } else {
        None
    };
    let next = if sp < t_pages {
        Some(with_vp(&format!("/k?fs={}&sp={}", fs, sp + 1), vp))
    } else {
        None
    };
    let pager = shelf_pager(prev.as_deref(), next.as_deref(), sp, t_pages as usize, vp);
    let stage = format!(
        "<div id=\"k-shelf\" style=\"position:absolute;top:0;left:0;right:0;bottom:0;overflow:hidden\">{head}{list}{pager}</div>",
        head = shelf_header(&u.username, total_books, vp),
        list = list,
        pager = pager
    );
    let mut res = page("书架", fs, &stage, vp);
    if explicit {
        remember_fs(&mut res, fs);
    }
    res
}

// ---------------- 目录 ----------------

pub(super) async fn toc(
    State(s): State<AppState>,
    _u: AuthUser,
    db: UserDb,
    headers: HeaderMap,
    Query(q): Query<TocQ>,
) -> Response {
    let vp = vp_of(&s, &headers, q.vw, q.vh);
    let (fs, explicit) = resolve_fs(&headers, q.fs);
    let (_source, chapters) = match ensure_chapters(&s, &db.0, &q.source, &q.book).await {
        Ok(v) => v,
        Err(e) => return err_to_page(e, vp),
    };
    // 分卷标题不是可读章节：目录不展示、不计入总数与分页。
    // 保留 `BookChapter.index`（原始下标），链接仍按原 index 生成，/k/read 才能对得上。
    let visible = visible_chapters(&chapters);
    let total = visible.len() as i64;
    // 目录抽屉单列：每页行数按「可用高 − 书名行 − 翻页条」实算。
    let toc_page = toc_page_size(vp);
    let t_pages = ((total + toc_page as i64 - 1) / toc_page as i64).max(1);
    let tp = q.tp.unwrap_or(1).clamp(1, t_pages);
    let start = ((tp - 1) * toc_page as i64) as usize;
    let end = (start + toc_page).min(visible.len());
    let name = load_book_meta(&s.store(), &s.library, &db.0, &q.book)
        .await
        .ok()
        .flatten()
        .and_then(|b| b.name)
        .unwrap_or_else(|| "目录".into());

    let read_back = qlink(
        &format!(
            "/k/read?book={}&source={}&ch={}&p={}",
            qenc(&q.book),
            qenc(&q.source),
            q.ch.unwrap_or(0),
            q.p.unwrap_or(1)
        ),
        fs,
        vp,
    );
    // 左栏淡化正文：只读本地已落库内容，缺失就留白（不为了背景去回源）。
    let bg_text = if let Some(ch_idx) = q.ch {
        if let Some(c) = visible.iter().find(|c| c.index == ch_idx) {
            match crate::ebook_source::load_dir_content(&s.store(), &s.library, &q.book, &c.url)
                .await
            {
                Ok(Some(c)) => c
                    .content
                    .as_deref()
                    .map(boranlib_ebook::html::to_text)
                    .unwrap_or_default(),
                _ => String::new(),
            }
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let panel_w = vp.toc_panel_w();
    let left_w = vp.w.saturating_sub(panel_w);
    let head_h = vp.toc_head_h();
    let btn_h = vp.tap(64);
    let bottom_href = qlink(
        &format!(
            "/k/toc?book={}&source={}&tp={}&ch={}&p={}",
            qenc(&q.book),
            qenc(&q.source),
            t_pages,
            q.ch.unwrap_or(-1),
            q.p.unwrap_or(1)
        ),
        fs,
        vp,
    );
    // 抽屉顶部：书名 + 右对齐黑底「去底部」。
    let name_px = panel_w.saturating_sub(vp.pad() * 2 + vp.len(200));
    let head_name = fit_px(&name, name_px, vp.px(30), vp.px(15));
    let head = format!(
        "<div id=\"k-toc-head\" style=\"height:{hh}px;padding:0 {pad}px;white-space:nowrap;overflow:hidden\">\
         <table width=\"100%\" height=\"{hh}\" cellpadding=\"0\" cellspacing=\"0\" style=\"table-layout:fixed\"><tr>\
         <td align=\"left\" valign=\"middle\" style=\"font-size:{nf}px;font-weight:700;overflow:hidden\">{name}</td>\
         <td align=\"right\" valign=\"middle\" width=\"{bw}px\"><a href=\"{bh}\" style=\"display:inline-block;height:{btn}px;line-height:{btn}px;padding:0 {bp}px;background:#000;color:#fff;font-size:{bf}px\">去底部</a></td>\
         </tr></table></div>",
        hh = head_h,
        pad = vp.pad(),
        nf = vp.px(30),
        name = esc(&head_name),
        bw = vp.len(200),
        bh = bottom_href,
        btn = btn_h,
        bp = vp.px(24),
        bf = vp.px(24)
    );

    // 单列章节行：整行一条细分隔线；当前章反色（黑底白字）。
    let row_h = vp.toc_row_h();
    let title_px = panel_w.saturating_sub(vp.pad() * 2);
    let mut rows = String::new();
    for c in &visible[start..end] {
        let href = qlink(
            &format!(
                "/k/read?book={}&source={}&ch={}&p=1",
                qenc(&q.book),
                qenc(&q.source),
                c.index
            ),
            fs,
            vp,
        );
        let title = fit_px(
            c.title.as_deref().unwrap_or("未命名章节"),
            title_px,
            vp.px(28),
            vp.px(14),
        );
        let cur = q.ch.map(|x| x == c.index).unwrap_or(false);
        let (bg, fg) = if cur {
            ("#000", "#fff")
        } else {
            ("#fff", "#000")
        };
        rows.push_str(&format!(
            "<tr><td height=\"{rh}\" style=\"border-bottom:1px solid #ccc;background:{bg};padding:0 {pad}px;white-space:nowrap;overflow:hidden\"><a href=\"{href}\" style=\"display:block;height:{rh}px;line-height:{rh}px;color:{fg};font-size:{f}px\">{title}</a></td></tr>",
            rh = row_h,
            bg = bg,
            fg = fg,
            pad = vp.pad(),
            href = href,
            f = vp.px(28),
            title = esc(&title)
        ));
    }
    let list = format!(
        "<div id=\"k-toc-list\" style=\"position:absolute;top:{hh}px;left:0;right:0;bottom:{ph}px;overflow:hidden\"><table width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" style=\"table-layout:fixed\">{rows}</table></div>",
        hh = head_h,
        ph = vp.pager_h(),
        rows = rows
    );

    let prev = if tp > 1 {
        Some(qlink(
            &format!(
                "/k/toc?book={}&source={}&tp={}&ch={}&p={}",
                qenc(&q.book),
                qenc(&q.source),
                tp - 1,
                q.ch.unwrap_or(-1),
                q.p.unwrap_or(1)
            ),
            fs,
            vp,
        ))
    } else {
        None
    };
    let next = if tp < t_pages {
        Some(qlink(
            &format!(
                "/k/toc?book={}&source={}&tp={}&ch={}&p={}",
                qenc(&q.book),
                qenc(&q.source),
                tp + 1,
                q.ch.unwrap_or(-1),
                q.p.unwrap_or(1)
            ),
            fs,
            vp,
        ))
    } else {
        None
    };
    let pager = toc_pager(prev.as_deref(), next.as_deref(), vp);

    // 左栏淡化正文 + 整块返回热区；右侧白色抽屉面板。
    // 窄屏左侧只剩一条 44px 返回带，不再塞正文，避免出现半列碎字。
    let bg_txt = if left_w >= vp.len(120) {
        toc_bg_html(&bg_text, fs, vp)
    } else {
        String::new()
    };
    let bg = format!(
        "<div id=\"k-toc-bg\" style=\"position:absolute;top:0;left:0;width:{lw}px;height:{lh}px;padding:0 {pad}px;overflow:hidden;color:#ccc\">{txt}</div>",
        lw = left_w,
        lh = vp.layout_h(),
        pad = vp.pad(),
        txt = bg_txt
    );
    let back = if left_w > 0 {
        format!(
            "<a href=\"{href}\" style=\"position:absolute;top:0;left:0;width:{lw}px;height:{lh}px;display:block;z-index:2\"></a>",
            href = read_back,
            lw = left_w,
            lh = vp.layout_h()
        )
    } else {
        String::new()
    };
    let panel = format!(
        "<div id=\"k-toc-panel\" style=\"position:absolute;top:0;right:0;width:{pw}px;height:{lh}px;background:#fff;border-left:1px solid #000;z-index:3\">{head}{list}{pager}</div>",
        pw = panel_w,
        lh = vp.layout_h(),
        head = head,
        list = list,
        pager = pager
    );
    let body = format!(
        "<div id=\"k-toc\" style=\"position:absolute;top:0;left:0;right:0;bottom:0;overflow:hidden;background:#fff\">{bg}{back}{panel}</div>",
        bg = bg,
        back = back,
        panel = panel
    );

    let mut res = page(&name, fs, &body, vp);
    if explicit {
        remember_fs(&mut res, fs);
    }
    res
}
