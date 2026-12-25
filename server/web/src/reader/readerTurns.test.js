import test from 'node:test';
import assert from 'node:assert/strict';
import { createTurnController } from './readerTurns.js';

function makeEl() {
  return {
    scrollLeft: 0,
    scrollTop: 0,
    clientHeight: 100,
    scrollHeight: 1000,
    scrollToCalls: [],
    scrollByCalls: [],
    scrollTo(opts) {
      this.scrollToCalls.push(opts);
    },
    scrollBy(opts) {
      this.scrollByCalls.push(opts);
    },
  };
}

function makePages(n) {
  return Array.from({ length: n }, (_, i) => ({ fragments: [{ paraIndex: i }] }));
}

function makeTurns(overrides = {}) {
  const st = {
    el: null,
    viewW: 300,
    pages: [],
    pageIndex: 0,
    pageCount: 1,
    current: null,
    currentPos: 0,
    contentLoading: false,
    contentError: '',
    restored: false,
    nextPos: -1,
    prevPos: -1,
    suppress: false,
    paged: true,
    fade: true,
    spread: false,
    pageW: 300,
    autoOn: false,
    turn: null,
    toasts: [],
    opened: [],
    recorded: [],
    saved: [],
    timers: [],
    cleared: [],
    paginateCalls: 0,
    applied: 0,
    now: 0,
  };
  const turns = createTurnController({
    tick: async () => {},
    getScrollEl: () => st.el,
    getViewW: () => st.viewW,
    getPages: () => st.pages,
    setPages: (v) => {
      st.pages = v;
    },
    getPageIndex: () => st.pageIndex,
    setPageIndex: (i) => {
      st.pageIndex = i;
    },
    getPageCount: () => st.pageCount,
    countForPages: (list) => Math.max(1, list.length),
    getCurrent: () => st.current,
    getCurrentPos: () => st.currentPos,
    setCurrentPos: (v) => {
      st.currentPos = v;
    },
    setCurrent: (v) => {
      st.current = v;
    },
    getContentLoading: () => st.contentLoading,
    setContentLoading: (v) => {
      st.contentLoading = v;
    },
    setContentError: (v) => {
      st.contentError = v;
    },
    setRestored: (v) => {
      st.restored = v;
    },
    getNextPos: () => st.nextPos,
    getPrevPos: () => st.prevPos,
    getAutoOn: () => st.autoOn,
    setSuppress: (v) => {
      st.suppress = v;
    },
    getIsPaged: () => st.paged,
    getIsFade: () => st.fade,
    getSpread: () => st.spread,
    getPageW: () => st.pageW,
    loadChapterPages: async () => null,
    schedulePaginate: () => {
      st.paginateCalls += 1;
    },
    applyPageScroll: () => {
      st.applied += 1;
    },
    progress: {
      recordRatio: (r) => st.recorded.push(r),
      saveNow: (r) => st.saved.push(r),
      cancelSnap: () => {},
    },
    stats: { addChapter: () => {} },
    showToast: (m) => st.toasts.push(m),
    blocksPlainChars: () => 0,
    autoStop: () => {},
    openChapter: async (pos, opts) => {
      st.opened.push({ pos, opts });
    },
    onTurnChange: (v) => {
      st.turn = v;
    },
    now: () => st.now,
    setTimer: (fn, ms) => {
      st.timers.push({ fn, ms });
      return st.timers.length;
    },
    clearTimer: (h) => {
      st.cleared.push(h);
    },
    prefersReducedMotion: () => false,
    ...overrides,
  });
  return { turns, st };
}

test('cancelTurnQueue 清空排队计数、撤销动画层', () => {
  const { turns, st } = makeTurns();
  st.el = makeEl();
  st.current = { content: 'x' };
  st.pages = makePages(10);
  st.pageCount = 10;
  turns.nextPage();
  assert.equal(turns.getNavPending(), 1);
  assert.equal(turns.getNavBurst(), 1);
  turns.cancelTurnQueue();
  assert.equal(turns.getNavPending(), 0);
  assert.equal(turns.getNavBurst(), 0);
  assert.equal(turns.getTurn(), null);
});

test('setPage 同页不动作、越界钳制到首页/末页', async () => {
  const { turns, st } = makeTurns();
  st.el = makeEl();
  st.fade = false;
  st.pageCount = 3;
  st.pageIndex = 0;

  await turns.setPage(0);
  assert.equal(st.el.scrollToCalls.length, 0);

  await turns.setPage(99);
  assert.equal(st.pageIndex, 2);
  assert.equal(st.el.scrollToCalls.at(-1).left, 600);

  await turns.setPage(-5);
  assert.equal(st.pageIndex, 0);
  assert.equal(st.el.scrollToCalls.at(-1).left, 0);
  assert.deepEqual(st.recorded, [1, 0]);
});

test('setPage 相邻页在仿真模式下入队而不是直接跳页', async () => {
  const { turns, st } = makeTurns();
  st.el = makeEl();
  st.fade = true;
  st.pageCount = 5;
  st.pageIndex = 0;
  st.current = { content: 'x' };
  st.pages = makePages(5);

  await turns.setPage(1);
  assert.equal(turns.getNavPending(), 1);
  assert.equal(st.pageIndex, 0);
  assert.equal(st.el.scrollToCalls.length, 0);

  turns.cancelTurnQueue();
  await turns.setPage(4);
  assert.equal(turns.getNavPending(), 0);
  assert.equal(st.pageIndex, 4);
  assert.equal(st.applied, 1);
  assert.deepEqual(st.recorded.at(-1), 1);
  turns.cancelTurnQueue();
});

test('单页 paged 用覆盖动画，结束后提交到目标页', async () => {
  const { turns, st } = makeTurns();
  st.el = makeEl();
  st.fade = false;
  st.spread = false;
  st.pages = makePages(3);
  st.pageCount = 3;
  st.pageIndex = 0;
  st.current = { content: 'x' };

  const done = turns.animateTurn(
    { chapterIndex: 0, pageIndex: 1, pages: st.pages },
    1,
    260
  );
  await new Promise((resolve) => setTimeout(resolve, 25));
  const turn = turns.getTurn();
  assert.ok(turn, '应创建覆盖翻页层');
  assert.equal(turn.mode, 'cover');
  assert.equal(turn.duration, 260);

  turns.onTurnEnd({ detail: { id: turn.id } });
  assert.equal(await done, true);
  assert.equal(st.pageIndex, 1);
  assert.equal(st.el.scrollLeft, 300);
  assert.equal(turns.getTurn(), null);
});

test('双页 paged 仍然直接提交，不创建覆盖层', async () => {
  const { turns, st } = makeTurns();
  st.el = makeEl();
  st.fade = false;
  st.spread = true;
  st.pages = makePages(3);
  st.pageCount = 3;
  st.current = { content: 'x' };

  const done = await turns.animateTurn(
    { chapterIndex: 0, pageIndex: 1, pages: st.pages },
    1,
    260
  );
  assert.equal(done, true);
  assert.equal(turns.getTurn(), null);
  assert.equal(st.pageIndex, 1);
  assert.equal(st.el.scrollLeft, 300);
});

test('noteNavInput 在 520ms 窗口内累计，上限 12 且只缩短不回长', () => {
  const { turns, st } = makeTurns();
  st.now = 1000;
  for (let i = 0; i < 20; i += 1) turns.noteNavInput();
  assert.equal(turns.getNavBurst(), 12);
});

test('pump 在 navPending=0 时直接返回，不创建翻页层', async () => {
  const { turns, st } = makeTurns();
  st.el = makeEl();
  st.current = { content: 'x' };
  await turns.pump();
  assert.equal(st.turn, null);
  assert.equal(turns.isTurning(), false);
  assert.equal(turns.getNavPending(), 0);
});

test('prevPage 在首页且无上一章时提示，滚动模式按视口滚动', () => {
  const { turns, st } = makeTurns();
  st.el = makeEl();
  st.pageCount = 1;
  st.pageIndex = 0;
  turns.prevPage();
  assert.deepEqual(st.toasts, ['已经是第一页']);

  st.paged = false;
  st.el.scrollTop = 500;
  turns.prevPage();
  assert.equal(st.el.scrollByCalls.at(-1).top, -Math.max(120, 100 * 0.9));
});

test('scroll 模式到底部时 nextPage 进入下一章', () => {
  const { turns, st } = makeTurns();
  st.el = makeEl();
  st.paged = false;
  st.nextPos = 3;
  st.el.scrollTop = 900;
  turns.nextPage();
  assert.equal(st.opened.length, 1);
  assert.equal(st.opened[0].pos, 3);
  assert.deepEqual(st.opened[0].opts, { ratio: 0 });
});

test('beginDrag 只接管单页覆盖模式里的章内相邻页', () => {
  const { turns, st } = makeTurns({ getIsFade: () => false });
  st.el = makeEl();
  st.current = { blocks: [] };
  st.pages = makePages(3);
  st.pageCount = 3;
  st.pageIndex = 1;

  assert.equal(turns.beginDrag(1), true);
  assert.equal(st.turn.mode, 'cover');
  assert.equal(st.turn.drag, true);
  assert.equal(st.turn.dir, 1);
  assert.equal(st.suppress, true, '拖动期间底层滚动被抑制');
  turns.cancelTurnQueue();

  st.pageIndex = 2;
  assert.equal(turns.beginDrag(1), false, '末页不接管');
  st.pageIndex = 0;
  assert.equal(turns.beginDrag(-1), false, '首页不接管');
  st.pageIndex = 1;
  assert.equal(turns.beginDrag(0), false, '无效方向不接管');
});

test('beginDrag 在仿真翻页/双页/关闭动画时不接管', () => {
  const base = () => {
    const x = makeTurns({ getIsFade: () => false });
    x.st.el = makeEl();
    x.st.current = { blocks: [] };
    x.st.pages = makePages(3);
    x.st.pageCount = 3;
    x.st.pageIndex = 1;
    return x;
  };
  let x = base();
  assert.equal(x.turns.beginDrag(1), true);
  x.turns.cancelTurnQueue();

  x = makeTurns(); // fade 默认 true
  x.st.el = makeEl();
  x.st.current = { blocks: [] };
  x.st.pages = makePages(3);
  x.st.pageCount = 3;
  x.st.pageIndex = 1;
  assert.equal(x.turns.beginDrag(1), false);

  x = makeTurns({ getIsFade: () => false, getSpread: () => true });
  x.st.el = makeEl();
  x.st.current = { blocks: [] };
  x.st.pages = makePages(3);
  x.st.pageCount = 3;
  x.st.pageIndex = 1;
  assert.equal(x.turns.beginDrag(1), false);

  x = makeTurns({ getIsFade: () => false, getTurnAnimation: () => false });
  x.st.el = makeEl();
  x.st.current = { blocks: [] };
  x.st.pages = makePages(3);
  x.st.pageCount = 3;
  x.st.pageIndex = 1;
  assert.equal(x.turns.beginDrag(1), false);
});

test('endDrag 过阈值提交下一页，未过阈值弹回原页', async () => {
  const { turns, st } = makeTurns({ getIsFade: () => false });
  st.el = makeEl();
  st.current = { blocks: [] };
  st.pages = makePages(3);
  st.pageCount = 3;
  st.pageIndex = 0;

  assert.equal(turns.beginDrag(1), true);
  turns.updateDrag(0.4);
  const done = turns.endDrag(true);
  turns.onTurnEnd({ detail: { id: st.turn.id } });
  assert.equal(await done, true);
  assert.equal(st.pageIndex, 1, '提交后落在目标页');
  assert.equal(st.turn, null);
  assert.equal(st.suppress, false);

  assert.equal(turns.beginDrag(1), true);
  turns.updateDrag(0.1);
  const back = turns.endDrag(false);
  turns.onTurnEnd({ detail: { id: st.turn.id } });
  assert.equal(await back, false);
  assert.equal(st.pageIndex, 1, '弹回不改变页码');
  assert.equal(st.turn, null);
  assert.equal(st.suppress, false);
});
