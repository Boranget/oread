// 装配层冒烟测试：用真实 `createReaderEngine(d)` 把控制器装起来，跑一遍 fade 翻页。
//
// 为什么需要这层：控制器拿的全是 getter 注入（`getPageW: () => d.getPageW()`），
// d 里漏一个 getter 时，svelte-check 不会跳进闭包、单测又各自直接注入 getter，
// 两边都发现不了。线上表现就是 fade 翻页抛 `TypeError: d.getPageW is not a function`。
// 这里用普通对象伪造 d（不用 Proxy 自动补齐，漏写就是真漏），把装配层跑起来。
//
// node 里没有 requestAnimationFrame：本文件自己补一个 stub，不改生产代码。

import test from 'node:test';
import assert from 'node:assert/strict';

import { createReaderEngine } from './readerEngine.js';

if (typeof globalThis.requestAnimationFrame !== 'function') {
  globalThis.requestAnimationFrame = (cb) => setTimeout(cb, 0);
}

const PAGE = (i) => ({ fragments: [{ paraIndex: i, first: true }] });

function makeScrollEl() {
  return {
    scrollLeft: 0,
    scrollTop: 0,
    clientWidth: 300,
    clientHeight: 600,
    scrollHeight: 600,
    scrollTo() {},
    scrollBy() {},
  };
}

// 最小 api 桩：只实现装配期/翻页期真会被调到的那几个方法。
function makeApi() {
  return {
    setProgress: () => Promise.resolve(),
    recordReading: () => Promise.resolve(),
    saveSettings: () => Promise.resolve(),
    settings: () => Promise.resolve(null),
    comicImage: () => Promise.resolve(''),
  };
}

// d 的字段一一对应 Reader.svelte 里的组件状态，字段名与 d 的键同源
// （getCurrentPos → currentPos）。getXxx/setXxx 由字段名生成，状态存在同一个 state 里，
// 所以 setXxx 之后 getXxx 能读到新值，和 Svelte 组件里的实际行为一致。
function makeD({ state: stateOverrides = {}, api = makeApi() } = {}) {
  const state = {
    book: { bookUrl: 'book://t', sourceId: 'src', name: '测试书' },
    seed: { name: '测试书', author: '', coverUrl: '' },
    info: null,
    chapters: [],
    current: { url: 'c1', title: '第一章', content: '正文' },
    currentPos: 0,
    pages: [PAGE(0), PAGE(1)],
    pageIndex: 0,
    pageCount: 2,
    pagesPerView: 1,
    pageBlocks: [],
    viewW: 300,
    viewH: 600,
    pageW: 300,
    probe: null,
    pendingProbe: null,
    pendingData: null,
    pendingPos: -1,
    isPaged: true,
    isFade: true,
    effSpread: 'off',
    spreadMode: 'off',
    suppress: false,
    contentLoading: false,
    contentError: '',
    restored: true,
    autoOn: false,
    autoSpeed: 30,
    prevPos: -1,
    nextPos: -1,
    panel: '',
    panelsOpen: false,
    controlsVisible: false,
    showExport: false,
    showEditor: false,
    editorSaved: false,
    turn: null,
    toast: '',
    brightness: 100,
    font: 18,
    lineHeight: 1.8,
    theme: 'light',
    readMode: 'fade',
    width: 'auto',
    fontFamily: 'serif',
    zhMode: 'off',
    tocLoading: false,
    tocError: '',
    layoutSig: 'layout',
    imgSig: 'img',
    paras: [],
    winW: 1200,
    scrollEl: makeScrollEl(),
    ...stateOverrides,
  };

  const d = {
    api,
    describeFailure: (e, what) => `${what}失败`,
    resolveStartChapter: (toc) => ({ chapters: toc || [], start: 0, ratio: 0 }),
    syncLayoutSettings: async () => ({ width: 'auto', fontFamily: 'serif' }),
    tick: async () => {},
    dispatch: () => {},
  };

  for (const [field, value] of Object.entries(state)) {
    const suffix = `${field[0].toUpperCase()}${field.slice(1)}`;
    d[`get${suffix}`] = () => state[field];
    d[`set${suffix}`] = (v) => {
      state[field] = v;
    };
  }

  return { d, state };
}

// 轮询等待条件成真：翻页动画是异步推进的，事件循环跑几轮才能看到 run=true。
async function waitFor(check, label, timeout = 2000) {
  const startedAt = Date.now();
  for (;;) {
    const value = check();
    if (value) return value;
    if (Date.now() - startedAt > timeout) assert.fail(`等待超时：${label}`);
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}

test('createReaderEngine 装配出全部控制器且关键方法是函数', () => {
  const { d } = makeD();
  const engine = createReaderEngine(d);

  for (const name of [
    'imageLoader', 'imgState', 'toastCtl', 'stats', 'auto', 'progress', 'gestures',
    'turns', 'viewport', 'chapters', 'chromeAuto', 'layout', 'boot', 'commands',
  ]) {
    assert.ok(engine[name], `缺少控制器：${name}`);
  }

  assert.equal(typeof engine.turns.animateTurn, 'function');
  assert.equal(typeof engine.turns.onTurnEnd, 'function');
  assert.equal(typeof engine.turns.getTurn, 'function');
  assert.equal(typeof engine.viewport.paginateNow, 'function');
  assert.equal(typeof engine.viewport.reflowKeepingPlace, 'function');
  assert.equal(typeof engine.chapters.openChapter, 'function');
  assert.equal(typeof engine.layout.onResize, 'function');
  assert.equal(typeof engine.chromeAuto.noteActivity, 'function');
  assert.equal(typeof engine.commands.changeMode, 'function');
  assert.equal(typeof engine.boot.loadAll, 'function');
});

test('fade 翻页：animateTurn 拿到页宽并提交到目标页', async () => {
  const { d, state } = makeD();
  const engine = createReaderEngine(d);
  const pages = [PAGE(0), PAGE(1)];
  state.pages = pages;
  state.pageIndex = 0;
  state.pageCount = 2;

  const done = engine.turns.animateTurn({ chapterIndex: 0, pageIndex: 1, pages }, 1, 100);
  const turn = await waitFor(() => {
    const current = engine.turns.getTurn();
    return current && current.run ? current : null;
  }, 'fade 翻页动画启动');

  // 页宽只可能来自 d.getPageW()：漏接线时这里已经抛错了，拿不到就说明接线正确。
  assert.equal(turn.pageW, 300);
  assert.equal(turn.dir, 1);

  engine.turns.onTurnEnd({ detail: { id: turn.id } });

  assert.equal(await done, true);
  assert.equal(state.pageIndex, 1);
  assert.equal(engine.turns.getTurn(), null);
  assert.equal(state.scrollEl.scrollLeft, 300);
  assert.equal(state.suppress, false);
});

test('d 漏写 getPageW 时 fade 翻页必须报错（接线回归守卫）', async () => {
  const { d } = makeD();
  const engine = createReaderEngine(d);
  delete d.getPageW;

  await assert.rejects(
    engine.turns.animateTurn({ chapterIndex: 0, pageIndex: 1, pages: [PAGE(0), PAGE(1)] }, 1, 100),
    /d\.getPageW is not a function/
  );
});
