// 跨端阅读位置：章节内的「块序号 + 块内偏移」。
//
// 页码只用于当前设备显示，不能跨设备/跨字号保存；章内比例也只是近似。
// 语义块是 SPA 与 /k 共用的正文模型，所以锚点记为：
//   block  : 本章语义块序号（0 起，不含页眉/章节标题）
//   item   : 列表块内的条目序号；其他块为 0
//   offset : 文字块内的字符偏移；图片/表格/分隔线为 0
//
// 任何一段缺失或越界都返回 null，调用方回退旧的 position 比例。

function int(v) {
  const n = Number(v);
  return Number.isInteger(n) && n >= 0 ? n : -1;
}

export function makeAnchor(block, item = 0, offset = 0) {
  const b = int(block);
  if (b < 0) return null;
  return { block: b, item: Math.max(0, int(item)), offset: Math.max(0, int(offset)) };
}

export function sanitizeAnchor(raw) {
  if (!raw || typeof raw !== 'object') return null;
  return makeAnchor(raw.block, raw.item, raw.offset);
}

export function anchorFromFragment(f) {
  if (!f) return null;
  return makeAnchor(f.blockIndex, f.itemIndex, f.charStart);
}

export function sameSpot(a, b) {
  return !!a && !!b && a.block === b.block && a.item === b.item;
}

// 当前屏第一个正文片段。页眉/章节标题的 blockIndex=-1，跳过。
export function anchorForView(pages, pageIndex, pagesPerView = 1) {
  if (!Array.isArray(pages) || !pages.length) return null;
  const start = Math.max(0, pageIndex) * Math.max(1, pagesPerView);
  const end = Math.min(pages.length, start + Math.max(1, pagesPerView));
  for (let i = start; i < end; i += 1) {
    for (const f of pages[i].fragments || []) {
      const a = anchorFromFragment(f);
      if (a) return a;
    }
  }
  return null;
}

// 段落序号（pageBlocks 的 paraIndex）→ 锚点。滚动模式当前视口顶部只有段落，
// 没有行级偏移，所以 offset=0；分页模式优先用 anchorForView（带续段偏移）。
export function anchorForPara(pages, paraIndex) {
  if (!Array.isArray(pages) || !Number.isInteger(paraIndex) || paraIndex < 0) return null;
  for (const page of pages) {
    for (const f of page.fragments || []) {
      if (f.paraIndex === paraIndex) return anchorFromFragment(f);
    }
  }
  return null;
}

// 锚点落在哪一个扁平片段上（pages 展开），没有则 -1。
// 同一块被切成多页时，取 charStart <= offset 的最后一个片段；
// 图片/表格等不可切分块直接取第一次出现。
export function fragmentIndexForAnchor(pages, anchor) {
  const a = sanitizeAnchor(anchor);
  if (!a || !Array.isArray(pages)) return -1;
  let hit = -1;
  let flat = 0;
  for (const page of pages) {
    for (const f of page.fragments || []) {
      if (!sameSpot(anchorFromFragment(f), a)) {
        flat += 1;
        continue;
      }
      const start = Math.max(0, Number(f.charStart) || 0);
      if (start <= a.offset) hit = flat;
      flat += 1;
    }
  }
  return hit;
}

// 锚点所在的页对象下标（pages 数组的一项，不是一个 fragment）。
// 分页模式必须先换算成页对象，再按 pagesPerView 换算视口；直接拿 fragment
// 的扁平序号会随一页里的段落数膨胀，最后被夹到末页（曾出现过跨端恢复总到末页）。
export function pageIndexForAnchor(pages, anchor) {
  const a = sanitizeAnchor(anchor);
  if (!a || !Array.isArray(pages)) return -1;
  let hit = -1;
  for (let i = 0; i < pages.length; i += 1) {
    for (const f of pages[i].fragments || []) {
      if (!sameSpot(anchorFromFragment(f), a)) continue;
      const start = Math.max(0, Number(f.charStart) || 0);
      if (start <= a.offset) hit = i;
    }
  }
  return hit;
}

export function fragmentForAnchor(pages, anchor) {
  let i = 0;
  const target = fragmentIndexForAnchor(pages, anchor);
  if (target < 0) return null;
  for (const page of pages) {
    for (const f of page.fragments || []) {
      if (i === target) return f;
      i += 1;
    }
  }
  return null;
}
