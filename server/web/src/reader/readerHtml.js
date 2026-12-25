// 阅读器正文解析：只处理后端语义块（blocks）→ 阅读器段落。
// 抽成纯函数便于 node --test 回归（相对地址、懒加载属性与 HTML 实体）。

export function plainChars(s) {
  return String(s || '')
    .replace(/<[^>]*>/g, '')
    .replace(/\s/g, '').length;
}

// 语义块的可见字符数：与 plainChars 同口径（去掉标签与空白），
// 但只走 blocks——正文 JSON 不再带 HTML，统计与空章判定都以 blocks 为准。
export function blocksPlainChars(blocks) {
  let n = 0;
  const add = (s) => {
    n += String(s || '').replace(/\s/g, '').length;
  };
  for (const b of Array.isArray(blocks) ? blocks : []) {
    if (!b) continue;
    const type = String(b.type || '');
    if (type === 'heading' || type === 'paragraph' || type === 'code' || type === 'math') {
      add(b.text);
    } else if (type === 'list') {
      for (const it of Array.isArray(b.items) ? b.items : []) add(it && it.text);
    } else if (type === 'table') {
      add(b.caption);
      for (const row of Array.isArray(b.rows) ? b.rows : []) {
        for (const cell of Array.isArray(row && row.cells) ? row.cells : []) add(cell && cell.text);
      }
    }
  }
  return n;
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

// 后端语义块（blocks）→ 阅读器段落。图片地址仍按章节 URL 归一化，
// 与旧的 HTML 解析路径共用同一套图片加载逻辑。
export function blocksToParas(blocks, base) {
  const out = [];
  const list = Array.isArray(blocks) ? blocks : [];
  for (let i = 0; i < list.length; i += 1) {
    const b = list[i];
    const type = String((b && b.type) || '');
    const push = (para, itemIndex = 0) =>
      out.push({ ...para, blockIndex: i, itemIndex: Math.max(0, itemIndex) });
    if (type === 'image') {
      const src = absImg(b.src, base);
      if (src) push({ type: 'image', src, alt: String(b.alt || '') });
    } else if (type === 'heading') {
      const text = String(b.text || '').trim();
      if (text) push({ type: 'heading', level: Number(b.level) || 2, text });
    } else if (type === 'paragraph') {
      const text = String(b.text || '').trim();
      if (text) push({ type: 'text', text });
    } else if (type === 'divider') {
      push({ type: 'divider' });
    } else if (type === 'list') {
      const items = Array.isArray(b.items) ? b.items : [];
      const counters = [];
      let itemIndex = 0;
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
        push({ type: 'li', level, marker, text }, itemIndex);
        itemIndex += 1;
      }
    } else if (type === 'code') {
      const text = String(b.text || '').replace(/[\r\n]+$/, '');
      if (text.trim()) push({ type: 'code', text });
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
        push({ type: 'table', caption, rows, text });
      }
    } else if (type === 'math') {
      const mathml = String(b.mathml || '').trim();
      const text = String(b.text || '').trim();
      if (mathml || text) push({ type: 'math', mathml, text });
    }
  }
  return out;
}

