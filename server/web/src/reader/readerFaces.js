// 页面「面」模型：把一页拆成正面内容和背面透印。
//
// 透印不是翻页动画的附属效果，而是每一面纸自带的属性：
// - 跨页时按真实书页配对：左页（偶数索引）的背面是上一页，右页（奇数索引）
//   的背面是下一页；
// - 单页时按 SINGLE_FACE_POLICY 处理，默认 recto：每一页都当成右页，背面是
//   下一页。这样单页模式现有的「透印 = 下一页」行为不变。
//
// 翻页动画和底层页带都从这里取面，保证动画开始/结束时的面与静态页带完全一致。

export const SINGLE_FACE_POLICY = 'recto';

function isPageIndex(n) {
  return Number.isInteger(n) && n >= 0;
}

// 一屏内的槽位 -> 扁平页索引。per 为 1 或 2。
export function faceIndex(viewIndex, slot, per = 1) {
  const step = per === 2 ? 2 : 1;
  return (Number(viewIndex) || 0) * step + (Number(slot) || 0);
}

export function facePage(pages, index) {
  const list = Array.isArray(pages) ? pages : [];
  if (!isPageIndex(index) || index >= list.length) return null;
  return list[index] || null;
}

// 返回透印页的扁平索引，没有可透印的页时返回 -1。
export function ghostIndexFor(pages, index, { spread = false, policy = SINGLE_FACE_POLICY } = {}) {
  const list = Array.isArray(pages) ? pages : [];
  if (!isPageIndex(index) || index >= list.length) return -1;
  let ghost;
  if (spread || policy === 'parity') {
    ghost = index % 2 === 0 ? index - 1 : index + 1;
  } else {
    ghost = index + 1;
  }
  return ghost >= 0 && ghost < list.length ? ghost : -1;
}

export function ghostPageFor(pages, index, opts) {
  const ghostIndex = ghostIndexFor(pages, index, opts);
  return ghostIndex < 0 ? null : facePage(pages, ghostIndex);
}

// 一面纸：page 是这一面显示的内容，ghost 是同一张纸另一面的透印。
export function faceFor(pages, index, opts = {}) {
  const ghostIndex = ghostIndexFor(pages, index, opts);
  return {
    index,
    page: facePage(pages, index),
    ghostIndex,
    ghost: ghostIndex < 0 ? null : facePage(pages, ghostIndex),
  };
}

export function staticSideFor(slot, pagesPerView) {
  if (pagesPerView === 2) return slot === 0 ? 'left' : 'right';
  return 'single';
}

// 底层页带用：某个 view 的第 slot 面。
export function staticFaceFor(pages, viewIndex, slot, pagesPerView, opts = {}) {
  const per = pagesPerView === 2 ? 2 : 1;
  return faceFor(pages, faceIndex(viewIndex, slot, per), {
    ...opts,
    spread: per === 2,
  });
}

export function viewFaces(pages, viewIndex, per, opts = {}) {
  const count = per === 2 ? 2 : 1;
  const out = [];
  for (let slot = 0; slot < count; slot += 1) {
    out.push(staticFaceFor(pages, viewIndex, slot, count, opts));
  }
  return out;
}

// 翻页场景：动画开始和结束时的面必须分别等于旧/新静态页带。
// panels 是不动的底页，leaf 是翻动的那张纸；两者都由 face 驱动。
export function buildTurnScene(turn, { pageW = 0, viewW = 0 } = {}) {
  if (!turn) return null;

  const spread = !!turn.spread;
  const per = spread ? 2 : 1;
  const dir = Number(turn.dir) > 0 ? 1 : -1;
  const oldIndex = Math.max(0, Number(turn.oldIndex) || 0);
  const newIndex = Math.max(0, Number(turn.newIndex) || 0);
  const oldView = viewFaces(turn.oldPages, oldIndex, per, { spread });
  const newView = viewFaces(turn.newPages, newIndex, per, { spread });

  const width = Math.max(0, Number(pageW) || 0);
  const fullWidth = Math.max(width, Number(viewW) || 0);

  let panels;
  let leaf;

  if (spread) {
    if (dir > 0) {
      // 向前翻：左页不动，右页翻走，露出新右页。
      panels = [
        { key: 'static-left', left: 0, width, face: oldView[0] },
        { key: 'underlay-right', left: width, width, face: newView[1] },
      ];
      leaf = { left: width, width, kind: 'out', front: oldView[1], back: newView[0] };
    } else {
      // 向后翻：右页不动，左页翻走，露出新左页。
      panels = [
        { key: 'underlay-left', left: 0, width, face: newView[0] },
        { key: 'static-right', left: width, width, face: oldView[1] },
      ];
      leaf = { left: 0, width, kind: 'in', front: oldView[0], back: newView[1] };
    }
  } else if (dir > 0) {
    panels = [{ key: 'underlay', left: 0, width: fullWidth, face: newView[0] }];
    leaf = { left: 0, width, kind: 'out', front: oldView[0], back: newView[0] };
  } else {
    // 单页向后：纸从背面开始，正面朝读者转回来。
    panels = [{ key: 'underlay', left: 0, width: fullWidth, face: oldView[0] }];
    leaf = { left: 0, width, kind: 'in-single', front: newView[0], back: oldView[0] };
  }

  return {
    spread,
    dir,
    per,
    oldIndex,
    newIndex,
    panels,
    leaf,
    startFaces: oldView,
    landingFaces: newView,
  };
}
