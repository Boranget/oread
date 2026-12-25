//! /k 的 pages 部分（move-only 从 kindle.rs 拆出）。

use axum::http::{header::SET_COOKIE, HeaderMap, HeaderValue, StatusCode};

use crate::entities::BookChapter;
use crate::error::AppError;
use crate::models::BookshelfItem;
use crate::reading_anchor::ReadingAnchor;

use super::kindle_vp::{
    k_vp_js, para_gap_px, toc_page_size, FsSpec, ShelfGrid, K_GUARD_JS, K_PROBE_JS,
};
use super::{ReadQ, Response, Vp, K_FS_COOKIE, SAFE_BOTTOM};

// ---------------- HTML 工具 ----------------

/// HTML 转义（标题/正文等所有用户与书源数据都必须过这里）
pub(super) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// query 参数百分号编码（book_id / source 都是 URL，必须编码后拼 href）
pub(super) fn qenc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// 给 /k 内部链接补上字号参数（Cookie 之外的第二重保险）
pub(super) fn with_fs(url: &str, fs: usize) -> String {
    if url.contains('?') {
        format!("{url}&fs={fs}")
    } else {
        format!("{url}?fs={fs}")
    }
}

/// 给链接补上视口参数：链接自传播，客户端翻页零测量、零额外请求。
pub(super) fn with_vp(url: &str, vp: Vp) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}vw={}&vh={}", vp.w, vp.h)
}

/// /k 内部链接的标配：字号 + 视口参数。
pub(super) fn qlink(url: &str, fs: usize, vp: Vp) -> String {
    with_vp(&with_fs(url, fs), vp)
}

/// 解析字号：显式 `?fs=1..4` 优先，其次 `k_fs` Cookie，缺省标准档（2）。
/// 档位 1/2/3 为既有小/标准/大，4 为新增超小档。
/// 返回 (档位, 是否需要回写 Cookie)。
pub(super) fn resolve_fs(headers: &HeaderMap, q: Option<i64>) -> (usize, bool) {
    if let Some(v) = q {
        if (1..=4).contains(&v) {
            return (v as usize, true);
        }
    }
    if let Some(cookie) = headers
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())
    {
        for kv in cookie.split(';') {
            if let Some(rest) = kv.trim().strip_prefix(&format!("{K_FS_COOKIE}=")) {
                if let Ok(v) = rest.trim().parse::<i64>() {
                    if (1..=4).contains(&v) {
                        return (v as usize, false);
                    }
                }
            }
        }
    }
    (2, false)
}

/// 字号轮换：按字号从小到大 4→1→2→3，避免“大→超小”以外的乱跳
pub(super) fn cycle_fs(fs: usize) -> usize {
    match fs {
        4 => 1,
        1 => 2,
        2 => 3,
        _ => 4,
    }
}

/// 显式切换字号时把档位写进 30 天 Cookie
pub(super) fn remember_fs(res: &mut Response, fs: usize) {
    let value = format!("{K_FS_COOKIE}={fs}; Path=/; Max-Age=2592000; SameSite=Lax");
    if let Ok(v) = HeaderValue::from_str(&value) {
        res.headers_mut().insert(SET_COOKIE, v);
    }
}

/// 统一页面骨架：固定版心、`-webkit-text-size-adjust:none` 防老引擎自动放大。
/// viewport 宽度随请求视口（`vw`），缺参时回落到默认 1072；不写 initial-scale=1
/// 时 Silk 会按 device-width 缩放。
/// 生产渲染走 `page_html_css`（需要页面级 CSS）；本函数为无额外 CSS 的便捷封装，仅单测使用。
#[allow(dead_code)]
pub(super) fn page_html(title: &str, fs: usize, body: &str, vp: Vp) -> String {
    page_html_css(title, fs, body, "", vp)
}

/// 与 `page_html` 相同，额外拼接一段页面级 CSS（阅读页用「一屏一页」锁高）。
/// viewport 只声明宽度与 scale：**不再输出 `height=`**（真机实测该 meta 整条不被认，
/// 且方向已定为「不靠骗浏览器」）。可用高由 `K_VP_JS` 现算并以 `vh` 参数传回；
/// `html/body` 高度统一锁成运行时 `H`，任何页的贴底元素都落在真实可见区内。
pub(super) fn page_html_css(title: &str, fs: usize, body: &str, extra_css: &str, vp: Vp) -> String {
    // 字号/行高按统一比例缩放（1072 → 原值，390 → 50%），见 `Vp::px`
    let spec = vp.fs(fs);
    // 显式 vw → 锁死版心宽（1:1 不缩放）；缺参 → device-width
    let width = if vp.fixed {
        format!("width={}", vp.w)
    } else {
        "width=device-width".to_string()
    };
    let viewport = format!("{width},initial-scale=1,maximum-scale=1,user-scalable=0");
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"{viewport}\"><title>{title}</title><style>\
html{{-webkit-text-size-adjust:none;height:{doc}px;overflow:hidden}}\
html,body{{margin:0;padding:0;width:100%;background:#fff;color:#000}}\
body{{position:relative;height:{doc}px;overflow:hidden;font-family:serif;font-size:{size}px;line-height:{line}px}}\
*{{box-sizing:border-box}}\
a{{color:#000;text-decoration:none}}\
h1,h2,h3,p{{margin:0}}\
table{{border-collapse:collapse}}\
.wrap{{width:{pw}px;margin-left:{pad}px}}\
{extra}\
</style><script>{guard}</script><script>{vpjs}</script></head><body><div class=\"wrap\">{body}</div><script>{probe}</script></body></html>",
        viewport = viewport,
        title = esc(title),
        doc = vp.layout_h(),
        size = spec.size,
        line = spec.line,
        pw = vp.page_w(),
        pad = vp.pad(),
        extra = extra_css,
        body = body,
        guard = K_GUARD_JS,
        vpjs = k_vp_js(),
        probe = K_PROBE_JS
    )
}

pub(super) fn page(title: &str, fs: usize, body: &str, vp: Vp) -> Response {
    page_css(title, fs, body, "", vp)
}

/// 带 `<meta http-equiv="refresh">` 的页面：`/k` 搜索中页用它做无 JS 轮询。
/// 只刷新当前 URL，不改变查询参数，因此不会重复创建任务。
pub(super) fn page_refresh(title: &str, fs: usize, body: &str, vp: Vp, secs: u64) -> Response {
    let html = page_html_css(title, fs, body, "", vp);
    let meta = format!("<meta http-equiv=\"refresh\" content=\"{secs}\">");
    let html = html.replacen("<head>", &format!("<head>{meta}"), 1);
    axum::http::Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/html; charset=utf-8")
        .body(axum::body::Body::from(html))
        .expect("html response")
}

pub(super) fn page_css(title: &str, fs: usize, body: &str, extra_css: &str, vp: Vp) -> Response {
    let html = page_html_css(title, fs, body, extra_css, vp);
    axum::http::Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/html; charset=utf-8")
        .body(axum::body::Body::from(html))
        .expect("html response")
}

/// 顶栏（73px = 72 内容 + 1px 下边线，白底，只有一条）：
/// 左：标题 28px 加粗（可带一段 20px 弱灰副标题）；右：动作链接 20px，间距 32px。
/// 全部尺寸按 `Vp` 统一比例缩放：390 宽 → 44px 高、14px 标题、13px 动作。
pub(super) fn top_bar(title: &str, sub: Option<&str>, actions: &str, vp: Vp) -> String {
    let sub = match sub {
        Some(s) => format!(
            " <span style=\"font-size:{f20}px;color:#555;font-weight:400\">{}</span>",
            esc(s),
            f20 = vp.px(20)
        ),
        None => String::new(),
    };
    let bar_h = vp.nav_bar_h();
    let cell_h = bar_h.saturating_sub(1);
    format!(
        "<div id=\"k-nav\" style=\"height:{bar_h}px;border-bottom:1px solid #ccc;background:#fff;white-space:nowrap;overflow:hidden\">\
         <table width=\"{pw}\" cellpadding=\"0\" cellspacing=\"0\"><tr>\
         <td height=\"{cell_h}\" align=\"left\" style=\"font-size:{f28}px;line-height:{cell_h}px;font-weight:700;padding-left:{pad}px;overflow:hidden\">{title}{sub}</td>\
         <td height=\"{cell_h}\" align=\"right\" style=\"font-size:{f20}px;line-height:{cell_h}px;padding-right:{pad}px\">{actions}</td>\
         </tr></table></div>",
        bar_h = bar_h,
        cell_h = cell_h,
        pw = vp.page_w(),
        pad = vp.pad(),
        f28 = vp.px(28),
        f20 = vp.px(20),
        title = esc(title),
        sub = sub,
        actions = actions
    )
}

/// 顶栏动作链接：参考 20px 字号、32px 间距，按统一比例缩放（390 → 13px / 16px）。
pub(super) fn nav_link(href: &str, label: &str, vp: Vp) -> String {
    format!(
        "<a href=\"{href}\" style=\"padding-left:{pad}px;font-size:{size}px\">{label}</a>",
        href = href,
        pad = vp.px(32),
        size = vp.px(24),
        label = esc(label)
    )
}

/// 阅读页底栏：左侧「书架 / 字体 / 目录」，中间页码，右侧「上一页 / 下一页」。
/// 贴视口底，但用 `position:absolute;bottom:0`：包含块（`body{position:relative}`）
/// 高度 = 运行时现算的版面高 `H`。**不能用 `position:fixed`**（老 Silk 会锚到布局视口）。
/// 总高 `vp.bar_h()`，内含 `SAFE_BOTTOM` 安全区；链接整块可点（高 ≥ 44px）。
pub(super) fn read_bar(
    shelf_href: &str,
    fs_href: &str,
    toc_href: &str,
    meta: &str,
    prev: Option<&str>,
    next: Option<&str>,
    vp: Vp,
) -> String {
    let h = vp.bar_h();
    let ch = vp.bar_content_h();
    let link = |href: &str, label: &str| {
        format!(
            "<a href=\"{href}\" style=\"display:inline-block;height:{ch}px;line-height:{ch}px;padding:0 {pad}px;font-size:{fs}px;color:#000\">{label}</a>",
            href = href,
            ch = ch,
            pad = vp.len(20),
            fs = vp.px(30),
            label = esc(label)
        )
    };
    let off = |label: &str| {
        format!(
            "<span style=\"display:inline-block;height:{ch}px;line-height:{ch}px;padding:0 {pad}px;font-size:{fs}px;color:#555\">{label}</span>",
            ch = ch,
            pad = vp.len(20),
            fs = vp.px(30),
            label = esc(label)
        )
    };
    let left = format!(
        "{}{}{}",
        link(shelf_href, "书架"),
        link(fs_href, "字体"),
        link(toc_href, "目录")
    );
    let right = format!(
        "{}{}",
        prev.map(|x| link(x, "上一页"))
            .unwrap_or_else(|| off("上一页")),
        next.map(|x| link(x, "下一页"))
            .unwrap_or_else(|| off("下一页"))
    );
    format!(
        "<div id=\"k-bar\" style=\"position:absolute;left:0;right:0;bottom:0;height:{h}px;padding-bottom:{safe}px;background:#fff;border-top:1px solid #ccc;z-index:10\">\
         <table width=\"{pw}\" cellpadding=\"0\" cellspacing=\"0\" style=\"margin-left:{pad}px;table-layout:fixed;white-space:nowrap\"><tr>\
         <td width=\"42%\" height=\"{ch}\" align=\"left\" valign=\"middle\" style=\"height:{ch}px\">{left}</td>\
         <td width=\"16%\" height=\"{ch}\" align=\"center\" valign=\"middle\" style=\"height:{ch}px;font-size:{mf}px;color:#555\">{meta}</td>\
         <td width=\"42%\" height=\"{ch}\" align=\"right\" valign=\"middle\" style=\"height:{ch}px\">{right}</td>\
         </tr></table></div>",
        h = h,
        safe = vp.len(SAFE_BOTTOM),
        pw = vp.page_w(),
        pad = vp.pad(),
        ch = ch,
        left = left,
        meta = esc(meta),
        right = right,
        mf = vp.px(20)
    )
}

/// 列表页翻页条（搜索）：64px 高、两格各占一半，贴 stage 底部（左右跟随 stage）。
/// 禁用态用 `#555` 弱灰且不可点。
pub(super) fn pager_bar(
    prev: Option<(String, &'static str)>,
    next: Option<(String, &'static str)>,
    vp: Vp,
) -> String {
    let h = vp.pager_h();
    let ch = h.saturating_sub(1);
    let cell = |item: &Option<(String, &'static str)>, fallback: &str| {
        match item {
        Some((href, label)) => format!(
            "<td width=\"50%\" height=\"{h}\" align=\"center\" valign=\"middle\" style=\"height:{ch}px;border-top:1px solid #ccc;font-size:0;line-height:0\">\
             <a href=\"{href}\" style=\"display:block;height:{ch}px;line-height:{ch}px;font-size:{fs}px\">{label}</a></td>",
            h = h,
            ch = ch,
            fs = vp.px(28),
            href = href,
            label = esc(label)
        ),
        None => format!(
            "<td width=\"50%\" height=\"{h}\" align=\"center\" valign=\"middle\" style=\"height:{ch}px;border-top:1px solid #ccc;font-size:0;line-height:0\">\
             <span style=\"display:block;height:{ch}px;line-height:{ch}px;font-size:{fs}px;color:#555\">{label}</span></td>",
            h = h,
            ch = ch,
            fs = vp.px(28),
            label = fallback
        ),
    }
    };
    format!(
        "<div id=\"k-pager\" style=\"position:absolute;left:0;right:0;bottom:0;height:{h}px;background:#fff;z-index:8\">\
         <table width=\"{pw}\" cellpadding=\"0\" cellspacing=\"0\" style=\"table-layout:fixed\"><tr>{p}{n}</tr></table></div>",
        pw = vp.page_w(),
        h = h,
        p = cell(&prev, "上一页"),
        n = cell(&next, "下一页")
    )
}

/// 书架翻页条：一条细分隔线 + 左侧页码 + 右对齐的「上一页 / 下一页」文字。
/// 禁用态仍是同一行灰字，保证底部横线始终存在、版面不跳动。
pub(super) fn shelf_pager(
    prev: Option<&str>,
    next: Option<&str>,
    page: usize,
    pages: usize,
    vp: Vp,
) -> String {
    let h = vp.pager_h();
    let ch = h.saturating_sub(1);
    let link = |href: &str, label: &str| {
        format!(
            "<a href=\"{href}\" style=\"display:inline-block;height:{ch}px;line-height:{ch}px;padding:0 {pad}px;font-size:{fs}px;color:#000\">{label}</a>",
            href = href,
            ch = ch,
            pad = vp.px(20),
            fs = vp.px(28),
            label = esc(label)
        )
    };
    let off = |label: &str| {
        format!(
            "<span style=\"display:inline-block;height:{ch}px;line-height:{ch}px;padding:0 {pad}px;font-size:{fs}px;color:#555\">{label}</span>",
            ch = ch,
            pad = vp.px(20),
            fs = vp.px(28),
            label = esc(label)
        )
    };
    let p = prev
        .map(|x| link(x, "上一页"))
        .unwrap_or_else(|| off("上一页"));
    let n = next
        .map(|x| link(x, "下一页"))
        .unwrap_or_else(|| off("下一页"));
    format!(
        "<div id=\"k-pager\" style=\"position:absolute;left:0;right:0;bottom:0;height:{h}px;background:#fff;border-top:1px solid #ccc;z-index:8\">\
         <table width=\"{pw}\" cellpadding=\"0\" cellspacing=\"0\" style=\"table-layout:fixed\"><tr>\
         <td height=\"{ch}\" valign=\"middle\" style=\"height:{ch}px;line-height:{ch}px;font-size:{mf}px;color:#555;padding-left:{pad}px;white-space:nowrap;overflow:hidden\">第 {page} / {pages} 页</td>\
         <td height=\"{ch}\" valign=\"middle\" align=\"right\" style=\"height:{ch}px;line-height:{ch}px;text-align:right;padding-right:{pad}px;white-space:nowrap\">{p}{n}</td>\
         </tr></table></div>",
        h = h,
        ch = ch,
        pw = vp.page_w(),
        mf = vp.px(24),
        pad = vp.pad(),
        page = page,
        pages = pages,
        p = p,
        n = n
    )
}

/// 书架顶部用户区：方形灰底首字头像 + 标题/用户名/藏书数 + 右侧退出按钮。
/// 底部一条 1px 细线与网格分开，避免封面直接顶在文字下面。
pub(super) fn shelf_header(username: &str, total: usize, vp: Vp) -> String {
    let hh = vp.shelf_header_h();
    let inner_h = hh.saturating_sub(1);
    let av = vp.len(96).max(vp.tap(56));
    let name = if username.trim().is_empty() {
        "读者"
    } else {
        username.trim()
    };
    let first = name.chars().next().unwrap_or('读');
    format!(
        "<div id=\"k-shelf-head\" style=\"height:{hh}px;padding:0 {pad}px;border-bottom:1px solid #ccc;white-space:nowrap;overflow:hidden\">\
         <table width=\"{pw}\" height=\"{ih}\" cellpadding=\"0\" cellspacing=\"0\" style=\"table-layout:fixed\"><tr>\
         <td width=\"{av}\" valign=\"middle\"><div style=\"width:{av}px;height:{av}px;border:1px solid #000;background:#eee;color:#555;font-size:{af}px;line-height:{al}px;text-align:center\">{first}</div></td>\
         <td valign=\"middle\" style=\"padding-left:{gap}px;overflow:hidden\">\
         <div style=\"font-size:{tf}px;line-height:{tl}px;font-weight:700\">我的书架</div>\
         <div style=\"font-size:{nf}px;line-height:{nl}px;color:#555;margin-top:{mt}px;white-space:nowrap;overflow:hidden\">{name} · 共 {total} 本</div>\
         </td>\
         <td width=\"{bw}\" align=\"right\" valign=\"middle\"><a href=\"/k/logout\" style=\"display:inline-block;padding:0 {bp}px;border:1px solid #000;font-size:{bf}px;line-height:{bl}px;color:#000;text-decoration:none\">退出</a></td>\
         </tr></table></div>",
        hh = hh,
        ih = inner_h,
        pad = vp.pad(),
        pw = vp.page_w(),
        av = av,
        af = vp.px(40),
        al = av.saturating_sub(2),
        gap = vp.len(24),
        tf = vp.px(30),
        tl = vp.px(42),
        nf = vp.px(20),
        nl = vp.px(30),
        mt = vp.len(4),
        total = total,
        bw = vp.len(120).max(vp.tap(64)),
        bp = vp.px(14),
        bf = vp.px(24),
        bl = vp.px(38),
        first = esc(&first.to_string()),
        name = esc(name)
    )
}

/// 把书源封面地址补成可代理的绝对 URL。
///
/// 书源常返回 `/uploads/x.jpg`、`//cdn/x.jpg` 或相对路径；浏览器按 `/k` 解析会 404。
/// 这里以书源地址（或书籍 URL）为基准补齐；已经是 `http(s)` / `oread-img://` 的
/// 原样返回。补不出 http(s) 时返回空串，由首字占位兜底。
pub(super) fn resolve_cover(cover: &str, book_id: &str, source_id: &str) -> String {
    let cover = cover.trim();
    if cover.is_empty() {
        return String::new();
    }
    if cover.starts_with("http://")
        || cover.starts_with("https://")
        || cover.starts_with("oread-img://")
    {
        return cover.to_string();
    }
    // 协议相对 `//cdn/x.jpg` 补成 https（避免 http 混合内容）
    if let Some(rest) = cover.strip_prefix("//") {
        return format!("https://{rest}");
    }
    let base = [source_id, book_id]
        .into_iter()
        .map(str::trim)
        .find(|s| s.starts_with("http://") || s.starts_with("https://"));
    if let Some(base) = base {
        if let Ok(u) = url::Url::parse(base).and_then(|b| b.join(cover)) {
            if matches!(u.scheme(), "http" | "https") {
                return u.to_string();
            }
        }
    }
    String::new()
}

/// 书架封面网格：每行 `grid.cols` 本，封面 3:4，书名最多两行（超出裁掉）。
/// 网格块绝对定位在用户区下方、翻页条上方，行高与每页本数都由 `Vp::shelf_grid` 算出。
pub(super) fn shelf_grid(items: &[BookshelfItem], grid: &ShelfGrid, fs: usize, vp: Vp) -> String {
    let pw = vp.page_w();
    let cell_w = pw / grid.cols.max(1);
    let title_h = grid.title_line * 2;
    let mut rows = String::new();
    for chunk in items.chunks(grid.cols.max(1)) {
        rows.push_str("<tr>");
        for b in chunk {
            let title = b.title.clone().unwrap_or_else(|| "未命名".into());
            let source_id = b.source_id.clone().unwrap_or_default();
            let anchor =
                ReadingAnchor::from_parts(b.anchor_block, b.anchor_item, b.anchor_offset);
            let read = qlink(
                &format!(
                    "/k/read?book={}&source={}&ch={}&p=1{}",
                    qenc(&b.book_id),
                    qenc(&source_id),
                    b.chapter_index,
                    anchor_query(anchor)
                ),
                fs,
                vp,
            );
            let first = title.chars().next().unwrap_or('书');
            let cover = resolve_cover(b.cover.as_deref().unwrap_or(""), &b.book_id, &source_id);
            let img = if cover.is_empty() {
                String::new()
            } else {
                format!(
                    "<img src=\"/api/book/image?source={src}&book_url={book}&url={cover}&eink=1\" alt=\"\" onerror=\"this.style.display='none'\" style=\"position:absolute;top:0;left:0;width:100%;height:100%;display:block\">",
                    src = qenc(&source_id),
                    book = qenc(&b.book_id),
                    cover = qenc(&cover)
                )
            };
            let pct = b.reading_progress.clamp(0.0, 100.0).round() as i64;
            let meter = if pct > 0 {
                format!(
                    "<div style=\"width:{cov}px;height:{ph}px;border:1px solid #999;background:#fff;margin-top:{pmt}px;overflow:hidden\"><div style=\"width:{pct}%;height:100%;background:#000\"></div></div>",
                    cov = grid.cover_w,
                    ph = vp.len(8).max(4),
                    pmt = vp.len(8),
                    pct = pct
                )
            } else {
                String::new()
            };
            rows.push_str(&format!(
                "<td width=\"{cw}\" height=\"{rh}\" valign=\"top\">\
                 <a href=\"{read}\" style=\"display:block;width:{cov}px;color:#000\">\
                 <div style=\"position:relative;width:{cov}px;height:{covh}px;border:1px solid #999;background:#eee;overflow:hidden\">\
                 <div style=\"position:absolute;top:0;left:0;width:{iw}px;height:{ih}px;font-size:{cf}px;line-height:{cl}px;text-align:center;color:#555\">{first}</div>{img}</div>\
                 <div style=\"width:{cov}px;height:{th}px;overflow:hidden;font-size:{tf}px;line-height:{tl}px;margin-top:{mt}px;word-wrap:break-word\">{title}</div>\
                 {meter}\
                 </a></td>",
                cw = cell_w,
                rh = grid.row_h,
                read = read,
                cov = grid.cover_w,
                covh = grid.cover_h,
                iw = grid.cover_w.saturating_sub(2),
                ih = grid.cover_h.saturating_sub(2),
                cf = vp.px(40),
                cl = grid.cover_h.saturating_sub(2),
                first = esc(&first.to_string()),
                img = img,
                th = title_h,
                tf = vp.px(28),
                tl = grid.title_line,
                mt = vp.len(10),
                meter = meter,
                title = esc(&title)
            ));
        }
        for _ in chunk.len()..grid.cols.max(1) {
            rows.push_str(&format!("<td width=\"{cw}\"></td>", cw = cell_w));
        }
        rows.push_str("</tr>");
    }
    format!(
        "<div id=\"k-grid\" style=\"position:absolute;top:{top}px;left:{pad}px;width:{pw}px;height:{gh}px;overflow:hidden\">\
         <table width=\"{pw}\" cellpadding=\"0\" cellspacing=\"0\" style=\"table-layout:fixed\">{rows}</table></div>",
        top = vp.shelf_header_h() + vp.shelf_gap(),
        pad = vp.pad(),
        pw = pw,
        gh = vp
            .layout_h()
            .saturating_sub(vp.shelf_header_h() + vp.shelf_gap() + vp.pager_h()),
        rows = rows
    )
}

/// 目录左栏淡化正文：只取前 1600 字，颜色由父容器统一给 `#ccc`。
pub(super) fn toc_bg_html(text: &str, fs: usize, vp: Vp) -> String {
    let spec = vp.fs(fs);
    let cut: String = text.chars().take(1600).collect();
    let mut out = String::new();
    for para in cut.split('\n') {
        let p = para.trim();
        if p.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "<p style=\"font-size:{s}px;line-height:{l}px;text-indent:2em;margin:0 0 {g}px;word-wrap:break-word\">{t}</p>",
            s = spec.size,
            l = spec.line,
            g = para_gap_px(spec.line),
            t = esc(p)
        ));
    }
    out
}

/// 目录抽屉翻页条：两格各占一半，文字居中；放在抽屉内部底部（不是整屏底部）。
pub(super) fn toc_pager(prev: Option<&str>, next: Option<&str>, vp: Vp) -> String {
    let h = vp.pager_h();
    let ch = h.saturating_sub(1);
    let on = |href: &str, label: &str| {
        format!(
            "<td width=\"50%\" height=\"{ch}\" align=\"center\" valign=\"middle\" style=\"height:{ch}px\">\
             <a href=\"{href}\" style=\"display:block;height:{ch}px;line-height:{ch}px;font-size:{fs}px;color:#000\">{label}</a></td>",
            ch = ch,
            href = href,
            fs = vp.px(30),
            label = label
        )
    };
    let off = |label: &str| {
        format!(
            "<td width=\"50%\" height=\"{ch}\" align=\"center\" valign=\"middle\" style=\"height:{ch}px\">\
             <span style=\"display:block;height:{ch}px;line-height:{ch}px;font-size:{fs}px;color:#555\">{label}</span></td>",
            ch = ch,
            fs = vp.px(30),
            label = label
        )
    };
    let p = prev
        .map(|x| on(x, "上一页"))
        .unwrap_or_else(|| off("上一页"));
    let n = next
        .map(|x| on(x, "下一页"))
        .unwrap_or_else(|| off("下一页"));
    format!(
        "<div id=\"k-pager\" style=\"position:absolute;left:0;right:0;bottom:0;height:{h}px;background:#fff;border-top:1px solid #ccc;z-index:9\">\
         <table width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" style=\"table-layout:fixed\"><tr>{p}{n}</tr></table></div>",
        h = h,
        p = p,
        n = n
    )
}

/// 左右透明翻页热区：各占屏宽 1/3，从视口顶到底（阅读页已无顶栏）。
/// `position:absolute` 相对初始包含块（`.wrap` 不是定位元素，故不受其裁剪），
/// `z-index:5` 高于正文（0）低于底栏（10）。不再写死 `height:vh−24`，
/// 否则视口比参数矮时热区自己会顶出第二屏。
pub(super) fn hot_zones(prev: Option<&str>, next: Option<&str>, _vp: Vp) -> String {
    let css = "position:absolute;top:0;bottom:0;width:33%;z-index:5;display:block";
    let mut out = String::new();
    if let Some(pv) = prev {
        out.push_str(&format!(
            "<a href=\"{prev}\" style=\"{css};left:0\"></a>",
            prev = pv,
            css = css
        ));
    }
    if let Some(nx) = next {
        out.push_str(&format!(
            "<a href=\"{nx}\" style=\"{css};right:0\"></a>",
            nx = nx,
            css = css
        ));
    }
    out
}

/// 按像素宽度截断文本：CJK/全角按 `size` 像素计，ASCII 按 `half` 计；超宽用 `…` 收尾。
/// 墨水屏不能用 `text-overflow`（老 Silk 不稳定），所以服务端直接把书名截到能放下的长度，
/// 再配 `white-space:nowrap` + `overflow:hidden` 双保险，保证顶栏高度不被撑开。
pub(super) fn fit_px(s: &str, max_px: usize, size: usize, half: usize) -> String {
    let mut w = 0usize;
    let mut out = String::new();
    for ch in s.chars() {
        let cw = if (ch as u32) < 0x2E80 { half } else { size };
        if w + cw > max_px {
            out.push('…');
            return out;
        }
        w += cw;
        out.push(ch);
    }
    out
}

pub(super) fn read_only_css(vp: Vp) -> String {
    format!(
        // 整屏分页（v0.3.22）：文档高 = 运行时实测可用高（`layout_h()`，来自 `vh` 参数），
        // 正文/底栏全部从它派生；正文区写死高度（= 文档高 − 底栏）且 `overflow:hidden`，
        // 页面结构上就没有可滚内容。**不做任何隐藏滚动条的补偿**：若 Silk 仍自绘视口竖条，
        // 就让它留着。也绝不用 `position:fixed`（老 Silk 会把它锚到布局视口 1268 而不是
        // 真实可见高），`body` 作 absolute 子元素的包含块。
        "html,body{{position:relative;top:0;left:0;width:100%;height:{doc}px;overflow:hidden}}\
         #k-stage{{position:absolute;top:0;left:{pad}px;width:{sw}px;height:{sh}px;padding:{pt}px {pad}px 0;overflow:hidden;text-align:justify}}",
        doc = vp.layout_h(),
        pad = vp.pad(),
        sw = vp.page_w(),
        sh = vp.layout_h().saturating_sub(vp.bar_h()),
        pt = vp.read_pad_top()
    )
}

/// 「本章最后一页」页码哨兵：目标请求渲染时按该章实际页数解析成末页。
///
/// 用它做「上一章」链接，避免在渲染当前页时预先抓取并分页上一章（只有真正点开
/// 才加载），同时又能落在上一章最后一页而不是第一页。
pub(super) const PAGE_LAST: i64 = 0;

/// 把请求页码解析到 `1..=n`：`PAGE_LAST`（0）表示本章最后一页，缺省为第一页。
pub(super) fn resolve_page(p: Option<i64>, n: i64) -> i64 {
    match p {
        Some(PAGE_LAST) => n,
        Some(v) => v.clamp(1, n),
        None => 1,
    }
}

/// 锚点的 URL 后缀（无锚点为空串）。同一套参数在 SPA/`/k` 间表示块内位置。
pub(super) fn anchor_query(anchor: Option<ReadingAnchor>) -> String {
    match anchor {
        Some(a) => format!("&ab={}&ai={}&ao={}", a.block, a.item, a.offset),
        None => String::new(),
    }
}

/// 阅读页内部链接：始终带目标档位的 `fs`，切档后不会被当前档位拼成重复参数。
pub(super) fn read_link(q: &ReadQ, fs: usize, ch: i64, p: i64, vp: Vp) -> String {
    read_link_at(q, fs, ch, p, None, vp)
}

/// 带锚点的阅读页链接：切字号/回到书架再打开时优先按语义块定位，
/// 避免“第 37 页”在新字号下落到别的正文。
pub(super) fn read_link_at(
    q: &ReadQ,
    fs: usize,
    ch: i64,
    p: i64,
    anchor: Option<ReadingAnchor>,
    vp: Vp,
) -> String {
    qlink(
        &format!(
            "/k/read?book={}&source={}&ch={}&p={}{}",
            qenc(&q.book),
            qenc(&q.source),
            ch,
            p,
            anchor_query(anchor)
        ),
        fs,
        vp,
    )
}

/// 「上一章最后一页」链接：目标页用 `PAGE_LAST` 哨兵，渲染时落到该章末页。
pub(super) fn read_link_last(q: &ReadQ, fs: usize, ch: i64, vp: Vp) -> String {
    read_link(q, fs, ch, PAGE_LAST, vp)
}

/// 目录链接（按当前视口的每页章节数定位到当前章所在目录页，并带上当前章用于高亮）
pub(super) fn toc_link(q: &ReadQ, fs: usize, ch: i64, p: i64, vp: Vp) -> String {
    let per = toc_page_size(vp).max(1) as i64;
    qlink(
        &format!(
            "/k/toc?book={}&source={}&tp={}&ch={}&p={}",
            qenc(&q.book),
            qenc(&q.source),
            (ch / per) + 1,
            ch,
            p
        ),
        fs,
        vp,
    )
}

/// 翻页导航：翻完本章接上一章/下一章；全书首页/末页对应项为 `None`（底栏禁用 + 热区不渲染）。
#[allow(clippy::too_many_arguments, clippy::type_complexity)] // 导航参数均为标量；返回类型是 (上一项, 下一项) 二元组，本身语义清晰。
pub(super) fn read_nav(
    q: &ReadQ,
    fs: usize,
    ch: i64,
    p: i64,
    n: i64,
    total: i64,
    _toc: &str,
    vp: Vp,
) -> (
    Option<(String, &'static str)>,
    Option<(String, &'static str)>,
) {
    let prev = if p > 1 {
        Some((read_link(q, fs, ch, p - 1, vp), "上一页"))
    } else if ch > 0 {
        // 回到上一章的**最后一页**，而不是上一章第一页
        Some((read_link_last(q, fs, ch - 1, vp), "上一章"))
    } else {
        None
    };
    let next = if p < n {
        Some((read_link(q, fs, ch, p + 1, vp), "下一页"))
    } else if ch + 1 < total {
        Some((read_link(q, fs, ch + 1, 1, vp), "下一章"))
    } else {
        None
    };
    (prev, next)
}

/// 描边按钮（只描边不填充、圆角 0、无阴影/渐变/过渡）：参考 240×72，按统一比例缩放
pub(super) fn outline_button(href: &str, label: &str, vp: Vp) -> String {
    let h = vp.tap(72);
    format!(
        "<a href=\"{href}\" style=\"display:block;width:{w}px;height:{h}px;line-height:{lh}px;border:1px solid #000;text-align:center;font-size:{fs}px\">{label}</a>",
        href = href,
        w = vp.len(240),
        h = h,
        lh = h.saturating_sub(2),
        fs = vp.px(28),
        label = esc(label)
    )
}

/// 空书架：2px 描边块，整块在可用区内垂直居中（`table` 100% + `valign="middle"`），
/// 含标题 26 加粗 + 说明 20 `#555` + 240×72 描边按钮。
pub(super) fn empty_shelf(fs: usize, vp: Vp) -> String {
    // 卡片最宽 600（参考视口），窄屏收进版心，不横向溢出
    let card_w = vp.len(600).min(vp.page_w());
    format!(
        "<table width=\"{pw}\" height=\"{h}\" cellpadding=\"0\" cellspacing=\"0\"><tr>\
         <td align=\"center\" valign=\"middle\">\
         <table width=\"{card_w}\" cellpadding=\"0\" cellspacing=\"0\" style=\"border:1px solid #000\"><tr>\
         <td align=\"left\" style=\"padding:{pad}px\">\
         <div style=\"font-size:{f26}px;line-height:{l40}px;font-weight:700\">书架还是空的</div>\
         <div style=\"font-size:{f20}px;line-height:{l32}px;color:#555;margin-top:{mt}px\">在电脑浏览器打开主站，把想看的书加进书架。</div>\
         <div style=\"margin-top:{mt2}px\">{btn}</div></td></tr></table></td></tr></table>",
        pw = vp.page_w(),
        h = vp
            .layout_h()
            .saturating_sub(vp.shelf_header_h() + vp.pager_h()),
        card_w = card_w,
        pad = vp.px(32),
        f26 = vp.px(26),
        l40 = vp.px(40),
        f20 = vp.px(20),
        l32 = vp.px(32),
        mt = vp.len(12),
        mt2 = vp.len(24),
        btn = outline_button(&qlink("/k/search", fs, vp), "去搜索一本书", vp)
    )
}

/// 带顶栏页面的标题行（页内标题，用于错误/分卷等没有顶栏动作的页面）
pub(super) fn page_head(title: &str, vp: Vp) -> String {
    let h = vp.nav_bar_h();
    format!(
        "<div style=\"height:{h}px;border-bottom:1px solid #ccc;padding:0 {pad}px;font-size:{f28}px;line-height:{cell}px;font-weight:700\">{title}</div>",
        h = h,
        pad = vp.pad(),
        f28 = vp.px(28),
        cell = h.saturating_sub(1),
        title = esc(title)
    )
}

/// 提示页（错误 / 分卷）：页内标题 + 说明 + 描边按钮，单屏内
pub(super) fn notice_page(title: &str, msg: &str, href: &str, label: &str, vp: Vp) -> String {
    format!(
        "{head}<div style=\"padding:{pad}px\"><p style=\"font-size:{f24}px;line-height:{l36}px;color:#333\">{msg}</p>\
         <p style=\"margin-top:{mt}px\">{btn}</p></div>",
        head = page_head(title, vp),
        pad = vp.pad(),
        f24 = vp.px(24),
        l36 = vp.px(36),
        mt = vp.len(24),
        msg = esc(msg),
        btn = outline_button(href, label, vp)
    )
}

pub(super) fn err_page(msg: &str, vp: Vp) -> Response {
    page(
        "错误",
        2,
        &notice_page("出错了", msg, "/k", "返回书架", vp),
        vp,
    )
}

pub(super) fn err_to_page(e: AppError, vp: Vp) -> Response {
    err_page(&format!("{e}"), vp)
}

/// 分卷行：`is_volume` 标记，或抓取层合成的 `volume:<book_url>#<index>` URL。
pub(super) fn volume_entry(c: &BookChapter) -> bool {
    c.is_volume || c.url.starts_with("volume:")
}

/// /k 目录可见章节（过滤分卷标题），保序且保留原始 `index`。
pub(super) fn visible_chapters(chapters: &[BookChapter]) -> Vec<&BookChapter> {
    chapters.iter().filter(|c| !volume_entry(c)).collect()
}

/// 直接访问分卷行时返回的友好提示页（沿用现有版心，不新增版式）。
pub(super) fn volume_notice(q: &ReadQ, fs: usize, explicit: bool, vp: Vp) -> Response {
    let back = qlink(
        &format!("/k/toc?book={}&source={}", qenc(&q.book), qenc(&q.source)),
        fs,
        vp,
    );
    let body = notice_page(
        "分卷标题",
        "该条为分卷标题，请从目录选择章节",
        &back,
        "返回目录",
        vp,
    );
    let mut res = page("分卷标题", fs, &body, vp);
    if explicit {
        remember_fs(&mut res, fs);
    }
    res
}

// ---------------- 正文分页 ----------------

/// 单字宽度（em）：ASCII/数字/半角标点 0.5，其余（汉字、全角标点）1.0
pub(super) fn char_em(c: char) -> f64 {
    if c.is_ascii() {
        0.5
    } else {
        1.0
    }
}

/// 每行可用 em 数（正文可用宽 ÷ 字号）；宽度取 `Vp::content_w()`，与 `#k-stage` 的实际文本宽一致
pub(super) fn line_em(spec: &FsSpec, text_w: usize) -> f64 {
    text_w as f64 / spec.size.max(1) as f64
}

/// 段落占用行数：首行缩进 2em，续行不缩进（与渲染的 text-indent:2em 一致）
pub(super) fn para_lines(s: &str, em: f64) -> usize {
    let mut lines = 1usize;
    let mut used = 2.0f64;
    for c in s.chars() {
        let w = char_em(c);
        if used + w > em {
            lines += 1;
            used = w;
        } else {
            used += w;
        }
    }
    lines
}

/// 预格式化文本一行占用的行数（`<pre>` 没有段首缩进）。
fn pre_lines(s: &str, em: f64) -> usize {
    let mut lines = 1usize;
    let mut used = 0.0f64;
    for c in s.chars() {
        let w = char_em(c);
        if used + w > em {
            lines += 1;
            used = w;
        } else {
            used += w;
        }
    }
    lines
}

/// 从段落头部取不超过 cap 行的一段，返回 (该段字节长度, 实际行数)
pub(super) fn split_para(s: &str, cap: usize, em: f64) -> (usize, usize) {
    let mut lines = 1usize;
    let mut used = 2.0f64;
    for (i, c) in s.char_indices() {
        let w = char_em(c);
        if used + w > em {
            if lines == cap {
                return (i, lines);
            }
            lines += 1;
            used = w;
        } else {
            used += w;
        }
    }
    (s.len(), lines)
}

/// 按行数预算分页：优先在段落边界断页，单段超预算时按行边界切分。
/// 行预算按「行当量」计：段与段之间另计 0.6 行段距（与渲染的 `margin-top` 一致），
/// 保证页面实际高度 ≤ `lines × line`，不把最后一行挤出可视区。
/// 返回每页的字节区间（相对 `text`），页边界只落在字符边界上。
#[allow(dead_code)] // 保留无标题预算的入口，供单测与后续非章节首屏复用
pub(super) fn paginate_lines(
    text: &str,
    spec: &FsSpec,
    budget: usize,
    text_w: usize,
) -> Vec<(usize, usize)> {
    paginate_lines_lead(text, spec, budget, 0, text_w)
}

/// 与 [`paginate_lines`] 相同，但首页顶部预留 `lead` 行（章节标题占位）。
/// 首页预算 = `budget − lead`（至少 1 行），从第二页起恢复完整预算。
pub(super) fn paginate_lines_lead(
    text: &str,
    spec: &FsSpec,
    budget: usize,
    lead: usize,
    text_w: usize,
) -> Vec<(usize, usize)> {
    if text.is_empty() {
        return vec![(0, 0)];
    }
    let em = line_em(spec, text_w);
    let full = budget.max(1) as f64;
    let mut cur_budget = (full - lead as f64).max(1.0);
    let gap = para_gap_px(spec.line) as f64 / spec.line as f64;
    let mut pages: Vec<(usize, usize)> = Vec::new();
    let mut page_start: Option<usize> = None;
    let mut used = 0.0f64;
    let mut has_para = false;
    let mut page_end = 0usize;
    let mut offset = 0usize;
    for raw in text.split('\n') {
        let p_start = offset;
        let p_end = offset + raw.len();
        offset = p_end + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let trim_start = p_start + (raw.len() - raw.trim_start().len());
        let trim_end = trim_start + trimmed.len();
        let mut rem_start = trim_start;
        while rem_start < trim_end {
            let mut g = if has_para { gap } else { 0.0 };
            if cur_budget - used - g < 1.0 {
                if let Some(ps) = page_start.take() {
                    pages.push((ps, page_end));
                }
                used = 0.0;
                has_para = false;
                g = 0.0;
                cur_budget = full;
            }
            let cap = (cur_budget - used - g).floor() as usize;
            let remaining = &text[rem_start..trim_end];
            let need = para_lines(remaining, em);
            if need <= cap {
                if page_start.is_none() {
                    page_start = Some(rem_start);
                }
                used += g + need as f64;
                has_para = true;
                page_end = trim_end;
                rem_start = trim_end;
            } else {
                let (head, _) = split_para(remaining, cap, em);
                debug_assert!(head > 0);
                if head == 0 {
                    break;
                }
                if page_start.is_none() {
                    page_start = Some(rem_start);
                }
                pages.push((page_start.take().unwrap(), rem_start + head));
                used = 0.0;
                has_para = false;
                page_end = rem_start + head;
                rem_start += head;
                cur_budget = full;
            }
        }
    }
    if let Some(ps) = page_start.take() {
        pages.push((ps, page_end));
    }
    if pages.is_empty() {
        pages.push((0, 0));
    }
    pages
}

/// `/k` 一页的渲染内容。
#[derive(Debug)]
pub(super) enum KPageKind {
    Text(String),
    Pre(String),
    Image { src: String, alt: String },
}

/// `/k` 的一页：内容 + 页首对应的语义块锚点。
///
/// 锚点与内容放在同一个结构里，避免分页器再维护一条容易错位的平行数组；
/// 图片/表格等不可切分的块锚点固定为块首（offset=0）。
#[derive(Debug)]
pub(super) struct KPage {
    pub kind: KPageKind,
    pub anchor: Option<ReadingAnchor>,
}

impl KPage {
    pub(super) fn text(text: impl Into<String>, anchor: Option<ReadingAnchor>) -> Self {
        Self {
            kind: KPageKind::Text(text.into()),
            anchor,
        }
    }

    pub(super) fn pre(text: impl Into<String>, anchor: Option<ReadingAnchor>) -> Self {
        Self {
            kind: KPageKind::Pre(text.into()),
            anchor,
        }
    }

    pub(super) fn image(src: String, alt: String, anchor: Option<ReadingAnchor>) -> Self {
        Self {
            kind: KPageKind::Image { src, alt },
            anchor,
        }
    }
}

/// 页首锚点与目标锚点的先后关系（块 → 条目 → 块内偏移）。
/// 用于把跨端锚点落到“包含它的那一页”：取最后一个起点不晚于目标的页。
pub(super) fn resolve_page_for_anchor(pages: &[KPage], target: ReadingAnchor) -> Option<usize> {
    let mut hit = None;
    for (i, page) in pages.iter().enumerate() {
        if let Some(a) = page.anchor {
            if a.page_starts_at_or_before(target) {
                hit = Some(i);
            }
        }
    }
    hit
}

/// 正文块 → `/k` 页表。文字按行预算分页，插图单独成页（一张一页），
/// 代码块用 `<pre>` 保留缩进并按行预算切页。
/// 正文块分页（无章节标题占位）；阅读页走带 `lead` 的版本，本入口保留给单测。
#[allow(dead_code)]
pub(super) fn plan_doc_pages(
    blocks: &[boranlib_ebook::html::Block],
    spec: &FsSpec,
    budget: usize,
    text_w: usize,
    max_chars: usize,
) -> (Vec<KPage>, bool) {
    plan_doc_pages_lead(blocks, spec, budget, 0, text_w, max_chars)
}

/// 与 [`plan_doc_pages`] 相同，但首页顶部预留 `lead` 行给章节标题。
/// `lead` 只会作用在**第一页**：文字页用缩小后的首页预算，插图页在渲染时按剩余高度缩放，
/// 表格/代码页把首页可用行数扣掉。第一页生成后自动清零，后续页恢复完整预算。
pub(super) fn plan_doc_pages_lead(
    blocks: &[boranlib_ebook::html::Block],
    spec: &FsSpec,
    budget: usize,
    lead: usize,
    text_w: usize,
    max_chars: usize,
) -> (Vec<KPage>, bool) {
    use boranlib_ebook::html::Block;

    /// 文字缓冲里的一段来自哪个语义块：页首落在 `text[start..end]` 时，
    /// 用 `content_start` 之后的字符数换算块内偏移。列表条的标记（`• `）不算正文。
    struct TextSeg {
        start: usize,
        end: usize,
        content_start: usize,
        block: i64,
        item: i64,
    }

    fn anchor_at(segments: &[TextSeg], text: &str, at: usize) -> Option<ReadingAnchor> {
        // 页首通常落在段内；正好落在段边界时归到后一段的块首。
        let seg = segments
            .iter()
            .find(|s| at >= s.start && at < s.end)
            .or_else(|| segments.iter().find(|s| at <= s.start))?;
        let from = seg.content_start.min(at);
        if from > at || !text.is_char_boundary(from) || !text.is_char_boundary(at) {
            return ReadingAnchor::new(seg.block, seg.item, 0);
        }
        ReadingAnchor::new(seg.block, seg.item, text[from..at].chars().count() as i64)
    }

    fn flush(
        text: &mut String,
        segments: &mut Vec<TextSeg>,
        pages: &mut Vec<KPage>,
        spec: &FsSpec,
        budget: usize,
        lead: &mut usize,
        text_w: usize,
    ) {
        if text.trim().is_empty() {
            text.clear();
            return;
        }
        for (s, e) in paginate_lines_lead(text, spec, budget, *lead, text_w) {
            let anchor = anchor_at(segments, text, s);
            pages.push(KPage::text(text[s..e].to_string(), anchor));
        }
        *lead = 0;
        text.clear();
        segments.clear();
    }

    #[allow(clippy::too_many_arguments)] // 分页上下文+锚点元数据，拆开反而更长
    fn push_text(
        t: &str,
        block: i64,
        item: i64,
        prefix: usize,
        text: &mut String,
        segments: &mut Vec<TextSeg>,
        remaining: &mut usize,
        truncated: &mut bool,
    ) {
        let t = t.trim();
        if t.is_empty() {
            return;
        }
        if *remaining == 0 {
            *truncated = true;
            return;
        }
        let start = text.len();
        let count = t.chars().count();
        let body = if count > *remaining {
            let cut = t
                .char_indices()
                .nth(*remaining)
                .map(|(i, _)| i)
                .unwrap_or(t.len());
            text.push_str(&t[..cut]);
            *truncated = true;
            *remaining = 0;
            cut
        } else {
            text.push_str(t);
            *remaining -= count;
            t.len()
        };
        text.push('\n');
        // 截断时按实际写入的正文长度记录；标记前缀只在列表条生效。
        let content_start = (start + prefix).min(start + body);
        segments.push(TextSeg {
            start,
            end: text.len(),
            content_start,
            block,
            item,
        });
    }

    /// 表格按行转文本：表头在每页重复，按行预算分页，不做横向滚动。
    #[allow(clippy::too_many_arguments)] // 与表格分页渲染共享调用方上下文，参数较多但均不可省略
    fn push_table(
        table: &boranlib_ebook::html::Table,
        block: i64,
        pages: &mut Vec<KPage>,
        spec: &FsSpec,
        budget: usize,
        lead: &mut usize,
        text_w: usize,
        remaining: &mut usize,
        truncated: &mut bool,
    ) {
        // 表格没有块内字符偏移语义：整张表（含跨页）都锚在块首。
        let anchor = ReadingAnchor::new(block, 0, 0);
        let em = line_em(spec, text_w);
        let budget = budget.max(1);
        let caption = table
            .caption
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let row_line = |row: &boranlib_ebook::html::TableRow| {
            row.cells
                .iter()
                .map(|c| c.text.trim())
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(" | ")
        };

        let mut header: Vec<String> = Vec::new();
        let mut body: Vec<String> = Vec::new();
        let mut seen_data = false;
        for row in &table.rows {
            let line = row_line(row);
            if line.is_empty() {
                continue;
            }
            let is_header = row.header || row.cells.iter().all(|c| c.header);
            if is_header && !seen_data && header.len() < 2 {
                header.push(line);
            } else {
                seen_data = true;
                if *remaining == 0 {
                    *truncated = true;
                    break;
                }
                let count = line.chars().count() + 1;
                if count > *remaining {
                    let cut = line
                        .char_indices()
                        .nth(*remaining)
                        .map(|(i, _)| i)
                        .unwrap_or(line.len());
                    body.push(line[..cut].to_string());
                    *remaining = 0;
                    *truncated = true;
                    break;
                }
                *remaining -= count;
                body.push(line);
            }
        }
        if caption.is_none() && header.is_empty() && body.is_empty() {
            return;
        }

        let mut cur = String::new();
        let mut used = 0usize;
        let mut cur_has_body = false;
        let first_lead = (*lead).min(budget.saturating_sub(1));
        let start = |cur: &mut String, used: &mut usize, caption: Option<&str>, lead: usize| {
            *used = lead;
            if let Some(c) = caption {
                cur.push_str(c);
                cur.push('\n');
                *used += pre_lines(c, em);
            }
            for h in &header {
                cur.push_str(h);
                cur.push('\n');
                *used += pre_lines(h, em);
            }
        };
        start(&mut cur, &mut used, caption, first_lead);
        *lead = 0;

        for line in &body {
            let need = pre_lines(line, em).min(budget);
            if cur_has_body && used + need > budget {
                pages.push(KPage::text(std::mem::take(&mut cur), anchor));
                start(&mut cur, &mut used, None, 0);
            }
            cur.push_str(line);
            cur.push('\n');
            used += need;
            cur_has_body = true;
            if used >= budget {
                pages.push(KPage::text(std::mem::take(&mut cur), anchor));
                start(&mut cur, &mut used, None, 0);
                cur_has_body = false;
            }
        }
        if cur_has_body || (pages.is_empty() && !cur.trim().is_empty()) {
            pages.push(KPage::text(cur, anchor));
        }
    }

    fn paginate_pre(
        text: &str,
        spec: &FsSpec,
        budget: usize,
        lead: usize,
        text_w: usize,
    ) -> Vec<(String, usize)> {
        let em = line_em(spec, text_w);
        let budget = budget.max(1);
        let mut cur_budget = budget.saturating_sub(lead).max(1);
        let mut pages = Vec::new();
        let mut cur = String::new();
        let mut cur_offset = 0usize;
        let mut consumed = 0usize;
        let mut used = 0usize;
        for line in text.split('\n') {
            let need = pre_lines(line, em).min(budget);
            if used + need > cur_budget && !cur.is_empty() {
                pages.push((std::mem::take(&mut cur), cur_offset));
                cur_offset = consumed;
                used = 0;
                cur_budget = budget;
            }
            if !cur.is_empty() {
                cur.push('\n');
            }
            cur.push_str(line);
            consumed += line.chars().count() + 1;
            used += need;
            if used >= cur_budget {
                pages.push((std::mem::take(&mut cur), cur_offset));
                cur_offset = consumed;
                used = 0;
                cur_budget = budget;
            }
        }
        if !cur.is_empty() {
            pages.push((cur, cur_offset));
        }
        if pages.is_empty() {
            pages.push((String::new(), 0));
        }
        pages
    }

    let mut pages = Vec::new();
    let mut text = String::new();
    let mut segments: Vec<TextSeg> = Vec::new();
    let mut remaining = max_chars;
    let mut truncated = false;
    let mut lead = lead;
    for (block_index, block) in blocks.iter().enumerate() {
        let bi = block_index as i64;
        match block {
            Block::Heading(_, t) | Block::Paragraph(t) => {
                push_text(
                    t,
                    bi,
                    0,
                    0,
                    &mut text,
                    &mut segments,
                    &mut remaining,
                    &mut truncated,
                );
            }
            Block::List(items) => {
                let mut counters: Vec<usize> = Vec::new();
                for (item_index, item) in items.iter().enumerate() {
                    let level = (item.level as usize).min(8);
                    counters.truncate(level + 1);
                    while counters.len() < level + 1 {
                        counters.push(0);
                    }
                    let marker = if item.ordered {
                        counters[level] += 1;
                        format!("{}.", counters[level])
                    } else {
                        counters[level] = 0;
                        match level {
                            0 => "•".to_string(),
                            1 => "◦".to_string(),
                            _ => "▪".to_string(),
                        }
                    };
                    let line = format!("{marker} {}", item.text);
                    let prefix = marker.len() + 1;
                    push_text(
                        &line,
                        bi,
                        item_index as i64,
                        prefix,
                        &mut text,
                        &mut segments,
                        &mut remaining,
                        &mut truncated,
                    );
                }
            }
            Block::Code(t) => {
                flush(
                    &mut text,
                    &mut segments,
                    &mut pages,
                    spec,
                    budget,
                    &mut lead,
                    text_w,
                );
                if remaining == 0 {
                    truncated = true;
                    continue;
                }
                let mut code = t.clone();
                let count = code.chars().count();
                if count > remaining {
                    let cut = code
                        .char_indices()
                        .nth(remaining)
                        .map(|(i, _)| i)
                        .unwrap_or(code.len());
                    code.truncate(cut);
                    truncated = true;
                    remaining = 0;
                } else {
                    remaining -= count;
                }
                if code.trim().is_empty() {
                    continue;
                }
                for (chunk, offset) in paginate_pre(&code, spec, budget, lead, text_w) {
                    let anchor = ReadingAnchor::new(bi, 0, offset as i64);
                    pages.push(KPage::pre(chunk, anchor));
                }
                lead = 0;
            }
            Block::Image { src, alt } => {
                flush(
                    &mut text,
                    &mut segments,
                    &mut pages,
                    spec,
                    budget,
                    &mut lead,
                    text_w,
                );
                pages.push(KPage::image(
                    src.clone(),
                    alt.clone(),
                    ReadingAnchor::new(bi, 0, 0),
                ));
                lead = 0;
            }
            Block::Table(table) => {
                flush(
                    &mut text,
                    &mut segments,
                    &mut pages,
                    spec,
                    budget,
                    &mut lead,
                    text_w,
                );
                push_table(
                    table,
                    bi,
                    &mut pages,
                    spec,
                    budget,
                    &mut lead,
                    text_w,
                    &mut remaining,
                    &mut truncated,
                );
            }
            Block::Divider => {
                push_text(
                    "———",
                    bi,
                    0,
                    0,
                    &mut text,
                    &mut segments,
                    &mut remaining,
                    &mut truncated,
                );
            }
            Block::Math { text: math, .. } => {
                push_text(
                    math,
                    bi,
                    0,
                    0,
                    &mut text,
                    &mut segments,
                    &mut remaining,
                    &mut truncated,
                );
            }
        }
    }
    flush(
        &mut text,
        &mut segments,
        &mut pages,
        spec,
        budget,
        &mut lead,
        text_w,
    );
    if pages.is_empty() {
        pages.push(KPage::text(String::new(), None));
    }
    (pages, truncated)
}

/// 章节标题在首页占用的正文行数：标题字号 1.5×、行高 4/3 字号，另加两倍段距。
/// 返回的是**正文行**数，分页器直接用它给首页让位；渲染时标题块高度 = lead × 正文行高。
pub(super) fn chapter_title_lead(title: &str, spec: &FsSpec, vp: Vp) -> usize {
    let ts = (spec.size * 3 / 2).max(1);
    let tl = (ts * 4 / 3).max(1);
    let em = vp.content_w() as f64 / ts as f64;
    let lines = pre_lines(title, em).max(1);
    let h = lines * tl + para_gap_px(spec.line) * 2;
    h.div_ceil(spec.line.max(1)).max(1)
}

/// 渲染一页正文：可选居中章节标题 + 文字/代码/插图。
/// `lead` 只在首页传入（分页时首页已按它扣行），标题块高度严格等于 `lead × 行高`，
/// 保证标题与正文的总高不超过一屏；`budget` 用于插图页按剩余高度缩放。
#[allow(clippy::too_many_arguments)] // 渲染上下文（标题/页/字号/视口/占位/页码预算/书/章）都来自同一屏。
pub(super) fn render_page_html(
    title: &str,
    page: &KPage,
    spec: &FsSpec,
    vp: Vp,
    lead: usize,
    show_title: bool,
    budget: usize,
    q: &ReadQ,
    chapter_url: &str,
) -> String {
    let mut out = String::new();
    if show_title && lead > 0 {
        let ts = (spec.size * 3 / 2).max(1);
        let tl = (ts * 4 / 3).max(1);
        let box_h = lead * spec.line;
        let em = vp.content_w() as f64 / ts as f64;
        let title_h = pre_lines(title, em) * tl;
        let pt = box_h.saturating_sub(title_h) / 2;
        out.push_str(&format!(
            "<div style=\"height:{h}px;padding-top:{pt}px;text-align:center;font-size:{ts}px;line-height:{tl}px;font-weight:700;overflow:hidden\">{title}</div>",
            h = box_h,
            pt = pt,
            ts = ts,
            tl = tl,
            title = esc(title)
        ));
    }
    let gap = para_gap_px(spec.line);
    match &page.kind {
        KPageKind::Text(cur) => {
            let mut first_para = true;
            for para in cur.split('\n') {
                let para = para.trim();
                if para.is_empty() {
                    continue;
                }
                let mt = if first_para { 0 } else { gap };
                first_para = false;
                out.push_str(&format!(
                    "<p style=\"font-size:{size}px;line-height:{line}px;text-indent:2em;margin-top:{mt}px;word-wrap:break-word\">{para}</p>",
                    size = spec.size,
                    line = spec.line,
                    mt = mt,
                    para = esc(para)
                ));
            }
        }
        KPageKind::Pre(cur) => {
            let mt = if show_title && lead > 0 { gap } else { 0 };
            out.push_str(&format!(
                "<pre style=\"font-family:monospace;font-size:{size}px;line-height:{line}px;white-space:pre-wrap;word-wrap:break-word;text-align:left;margin:{mt}px 0 0\">{cur}</pre>",
                size = spec.size,
                line = spec.line,
                mt = mt,
                cur = esc(cur)
            ));
        }
        KPageKind::Image { src, alt } => {
            // 插图单独成页，走与漫画相同的图片代理（墨水屏灰度/限宽在服务端生成）。
            let proxy = format!(
                "/api/book/image?source={}&book_url={}&chapter_url={}&url={}&eink=1",
                qenc(&q.source),
                qenc(&q.book),
                qenc(chapter_url),
                qenc(src)
            );
            let max_h = budget.saturating_sub(lead + 1).max(1) * spec.line;
            out.push_str(&format!(
                "<div style=\"text-align:center;margin-top:{gap}px\"><img src=\"{proxy}\" alt=\"{alt}\" style=\"display:block;max-width:100%;max-height:{max_h}px;margin:0 auto\"></div>",
                gap = gap,
                proxy = proxy,
                alt = esc(alt),
                max_h = max_h
            ));
        }
    }
    out
}
