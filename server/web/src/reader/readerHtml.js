// 阅读器正文解析：优先使用后端语义块（blocks），旧服务端只有 HTML 时才回退。
// 抽成纯函数便于 node --test 回归（相对地址、懒加载属性与 HTML 实体）。

const IMG_TAG_RE = /<img\b[^>]*>/gi;

export function plainChars(s) {
  return String(s || '')
    .replace(/<[^>]*>/g, '')
    .replace(/\s/g, '').length;
}

// 读取 <img> 属性；兼容带引号/不带引号两种写法
export function imgAttr(tag, name) {
  const re = new RegExp(`\\b${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s>]+))`, 'i');
  const m = re.exec(String(tag || ''));
  return m ? (m[1] ?? m[2] ?? m[3] ?? '') : '';
}

// 懒加载属性优先（src 常是 1px 占位图），顺序与后端 pick_img_src 保持一致
export function pickImgSrc(tag) {
  for (const k of ['data-src', 'data-original', 'data-lazy-src', 'data-original-src', 'data-echo', 'data-url']) {
    const v = imgAttr(tag, k).trim();
    if (v) return v;
  }
  const src = imgAttr(tag, 'src').trim();
  if (src) return src;
  for (const k of ['srcset', 'data-srcset']) {
    const first = imgAttr(tag, k).split(',')[0].trim().split(/\s+/)[0];
    if (first) return first;
  }
  return '';
}

// 相对地址按章节页归并为绝对地址（图片代理只接 http/https）
export function absImg(raw, base) {
  const s = String(raw || '').trim();
  if (!s || /^data:/i.test(s) || /^javascript:/i.test(s)) return '';
  try {
    return new URL(s, base || (typeof location !== 'undefined' ? location.href : undefined)).href;
  } catch {
    return '';
  }
}

// LEGACY：HTML→纯文本段落，仅供旧服务端 / 缺少 blocks 的兼容路径使用。
// 新语义（heading/list/code/table/math 等）只走 blocksToParas，不要再扩展这里的解析。
export function textToParas(html) {
  const text = String(html || '')
    .replace(/<\s*(br|\/p|\/div|\/h[1-6]|\/li|\/tr|\/blockquote)\s*\/?\s*>/gi, '\n')
    .replace(/<[^>]*>/g, '')
    .replace(/&nbsp;/g, ' ')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, '&');
  return text
    .replace(/[ \t\u00a0]{2,}/g, ' ')
    .split('\n')
    .map((s) => s.trim())
    .filter(Boolean);
}

// 后端语义块（blocks）→ 阅读器段落。图片地址仍按章节 URL 归一化，
// 与旧的 HTML 解析路径共用同一套图片加载逻辑。
export function blocksToParas(blocks, base) {
  const out = [];
  for (const b of Array.isArray(blocks) ? blocks : []) {
    const type = String((b && b.type) || '');
    if (type === 'image') {
      const src = absImg(b.src, base);
      if (src) out.push({ type: 'image', src, alt: String(b.alt || '') });
    } else if (type === 'heading') {
      const text = String(b.text || '').trim();
      if (text) out.push({ type: 'heading', level: Number(b.level) || 2, text });
    } else if (type === 'paragraph') {
      const text = String(b.text || '').trim();
      if (text) out.push({ type: 'text', text });
    } else if (type === 'divider') {
      out.push({ type: 'divider' });
    } else if (type === 'list') {
      const items = Array.isArray(b.items) ? b.items : [];
      const counters = [];
      for (const it of items) {
        const text = String((it && it.text) || '').trim();
        if (!text) continue;
        const level = Math.max(0, Math.min(8, Number(it.level) || 0));
        while (counters.length <= level) counters.push(0);
        counters.length = level + 1;
        let marker;
        if (it.ordered) {
          counters[level] += 1;
          marker = `${counters[level]}.`;
        } else {
          counters[level] = 0;
          marker = level === 0 ? '•' : level === 1 ? '◦' : '▪';
        }
        out.push({ type: 'li', level, marker, text });
      }
    } else if (type === 'code') {
      const text = String(b.text || '').replace(/[\r\n]+$/, '');
      if (text.trim()) out.push({ type: 'code', text });
    } else if (type === 'table') {
      const rows = (Array.isArray(b.rows) ? b.rows : [])
        .map((row) => ({
          header: !!row.header,
          cells: (Array.isArray(row.cells) ? row.cells : [])
            .map((cell) => ({
              text: String((cell && cell.text) || '').trim(),
              colspan: Math.max(1, Math.min(64, Number(cell && cell.colspan) || 1)),
              rowspan: Math.max(1, Math.min(64, Number(cell && cell.rowspan) || 1)),
              header: !!(cell && cell.header),
            })),
        }))
        .filter((row) => row.cells.length);
      if (rows.length) {
        const caption = String(b.caption || '').trim();
        const text = [caption, ...rows.map((r) => r.cells.map((c) => c.text).join(' | '))]
          .filter(Boolean)
          .join('\n');
        out.push({ type: 'table', caption, rows, text });
      }
    } else if (type === 'math') {
      const mathml = String(b.mathml || '').trim();
      const text = String(b.text || '').trim();
      if (mathml || text) out.push({ type: 'math', mathml, text });
    }
  }
  return out;
}

// LEGACY：HTML→段落回退路径。仅用于旧服务端 / 响应缺少 blocks 的兼容场景；
// 保留 <img>，按页面顺序切成文本段 / 图片段，图片随后走代理加载。
// 新代码只需调用 blocksToParas，不要在该回退路径上增加新语义。
export function htmlToParas(html, base) {
  const src = String(html || '');
  const out = [];
  let last = 0;
  IMG_TAG_RE.lastIndex = 0;
  let m;
  while ((m = IMG_TAG_RE.exec(src))) {
    for (const t of textToParas(src.slice(last, m.index))) out.push({ type: 'text', text: t });
    const url = absImg(pickImgSrc(m[0]), base);
    if (url) out.push({ type: 'image', src: url, alt: imgAttr(m[0], 'alt') });
    last = m.index + m[0].length;
  }
  for (const t of textToParas(src.slice(last))) out.push({ type: 'text', text: t });
  return out;
}
