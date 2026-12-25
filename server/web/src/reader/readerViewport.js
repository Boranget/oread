// 视口与分页：测量可视区、生成页带、抓/还原段落锚点、图片尺寸变化后的重排。
// 从 Reader.svelte 原样下沉。pages/pageIndex/viewW/viewH/pending* 仍属组件状态，
// 一律通过 getter/setter 注入；paginateSeq 与防抖定时器只在控制器内部。
// packPages / pageForPara / progress 由调用方注入，纯逻辑可在 node --test 下覆盖。

import {
  anchorForPara,
  anchorForView,
  fragmentForAnchor,
  pageIndexForAnchor,
  sanitizeAnchor,
} from './readerAnchor.js';

export function createViewportController({
  tick,
  getScrollEl,
  getProbe,
  getPendingProbe,
  getViewW,
  getViewH,
  setViewW,
  setViewH,
  getPageBlocks,
  getPages,
  setPages,
  getPageIndex,
  setPageIndex,
  getPageCount,
  getPagesPerView,
  getIsPaged,
  getImgSig,
  getCurrent,
  setSuppress,
  setPendingData,
  setPendingPos,
  packPages,
  pageForPara,
  progress,
  cancelTurns,
  getIsTurning,
  markPending,
  // 延时器可注入：默认就是原生 setTimeout/clearTimeout，时序常量（0ms / 60ms）不变。
  defer = (fn, ms) => setTimeout(fn, ms),
  cancelDefer = (id) => clearTimeout(id),
} = {}) {
  let paginateSeq = 0;
  let paginateTimer = null;

  function measureViewport() {
    const el = getScrollEl();
    if (!el) return;
    setViewW(el.clientWidth || getViewW());
    setViewH(el.clientHeight || getViewH());
  }

  function pageContentHeight() {
    return Math.max(1, getViewH() - 36);
  }

  // 页数的唯一来源：当前 pages + 跨页模式。任何测量先更新 pages，
  // pageCount 只由组件侧响应式语句派生，不再命令式覆盖。
  function countForPages(list) {
    return Math.max(1, Math.ceil(list.length / getPagesPerView()));
  }

  // 重新测量当前章并生成 pages[]。滚动模式只生成一整页连续流。
  async function paginateNow() {
    const seq = ++paginateSeq;
    if (!getIsPaged()) {
      const blocks = getPageBlocks();
      setPages(blocks.length ? [{ fragments: blocks }] : []);
      return getPages();
    }
    await tick();
    if (seq !== paginateSeq) return getPages();
    const probe = getProbe();
    if (!probe || !getViewW() || !getViewH()) return getPages();
    const metrics = probe.measure();
    const packed = packPages({ metrics, pageHeight: pageContentHeight() });
    if (seq !== paginateSeq) return getPages();
    setPages(packed);
    setPageIndex(Math.min(Math.max(getPageIndex(), 0), Math.max(0, countForPages(packed) - 1)));
    return getPages();
  }

  // 跨章预排版：把目标章渲染进第二份隐藏测量层，拿到 pages 后再启动动画。
  // 测量期间图片可能刚好解码完成（imgSig 变化、占位高度失效），此时要等
  // 测量层按真实尺寸重绘后再量一次；否则动画会拿占位高度分出的页去翻。
  async function paginateData(data, pos) {
    setPendingData(data);
    setPendingPos(pos);
    try {
      let sig = getImgSig();
      for (let attempt = 0; attempt < 4; attempt += 1) {
        await tick();
        const probe = getPendingProbe();
        if (!probe || !getViewW() || !getViewH()) return null;
        const metrics = probe.measure();
        if (sig !== getImgSig()) {
          sig = getImgSig();
          continue;
        }
        const packed = packPages({ metrics, pageHeight: pageContentHeight() });
        return { pages: packed };
      }
      // 图片持续变化：用最后一轮测量结果兜底，至少不会卡住翻页。
      const probe = getPendingProbe();
      const metrics = probe ? probe.measure() : [];
      const packed = packPages({ metrics, pageHeight: pageContentHeight() });
      return { pages: packed };
    } finally {
      setPendingData(null);
      setPendingPos(-1);
    }
  }

  // 重排锚点：记录「当前视口左上角所在的段落」，而不是一个 0..1 的比例。
  // 比例在分页下会随每页行数漂移（同样的比例落到的页会变），段落锚点更稳。
  // 如果视口顶部落在某段的续段上（段首在上一页/上方），就返回 -1 交给比例兜底，
  // 否则 pageForPara/querySelector 会把位置拉回段首，造成重排后向上跳一页。
  function captureAnchorPara() {
    const el = getScrollEl();
    if (!el) return -1;
    const pages = getPages();
    const perView = getPagesPerView();
    if (getIsPaged()) {
      if (!pages.length) return -1;
      const start = getPageIndex() * perView;
      for (let p = start; p < Math.min(pages.length, start + perView); p += 1) {
        const f = pages[p].fragments.find((x) => x.paraIndex >= 0);
        if (f) return f.first === false ? -1 : f.paraIndex;
      }
      return -1;
    }
    const host = el.getBoundingClientRect();
    const nodes = el.querySelectorAll('[data-para]');
    for (const node of nodes) {
      const r = node.getBoundingClientRect();
      if (r.bottom - host.top > 2) {
        // 段首在视口上方：按段落定位会跳回段首，改用比例。
        if (r.top - host.top < -2) return -1;
        return Number(node.dataset.para);
      }
    }
    return -1;
  }

  function applyPageScroll() {
    const el = getScrollEl();
    if (!el || !getIsPaged()) return;
    setSuppress(true);
    el.scrollLeft = getPageIndex() * Math.max(1, getViewW());
    defer(() => {
      setSuppress(false);
    }, 0);
  }

  async function restoreAnchorPage(anchor, ratio) {
    const el = getScrollEl();
    if (getIsPaged()) {
      // 页带宽度/页数可能刚变：等新 pages 挂到 DOM 后再设 scrollLeft，
      // 否则会把页码设到旧页带的范围内（重排/模式切换后跳回第一页）。
      await tick();
      if (anchor >= 0) {
        const p = pageForPara(getPages(), anchor);
        if (p >= 0) {
          setPageIndex(
            Math.min(Math.floor(p / getPagesPerView()), Math.max(0, getPageCount() - 1))
          );
          applyPageScroll();
          return true;
        }
      }
      progress.applyRatio(ratio);
      return false;
    }
    await tick();
    if (!el) return false;
    if (anchor >= 0) {
      const node = el.querySelector(`[data-para="${anchor}"]`);
      if (node) {
        setSuppress(true);
        const host = el.getBoundingClientRect();
        const top = node.getBoundingClientRect().top - host.top + el.scrollTop;
        el.scrollTop = Math.max(0, top - 6);
        defer(() => {
          setSuppress(false);
        }, 0);
        return true;
      }
    }
    progress.applyRatio(ratio);
    return false;
  }

  // 跨端锚点：分页模式带「块 + 块内偏移」；滚动模式顶部只能精确到段落，
  // 所以段落内部偏移归 0。没有可识别块时返回 null，调用方回退比例。
  function captureReadingAnchor() {
    if (getIsPaged()) return anchorForView(getPages(), getPageIndex(), getPagesPerView());
    const el = getScrollEl();
    const para = captureAnchorPara();
    if (el && para < 0) {
      // captureAnchorPara 在“顶部落在续段”时返回 -1；这里仍取第一个可见段，
      // 锚点落在段首，比纯比例稳定，且不会越过章节。
      const host = el.getBoundingClientRect();
      for (const node of el.querySelectorAll('[data-para]')) {
        if (node.getBoundingClientRect().bottom - host.top > 2) {
          const p = Number(node.dataset.para);
          if (Number.isInteger(p) && p >= 0) return anchorForPara(getPages(), p);
          break;
        }
      }
      return null;
    }
    return anchorForPara(getPages(), para);
  }

  async function restoreReadingAnchor(anchor, ratio) {
    const a = sanitizeAnchor(anchor);
    if (!a) {
      progress.applyRatio(ratio);
      return false;
    }
    if (getIsPaged()) {
      await tick();
      const page = pageIndexForAnchor(getPages(), a);
      if (page >= 0) {
        setPageIndex(
          Math.min(
            Math.floor(page / getPagesPerView()),
            Math.max(0, getPageCount() - 1)
          )
        );
        applyPageScroll();
        return true;
      }
      progress.applyRatio(ratio);
      return false;
    }
    await tick();
    const el = getScrollEl();
    if (!el) return false;
    const f = fragmentForAnchor(getPages(), a);
    const para = f && f.paraIndex;
    if (Number.isInteger(para) && para >= 0) {
      const node = el.querySelector(`[data-para="${para}"]`);
      if (node) {
        setSuppress(true);
        const host = el.getBoundingClientRect();
        const top = node.getBoundingClientRect().top - host.top + el.scrollTop;
        el.scrollTop = Math.max(0, top - 6);
        defer(() => {
          setSuppress(false);
        }, 0);
        return true;
      }
    }
    progress.applyRatio(ratio);
    return false;
  }

  // 真实视口/字号变化后的重排：先抓段落锚点，重排后用锚点定位。
  async function reflowKeepingPlace(mutate) {
    if (!getScrollEl()) return;
    const anchor = captureAnchorPara();
    const keep = progress.currentRatio();
    cancelTurns();
    if (mutate) mutate();
    await tick();
    measureViewport();
    await paginateNow();
    await restoreAnchorPage(anchor, keep);
    progress.recordRatio(progress.currentRatio());
  }

  function schedulePaginate() {
    cancelDefer(paginateTimer);
    paginateTimer = defer(async () => {
      if (!getCurrent() || !getIsPaged() || !getViewW() || !getViewH()) return;
      // 翻页动画进行中不要替换底层页带：等 pump 提交后再按最新图片尺寸重排。
      if (getIsTurning()) {
        markPending();
        return;
      }
      const anchor = captureAnchorPara();
      const keep = progress.currentRatio();
      await paginateNow();
      await restoreAnchorPage(anchor, keep);
    }, 60);
  }

  function dispose() {
    cancelDefer(paginateTimer);
    paginateTimer = null;
  }

  return {
    measureViewport,
    pageContentHeight,
    countForPages,
    paginateNow,
    paginateData,
    captureAnchorPara,
    captureReadingAnchor,
    applyPageScroll,
    restoreAnchorPage,
    restoreReadingAnchor,
    reflowKeepingPlace,
    schedulePaginate,
    dispose,
  };
}
