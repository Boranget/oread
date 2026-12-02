// 把隐藏测量层里的真实 DOM 读成 readerPaginate.js 需要的 metric。
//
// 文本行盒用 Range.getClientRects() 读取，再用二分查找把「第几行」换算成
// 字符偏移；这样切页后的续段仍然从同一行开始，不会因为 canvas 估算字体宽度
// 和真实排版不一致而错位。表格按 <tr> 高度切分，表头在续页重复。

const TEXT_TYPES = new Set(['text', 'heading', 'li', 'code', 'title']);

function parsePx(v) {
  const n = parseFloat(v);
  return Number.isFinite(n) ? n : 0;
}

function findTextNode(el) {
  if (!el) return null;
  if (el.nodeType === 3) return el;
  for (const node of el.childNodes) {
    const found = findTextNode(node);
    if (found) return found;
  }
  return null;
}

// 列表项的 <p> 里第一个文本节点是行首标记（•、1.），正文在 [data-text] 里。
// 测量行盒必须盯住正文，否则二分出来的偏移会对应到标记上。
function textHolder(el) {
  if (el && el.querySelector) {
    const span = el.querySelector('[data-text]');
    if (span) return span;
  }
  return el;
}

function charTop(node, offset) {
  const len = node.nodeValue ? node.nodeValue.length : 0;
  if (!len) return 0;
  const at = Math.max(0, Math.min(len - 1, offset));
  const range = document.createRange();
  range.setStart(node, at);
  range.setEnd(node, Math.min(len, at + 1));
  const rect = range.getBoundingClientRect();
  return rect.top;
}

// 找出第一个字符 top >= 行首 top 的偏移量。行首 top 单调递增，可以二分。
function firstOffsetOnLine(node, top, lo, hi) {
  let l = lo;
  let r = hi;
  while (l < r) {
    const mid = (l + r) >> 1;
    if (charTop(node, mid) >= top - 0.5) r = mid;
    else l = mid + 1;
  }
  return l;
}

function measureTextLines(el, text, totalHeight) {
  const node = findTextNode(textHolder(el));
  const len = String(text || '').length;
  if (!node || !len) {
    return [{ start: 0, end: len, height: totalHeight }];
  }
  const range = document.createRange();
  range.selectNodeContents(node);
  const rects = Array.from(range.getClientRects()).filter((r) => r.height > 0);
  if (!rects.length) {
    return [{ start: 0, end: len, height: totalHeight }];
  }

  // 同一个视觉行可能因为字体回退被拆成多个 rect，按 top 归组。
  const groups = [];
  for (const r of rects) {
    const top = r.top;
    let g = groups.find((x) => Math.abs(x.top - top) < 1.5);
    if (!g) {
      g = { top, bottom: r.bottom };
      groups.push(g);
    } else {
      g.bottom = Math.max(g.bottom, r.bottom);
      g.top = Math.min(g.top, top);
    }
  }
  groups.sort((a, b) => a.top - b.top);

  const starts = [0];
  for (let i = 1; i < groups.length; i += 1) {
    const off = firstOffsetOnLine(node, groups[i].top, starts[i - 1], len);
    starts.push(Math.max(starts[i - 1], Math.min(len, off)));
  }

  // 行高必须用 CSS 的 line-height，而不是 Range 行盒高度：行盒只含字体
  // ascent/descent，通常比 line-height 小 30%+，按它装页会高估可容纳行数，
  // 渲染时被 overflow:hidden 裁掉最后几行。
  const cs = typeof getComputedStyle === 'function' ? getComputedStyle(el) : null;
  let lineH = cs ? parsePx(cs.lineHeight) : 0;
  if (!lineH || lineH < 1) lineH = totalHeight / Math.max(1, groups.length);

  const lines = [];
  for (let i = 0; i < starts.length; i += 1) {
    const start = starts[i];
    const end = i + 1 < starts.length ? starts[i + 1] : len;
    if (end <= start) continue;
    lines.push({ start, end, height: lineH });
  }
  return lines.length ? lines : [{ start: 0, end: len, height: totalHeight }];
}

function measureCodeLines(el, text, totalHeight) {
  const node = findTextNode(textHolder(el));
  const value = String(text || '');
  const cs = typeof getComputedStyle === 'function' ? getComputedStyle(el) : null;
  const fontSize = parsePx(cs && cs.fontSize) || 14;
  const lineHeight = parsePx(cs && cs.lineHeight) || fontSize * 1.5;
  if (!node || !value) {
    return [{ start: 0, end: value.length, height: totalHeight }];
  }

  const starts = [];
  let at = 0;
  for (const part of value.split('\n')) {
    starts.push(at);
    at += part.length + 1;
  }

  const lines = [];
  for (let i = 0; i < starts.length; i += 1) {
    const start = starts[i];
    const end = i + 1 < starts.length ? starts[i + 1] - 1 : value.length;
    const range = document.createRange();
    range.setStart(node, Math.min(start, node.nodeValue.length));
    range.setEnd(node, Math.min(end, node.nodeValue.length));
    const rects = Array.from(range.getClientRects()).filter((r) => r.height > 0);
    let h = lineHeight;
    if (rects.length) {
      const tops = [];
      for (const r of rects) {
        if (!tops.some((t) => Math.abs(t - r.top) < 1.5)) tops.push(r.top);
      }
      h = Math.max(lineHeight, tops.length * lineHeight);
    }
    lines.push({ start, end, height: h });
  }
  return lines;
}

function measureTable(el, block) {
  const trs = Array.from(el.querySelectorAll('tr[data-row]'));
  const caption = el.querySelector('caption');
  const captionHeight = caption ? caption.getBoundingClientRect().height : 0;
  const headerRows = [];
  const bodyRows = [];
  for (const tr of trs) {
    const idx = Number(tr.dataset.row);
    const row = block.rows && block.rows[idx];
    if (!row) continue;
    const height = tr.getBoundingClientRect().height;
    const isHeader = tr.dataset.header === '1' || row.header || row.cells.every((c) => c.header);
    (isHeader ? headerRows : bodyRows).push({ height, row });
  }
  return { captionHeight, headerRows, bodyRows };
}

function measureOne(el, block) {
  if (!el) {
    return {
      ...block,
      height: 0,
      marginTop: 0,
      marginBottom: 0,
      keepWithNext: block.type === 'meta' || block.type === 'title' || block.type === 'heading',
    };
  }
  const cs = typeof getComputedStyle === 'function' ? getComputedStyle(el) : null;
  const rect = el.getBoundingClientRect();
  const metric = {
    ...block,
    height: rect.height,
    marginTop: cs ? parsePx(cs.marginTop) : 0,
    marginBottom: cs ? parsePx(cs.marginBottom) : 0,
    keepWithNext: block.type === 'meta' || block.type === 'title' || block.type === 'heading',
  };
  if (TEXT_TYPES.has(block.type)) {
    metric.lines =
      block.type === 'code'
        ? measureCodeLines(el, block.text || '', rect.height)
        : measureTextLines(el, block.text || '', rect.height);
  } else if (block.type === 'table') {
    Object.assign(metric, measureTable(el, block));
  }
  return metric;
}

export function measureBlocks(root, blocks = []) {
  if (!root) return [];
  const nodes = Array.from(root.querySelectorAll('[data-probe]'));
  nodes.sort((a, b) => Number(a.dataset.probe) - Number(b.dataset.probe));
  return blocks.map((b, i) => measureOne(nodes[i], b));
}
