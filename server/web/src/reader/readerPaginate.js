// 块级分页器：把「已测量好的语义块」装进固定高度的页面。
//
// 这里刻意不碰 DOM，也不依赖 CSS columns：阅读器先用隐藏测量层拿到每个块的
// 真实高度、行盒和表格行高，再由这个纯函数决定分页。这样 paged / fade 共用
// 同一套页模型，滚动模式也能复用同一份块渲染器。
//
// 约定：
// - metric.height 是块内容高度，不含上下 margin；
// - marginTop / marginBottom 与 CSS 一致，相邻块按 max() 折叠；
// - text / heading / li / code 通过 lines 切分，table 通过 bodyRows 切分；
// - 切分后的续块 marginTop=0，页尾半块 marginBottom=0，避免页边界多出空行。

const EPS = 0.5;

// 锚点偏移统一按 Unicode 码点计数（与 Rust 的 char 计数一致）；
// 行盒切分用的是 JS 字符串下标（UTF-16），这里只转换锚点，不改变切页。
function codePointOffset(text, utf16Index) {
  return Array.from(String(text || '').slice(0, Math.max(0, utf16Index))).length;
}

function sumHeights(rows) {
  return (rows || []).reduce((n, r) => n + (r.height || 0), 0);
}

function firstLineHeight(m, pageHeight) {
  if (m.lines && m.lines.length) return m.lines[0].height || 0;
  if (m.bodyRows && m.bodyRows.length) {
    return (m.captionHeight || 0) + sumHeights(m.headerRows) + (m.bodyRows[0].height || 0);
  }
  // 原子块（图片、公式、分隔线）不要求整块都塞进当前页，否则标题会被过度推走。
  return Math.min(m.height || 0, Math.max(1, pageHeight * 0.25));
}

function fragmentForLines(m, start, end) {
  const lines = m.lines || [];
  const from = lines[start] ? lines[start].start : 0;
  const to = lines[end - 1] ? lines[end - 1].end : (m.text || '').length;
  const isFirst = m.first !== false && start === 0;
  // 标题/章节名被拆到下一页时，续块按普通正文渲染，避免整页都是加粗大标题。
  const type =
    (m.type === 'heading' || m.type === 'title') && !isFirst ? 'text' : m.type;
  return {
    type,
    paraIndex: m.paraIndex,
    blockIndex: m.blockIndex,
    itemIndex: m.itemIndex,
    charStart: codePointOffset(m.text, from),
    text: (m.text || '').slice(from, to),
    first: isFirst,
    last: end >= lines.length,
    marker: isFirst ? m.marker || '' : '',
    level: m.level || 0,
  };
}

function fragmentForTable(m, start, end, includeCaption) {
  const headers = m.headerRows || [];
  const body = m.bodyRows || [];
  return {
    type: 'table',
    paraIndex: m.paraIndex,
    blockIndex: m.blockIndex,
    itemIndex: m.itemIndex,
    charStart: 0,
    caption: includeCaption ? m.caption || '' : '',
    rows: [...headers.map((h) => h.row), ...body.slice(start, end).map((r) => r.row)],
    headerCount: headers.length,
    first: m.first !== false && start === 0,
    last: end >= body.length,
  };
}

function fragmentForWhole(m) {
  if (m.type === 'table') {
    return fragmentForTable(m, 0, (m.bodyRows || []).length, true);
  }
  const out = {
    type: m.type,
    paraIndex: m.paraIndex,
    blockIndex: m.blockIndex,
    itemIndex: m.itemIndex,
    charStart: 0,
    text: m.text || '',
    first: true,
    last: true,
  };
  if (m.type === 'li') {
    out.marker = m.marker || '';
    out.level = m.level || 0;
  }
  if (m.type === 'math') out.mathml = m.mathml || '';
  if (m.type === 'image') {
    out.src = m.src || '';
    out.alt = m.alt || '';
  }
  if (m.type === 'meta') {
    out.author = m.author || '';
    out.origin = m.origin || '';
    out.chapter = m.chapter || 0;
    out.total = m.total || 0;
    out.stale = !!m.stale;
  }
  return out;
}

/**
 * @param {object} opts
 * @param {Array} opts.metrics 已测量块（见文件头约定）
 * @param {number} opts.pageHeight 页面内容区高度（px）
 * @returns {Array<{fragments: Array}>}
 */
export function packPages({ metrics = [], pageHeight = 0 } = {}) {
  const list = metrics.map((m) => ({ ...m }));
  const pages = [];
  let page = { fragments: [] };
  let used = 0;
  let prevMargin = 0;

  const pushPage = () => {
    if (page.fragments.length) pages.push(page);
    page = { fragments: [] };
    used = 0;
    prevMargin = 0;
  };

  const add = (fragment, height, marginBottom, marginTop) => {
    const gap = Math.max(prevMargin, marginTop || 0);
    used += gap + (height || 0);
    page.fragments.push(fragment);
    prevMargin = marginBottom || 0;
  };

  let i = 0;
  while (i < list.length) {
    const m = list[i];
    const gap = Math.max(prevMargin, m.marginTop || 0);
    const avail = pageHeight - used - gap;
    const hasLines = !!(m.lines && m.lines.length);
    const hasRows = !!(m.bodyRows && m.bodyRows.length);
    const splittable = hasLines || hasRows;

    // 整块放得下（或本身不可切分）
    if (!splittable || (m.height || 0) <= avail + EPS) {
      if (!splittable && (m.height || 0) > avail + EPS) {
        if (page.fragments.length) {
          pushPage();
          continue;
        }
        // 单块比整页还高：独占一页并允许溢出，至少不会死循环。
        add(fragmentForWhole(m), m.height, m.marginBottom, m.marginTop);
        i += 1;
        continue;
      }
      if (m.keepWithNext && page.fragments.length && i + 1 < list.length) {
        const next = list[i + 1];
        const need =
          (m.height || 0) +
          Math.max(m.marginBottom || 0, next.marginTop || 0) +
          firstLineHeight(next, pageHeight);
        if (need > avail + EPS) {
          pushPage();
          continue;
        }
      }
      add(
        !splittable
          ? fragmentForWhole(m)
          : hasRows
            ? fragmentForTable(m, 0, m.bodyRows.length, m.first !== false)
            : fragmentForLines(m, 0, (m.lines || []).length),
        m.height,
        m.marginBottom,
        m.marginTop
      );
      i += 1;
      continue;
    }

    if (avail <= EPS) {
      if (page.fragments.length) {
        pushPage();
        continue;
      }
      // 页首块的 margin 本身就超过整页（极小视口/异常样式）：强制放下，
      // 否则 pushPage 对空页无效，会在这里死循环。
      add(
        !splittable
          ? fragmentForWhole(m)
          : hasRows
            ? fragmentForTable(m, 0, m.bodyRows.length, m.first !== false)
            : fragmentForLines(m, 0, (m.lines || []).length),
        m.height,
        m.marginBottom,
        0
      );
      i += 1;
      continue;
    }

    if (hasLines) {
      let n = 0;
      let h = 0;
      while (n < m.lines.length && h + m.lines[n].height <= avail + EPS) {
        h += m.lines[n].height;
        n += 1;
      }
      if (n === 0) {
        if (page.fragments.length) {
          pushPage();
          continue;
        }
        // 单行都放不下：放一行并允许溢出。
        n = 1;
        h = m.lines[0].height;
      }
      const last = n >= m.lines.length;
      add(fragmentForLines(m, 0, n), h, last ? m.marginBottom : 0, m.marginTop);
      if (last) {
        i += 1;
      } else {
        const rest = m.lines.slice(n);
        list[i] = {
          ...m,
          lines: rest,
          // 续段只剩一部分行：高度必须按剩余行重算，否则下一轮会拿整段高度
          // 误判“放不下”，在页尾留下不必要的空白。
          height: rest.reduce((s, l) => s + (l.height || 0), 0),
          marginTop: 0,
          first: false,
        };
        pushPage();
      }
      continue;
    }

    // 表格：续页重复表头，caption 只出现在第一段。
    const headerH = sumHeights(m.headerRows);
    const captionH = m.captionHeight || 0;
    if (captionH + headerH > avail + EPS) {
      if (page.fragments.length) {
        pushPage();
        continue;
      }
      // 表头 + caption 本身超过一页：先放一段，允许溢出。
    }
    let availRows = avail - captionH - headerH;
    let n = 0;
    let h = 0;
    while (n < m.bodyRows.length && h + m.bodyRows[n].height <= availRows + EPS) {
      h += m.bodyRows[n].height;
      n += 1;
    }
    if (n === 0) {
      if (page.fragments.length) {
        pushPage();
        continue;
      }
      n = 1;
      h = m.bodyRows[0].height;
    }
    const last = n >= m.bodyRows.length;
    add(
      fragmentForTable(m, 0, n, captionH > 0),
      captionH + headerH + h,
      last ? m.marginBottom : 0,
      m.marginTop
    );
    if (last) {
      i += 1;
    } else {
      const rest = m.bodyRows.slice(n);
      list[i] = {
        ...m,
        bodyRows: rest,
        captionHeight: 0,
        height: headerH + rest.reduce((s, r) => s + (r.height || 0), 0),
        marginTop: 0,
        first: false,
      };
      pushPage();
    }
  }

  if (page.fragments.length) pages.push(page);
  return pages;
}

// 给 UI 用：找出包含某一段落的分页（返回页序号，找不到返回 -1）。
export function pageForPara(pages, paraIndex) {
  if (paraIndex < 0) return -1;
  for (let p = 0; p < pages.length; p += 1) {
    if (pages[p].fragments.some((f) => f.paraIndex === paraIndex)) return p;
  }
  return -1;
}
