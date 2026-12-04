import test from 'node:test';
import assert from 'node:assert/strict';
import { createViewportController } from './readerViewport.js';

function makePages(n) {
  return Array.from({ length: n }, (_, i) => ({ fragments: [{ paraIndex: i, first: true }] }));
}

function makeViewport(overrides = {}) {
  const st = {
    paged: true,
    perView: 1,
    pages: makePages(4),
    pageIndex: 0,
    pageCount: 4,
    probe: null,
    viewW: 0,
    viewH: 0,
    applied: 0,
    ratios: [],
    blocks: [],
    pendingData: null,
    pendingPos: -1,
    packed: [],
    height: null,
  };
  const el = {
    scrollLeft: 0,
    scrollTop: 0,
    clientWidth: 640,
    clientHeight: 480,
    getBoundingClientRect: () => ({ top: 0, bottom: 480 }),
    querySelectorAll: () => [],
    querySelector: () => null,
  };
  const ctl = createViewportController({
    tick: () => Promise.resolve(),
    getScrollEl: () => overrides.noEl ? null : el,
    getProbe: () => st.probe,
    getPendingProbe: () => null,
    getViewW: () => st.viewW,
    getViewH: () => st.viewH,
    setViewW: (v) => (st.viewW = v),
    setViewH: (v) => (st.viewH = v),
    getPageBlocks: () => st.blocks,
    getPages: () => st.pages,
    setPages: (v) => (st.pages = v),
    getPageIndex: () => st.pageIndex,
    setPageIndex: (v) => (st.pageIndex = v),
    getPageCount: () => st.pageCount,
    getPagesPerView: () => st.perView,
    getIsPaged: () => st.paged,
    getImgSig: () => 'sig',
    getCurrent: () => ({ url: 'u' }),
    setSuppress: () => {},
    setPendingData: (v) => (st.pendingData = v),
    setPendingPos: (v) => (st.pendingPos = v),
    packPages: ({ metrics, pageHeight }) => {
      st.height = pageHeight;
      return metrics || [];
    },
    pageForPara: (_pages, para) => para,
    progress: {
      applyRatio: (r) => st.ratios.push(r),
      currentRatio: () => 0.25,
      recordRatio: () => {},
    },
    cancelTurns: () => {},
    getIsTurning: () => false,
    markPending: () => {},
    ...overrides.extra,
  });
  return { st, el, ctl };
}

test('countForPages 按跨页模式取整，至少 1 页', () => {
  const { st, ctl } = makeViewport();
  assert.equal(ctl.countForPages([]), 1);
  assert.equal(ctl.countForPages(makePages(4)), 4);
  st.perView = 2;
  assert.equal(ctl.countForPages(makePages(4)), 2);
  assert.equal(ctl.countForPages(makePages(5)), 3);
});

test('pageContentHeight 用视口高减去上下留白，最小 1', () => {
  const { st, ctl } = makeViewport();
  st.viewH = 500;
  assert.equal(ctl.pageContentHeight(), 464);
  st.viewH = 0;
  assert.equal(ctl.pageContentHeight(), 1);
});

test('measureViewport 用容器尺寸回写，无容器时不改状态', () => {
  const { st, ctl } = makeViewport();
  ctl.measureViewport();
  assert.equal(st.viewW, 640);
  assert.equal(st.viewH, 480);
  const off = makeViewport({ noEl: true });
  off.ctl.measureViewport();
  assert.equal(off.st.viewW, 0);
});

test('paginateNow 滚动模式只生成一整页连续流', async () => {
  const { st, ctl } = makeViewport();
  st.paged = false;
  st.blocks = [{ a: 1 }, { a: 2 }];
  const out = await ctl.paginateNow();
  assert.equal(out.length, 1);
  assert.equal(out[0].fragments.length, 2);
  st.blocks = [];
  const empty = await ctl.paginateNow();
  assert.equal(empty.length, 0);
});

test('paginateNow 分页模式缺测量层或视口时不改页带', async () => {
  const { st, ctl } = makeViewport();
  st.pages = makePages(3);
  await ctl.paginateNow();
  assert.equal(st.pages.length, 3);
});

test('restoreAnchorPage 分页模式按锚点落页并夹在页数范围内', async () => {
  const { st, ctl } = makeViewport();
  st.perView = 2;
  st.pages = makePages(8);
  st.pageCount = 4;
  const ok = await ctl.restoreAnchorPage(5, 0.5);
  assert.equal(ok, true);
  assert.equal(st.pageIndex, 2);
  st.pageIndex = 0;
  const over = await ctl.restoreAnchorPage(99, 0.5);
  assert.equal(over, true);
  assert.equal(st.pageIndex, 3);
});

test('restoreAnchorPage 锚点缺失时回落到比例定位', async () => {
  const { st, ctl } = makeViewport();
  st.pages = makePages(2);
  st.pageCount = 2;
  const ok = await ctl.restoreAnchorPage(-1, 0.75);
  assert.equal(ok, false);
  assert.deepEqual(st.ratios, [0.75]);
});

test('restoreAnchorPage 滚动模式无容器时直接返回 false', async () => {
  const off = makeViewport({ noEl: true });
  off.st.paged = false;
  const ok = await off.ctl.restoreAnchorPage(3, 0.4);
  assert.equal(ok, false);
});

test('captureAnchorPara 分页模式取当前页首个段落，续段返回 -1', () => {
  const { st, ctl } = makeViewport();
  st.pages = [
    { fragments: [{ paraIndex: -1 }, { paraIndex: 3, first: true }] },
    { fragments: [{ paraIndex: 4, first: false }] },
  ];
  st.pageIndex = 0;
  assert.equal(ctl.captureAnchorPara(), 3);
  st.pageIndex = 1;
  assert.equal(ctl.captureAnchorPara(), -1);
  st.pages = [];
  assert.equal(ctl.captureAnchorPara(), -1);
});

test('captureAnchorPara 滚动模式按视口顶部找首个可见段落', () => {
  const scrollHost = {
    getBoundingClientRect: () => ({ top: 0, bottom: 480 }),
    querySelectorAll: () => [
      { dataset: { para: '2' }, getBoundingClientRect: () => ({ top: -60, bottom: -10 }) },
      { dataset: { para: '3' }, getBoundingClientRect: () => ({ top: 40, bottom: 90 }) },
    ],
  };
  const v = makeViewport({ extra: { getScrollEl: () => scrollHost } });
  v.st.paged = false;
  assert.equal(v.ctl.captureAnchorPara(), 3);
});

test('captureAnchorPara 滚动模式顶部落在续段时返回 -1', () => {
  const scrollHost = {
    getBoundingClientRect: () => ({ top: 0, bottom: 480 }),
    querySelectorAll: () => [
      { dataset: { para: '2' }, getBoundingClientRect: () => ({ top: -60, bottom: 30 }) },
    ],
  };
  const v = makeViewport({ extra: { getScrollEl: () => scrollHost } });
  v.st.paged = false;
  assert.equal(v.ctl.captureAnchorPara(), -1);
});

test('paginateData 最多测量 4 轮，图片签名不变时返回页带', async () => {
  const { st, ctl } = makeViewport();
  st.viewW = 300;
  st.viewH = 400;
  st.probe = { measure: () => makePages(2) };
  const extra = { getPendingProbe: () => ({ measure: () => makePages(2) }) };
  const v = makeViewport({ extra });
  v.st.viewW = 300;
  v.st.viewH = 400;
  const out = await v.ctl.paginateData({ url: 'x' }, 2);
  assert.equal(out.pages.length, 2);
  assert.equal(v.st.pendingData, null);
  assert.equal(v.st.pendingPos, -1);
});
