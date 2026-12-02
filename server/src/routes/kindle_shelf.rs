//! /k 的 shelf 部分（move-only 从 kindle.rs 拆出）。

use super::*;

/// 目录（带缓存）：先读 library_chapters，miss 则 book_info 补 toc_url 后抓目录并落库
pub(super) async fn ensure_chapters(
    s: &AppState,
    db: &SqlitePool,
    source_url: &str,
    book_url: &str,
) -> AppResult<(BookSource, Vec<BookChapter>)> {
    // 目录即书：OPF spine / oread.json 是权威目录，命中后不再看缓存表、也不回源。
    // 书源可能已失效或根本不存在（本地馆藏），这时合成一个「馆藏」书源。
    if let Ok(Some(chapters)) = crate::ebook_source::load_dir_toc(&s.store(), book_url).await {
        if !chapters.is_empty() {
            let comic = matches!(s.store().open_comic(book_url).await, Ok(Some(_)));
            let mut source = load_source(&s.shared, source_url)
                .await
                .unwrap_or_else(|_| BookSource {
                    book_source_url: source_url.to_string(),
                    book_source_name: "馆藏".into(),
                    book_source_type: if comic { 2 } else { 1 },
                    ..Default::default()
                });
            // 阅读页按书源类型选漫画/正文路径；以目录实际形态为准。
            source.book_source_type = if comic { 2 } else { 1 };
            return Ok((source, chapters));
        }
    }
    let source = load_source(&s.shared, source_url).await?;
    if let Some(chaps) = load_cached_chapters(&s.library, book_url, s.cfg.toc_ttl_secs).await? {
        // 老库只有 DB 目录：顺手建出书目录，后续 /k 正文才能落盘。
        if let Err(err) =
            crate::library_store::write::sync_toc(&s.library, &s.store(), book_url, &chaps).await
        {
            tracing::warn!(book = %book_url, error = %err, "sync cached toc to book dir failed");
        }
        return Ok((source, chaps));
    }
    let mut book = Book {
        book_url: book_url.to_string(),
        origin: Some(source.book_source_url.clone()),
        origin_name: Some(source.book_source_name.clone()),
        book_source_type: source.book_source_type,
        ..Default::default()
    };
    if let Some(m) = load_book_meta(&s.store(), &s.library, db, book_url).await? {
        book.toc_url = m.toc_url;
    }
    // 补详情拿 tocUrl（字面量 URL 的情况也要先走 book_info）
    web_book::book_info(&source, &mut book).await?;
    save_book_meta(&s.store(), &s.library, db, &book).await?;
    let chapters = web_book::chapter_list(&source, &book).await?;
    save_chapters(&s.library, book_url, &chapters).await?;
    if let Err(err) =
        crate::library_store::write::sync_toc(&s.library, &s.store(), book_url, &chapters).await
    {
        tracing::warn!(book = %book_url, error = %err, "sync toc to book dir failed");
    }
    Ok((source, chapters))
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
    // 窄屏（手机）：标签在上、输入框占满整行；宽屏（Kindle）：标签左置、输入框占满剩余宽度。
    // 表格宽度取版心内容宽，任何视口都不会横向溢出。
    let cw = vp.content_w();
    let field = format!(
        "font-size:{f24}px;height:{h}px;border:1px solid #000;padding:0 {pad}px;font-family:serif",
        f24 = vp.px(28),
        h = vp.tap(56),
        pad = vp.px(12)
    );
    let label_h = vp.tap(40);
    let row_h = vp.tap(76);
    let btn_h = vp.tap(88);
    let form = if vp.narrow() {
        format!(
            "<table width=\"{cw}\" cellpadding=\"0\" cellspacing=\"0\" style=\"margin-top:{mt}px\">\
             <tr><td height=\"{label_h}\" style=\"font-size:{f24}px\">账号</td></tr>\
             <tr><td><input type=\"text\" name=\"username\" style=\"{field};width:100%\"></td></tr>\
             <tr><td height=\"{label_h}\" style=\"font-size:{f24}px\">密码</td></tr>\
             <tr><td><input type=\"password\" name=\"password\" style=\"{field};width:100%\"></td></tr>\
             <tr><td height=\"{btn_h}\"><input type=\"submit\" value=\"登录\" style=\"{field};width:100%;background:#fff;color:#000\"></td></tr>\
             </table>",
            mt = vp.len(24),
            f24 = vp.px(24)
        )
    } else {
        format!(
            "<table width=\"{cw}\" cellpadding=\"0\" cellspacing=\"0\" style=\"margin-top:{mt}px\">\
             <tr><td width=\"{label_w}\" height=\"{row_h}\" style=\"font-size:{f24}px\">账号</td>\
             <td><input type=\"text\" name=\"username\" style=\"{field};width:100%\"></td></tr>\
             <tr><td height=\"{row_h}\" style=\"font-size:{f24}px\">密码</td>\
             <td><input type=\"password\" name=\"password\" style=\"{field};width:100%\"></td></tr>\
             <tr><td height=\"{btn_h}\"></td>\
             <td><input type=\"submit\" value=\"登录\" style=\"{field};width:{btn_w}px;background:#fff;color:#000\"></td></tr>\
             </table>",
            mt = vp.len(24),
            label_w = vp.len(120),
            f24 = vp.px(24),
            btn_w = vp.len(240)
        )
    };
    page(
        "登录",
        2,
        &format!(
            "{head}\
             <div style=\"padding:{pad}px\">\
             <p style=\"font-size:{f20}px;line-height:{l32}px;color:#555\">Kindle 极简阅读 · 请用网页端账号登录</p>\
             <p style=\"font-size:{f20}px;line-height:{l32}px;color:#555\">没有账号请先在电脑浏览器打开主站注册。</p>{err}\
             <form method=\"post\" action=\"/k/login\">{form}</form></div>",
            head = page_head("登录", vp),
            pad = vp.pad(),
            f20 = vp.px(20),
            l32 = vp.px(32),
            err = err
        ),
        vp,
    )
}

pub(super) async fn login_post(
    State(s): State<AppState>,
    headers: HeaderMap,
    Form(q): Form<LoginQ>,
) -> Response {
    let row: Option<(i64, String, String, i64, i64)> = sqlx::query_as(
        "SELECT id, password_hash, role, disabled, token_version FROM users WHERE username = ?",
    )
    .bind(&q.username)
    .fetch_optional(&s.shared)
    .await
    .unwrap_or_default();
    // 禁用账号与普通账号一样登录失败（不泄漏具体原因）
    let ok = match row {
        Some((_, ref hash, _, disabled, _)) => {
            disabled == 0 && bcrypt::verify(&q.password, hash).unwrap_or(false)
        }
        None => false,
    };
    if !ok {
        let mut res = Response::new(axum::body::Body::empty());
        *res.status_mut() = StatusCode::SEE_OTHER;
        res.headers_mut().insert(
            axum::http::header::LOCATION,
            HeaderValue::from_static("/k/login?err=1"),
        );
        return res;
    }
    let (id, _, role, _, ver) = row.expect("checked above");
    let token = match auth::create_token_days(id, &q.username, &role, ver, &s.cfg.jwt_secret, 30) {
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
    // 书目录里有封面就优先用本地 `oread-img://`，不依赖 DB 里可能过期的远端地址。
    let store = s.store();
    for row in rows.iter_mut() {
        if let Some(local) = crate::library_store::meta::local_cover_url(&store, &row.book_id).await {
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
    let pager = shelf_pager(prev.as_deref(), next.as_deref(), vp);
    let stage = format!(
        "<div id=\"k-shelf\" style=\"position:absolute;top:0;left:0;right:0;bottom:0;overflow:hidden\">{head}{list}{pager}</div>",
        head = shelf_header(&u.username, vp),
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
