import test from 'node:test';
import assert from 'node:assert/strict';
import { createChapterController } from './readerChapters.js';
import { isReadable } from './readerMath.js';

function makeChapters() {
  return [
    { title: '第一卷', url: 'v1', is_volume: true },
    { title: '第一章', url: 'c1' },
    { title: '第二章', url: 'c2' },
    { title: '第三章', url: 'c3' },
  ];
}

function makeCtl(overrides = {}) {
  const st = {
    pos: 0,
    current: null,
    pages: [],
    pageIndex: 0,
    pageCount: 4,
    perView: 1,
    paged: true,
    loading: false,
    error: '',
    panel: '',
    suppress: false,
    restored: false,
    contentCalls: [],
    ratios: [],
    applied: 0,
    toasts: [],
    chapters: makeChapters(),
    paras: [],
    posCalls: [],
  };
  const api = {
    content: async (sourceId, chapterUrl, bookUrl, title) => {
      st.contentCalls.push({ chapterUrl, bookUrl, title });
      if (overrides.content) return overrides.content(chapterUrl, st.contentCalls.length);
      return { title, url: chapterUrl, blocks: [{ type: 'paragraph', text: '正文'.repeat(20) }], content_type: 'text', images: [] };
    },
  };
  const viewport = {
    measureViewport: () => {},
    paginateNow: async () => (st.pages = [{ fragments: [{ paraIndex: 0, first: true }] }]),
    paginateData: async () => ({ pages: [{ fragments: [] }] }),
    applyPageScroll: () => (st.applied += 1),
  };
  const ctl = createChapterController({
    api,
    describeFailure: (e, what) => `${what}失败`,
    blocksPlainChars: (b) => (Array.isArray(b) ? b.length : 0),
    tick: () => Promise.resolve(),
    getBook: () => ({ bookUrl: 'bk-1', sourceId: 'src', name: '书' }),
    getInfo: () => ({ name: '书', book_url: '' }),
    getChapters: () => st.chapters,
    getZhMode: () => false,
    getLayoutSig: () => 'sig-1',
    getImgSig: () => 'img-1',
    getParas: () => st.paras,
    getScrollEl: () => ({
      scrollTop: 0,
      getBoundingClientRect: () => ({ top: 0 }),
      querySelector: () => ({ getBoundingClientRect: () => ({ top: 30 }) }),
    }),
    getCurrent: () => st.current,
    setCurrent: (v) => (st.current = v),
    getCurrentPos: () => st.pos,
    setCurrentPos: (v) => {
      st.pos = v;
      st.posCalls.push(v);
    },
    getPages: () => st.pages,
    setPages: (v) => (st.pages = v),
    getPageIndex: () => st.pageIndex,
    setPageIndex: (v) => (st.pageIndex = v),
    getPageCount: () => st.pageCount,
    getPagesPerView: () => st.perView,
    getIsPaged: () => st.paged,
    setContentLoading: (v) => (st.loading = v),
    setContentError: (v) => (st.error = v),
    setPanel: (v) => (st.panel = v),
    setSuppress: (v) => (st.suppress = v),
    setRestored: (v) => (st.restored = v),
    imageLoader: { queue: () => {} },
    parasFor: () => [],
    pageForPara: (_pages, i) => i - 1,
    isReadable,
    clamp: (v, lo, hi) => Math.min(Math.max(v, lo), hi),
    clamp01: (v) => Math.min(Math.max(Number(v) || 0, 0), 1),
    stats: { flush: () => {}, addChapter: () => {} },
    progress: {
      applyRatio: (r) => st.ratios.push(r),
      currentRatio: () => 0.2,
      saveNow: (r) => st.ratios.push(r),
    },
    showToast: (m) => st.toasts.push(m),
    cancelTurns: () => {},
    viewport,
  });
  return { st, ctl };
}

test('isMissingBookUrl 仅认 400 + missing_book_url', () => {
  const { ctl } = makeCtl();
  assert.equal(ctl.isMissingBookUrl({ status: 400, data: { error: 'missing_book_url' } }), true);
  assert.equal(ctl.isMissingBookUrl({ status: 404, data: { error: 'missing_book_url' } }), false);
  assert.equal(ctl.isMissingBookUrl({ status: 400, data: { error: 'other' } }), false);
  assert.equal(ctl.isMissingBookUrl(null), false);
});

test('fetchContent 遇到 missing_book_url 时用本地 book_id 重试一次', async () => {
  const { st, ctl } = makeCtl({
    content: (chapterUrl, n) => {
      if (n === 1) {
        const e = new Error('missing');
        e.status = 400;
        e.data = { error: 'missing_book_url' };
        throw e;
      }
      return { title: 't', url: chapterUrl, blocks: [{ type: 'paragraph', text: 'x' }], content_type: 'text', images: [] };
    },
  });
  st.chapters[1] = { title: '第一章', url: 'c1', is_volume: false };
  const data = await ctl.fetchContent('c1', '', '书');
  assert.equal(st.contentCalls.length, 2);
  assert.equal(st.contentCalls[1].bookUrl, 'bk-1');
  assert.equal(data.url, 'c1');
});

test('openChapter 点到分卷标题时向后找第一段正文', async () => {
  const { st, ctl } = makeCtl();
  await ctl.openChapter(0);
  assert.deepEqual(st.posCalls, [1]);
  assert.equal(st.contentCalls[0].chapterUrl, 'c1');
  assert.equal(st.loading, false);
  assert.equal(st.restored, true);
  assert.equal(st.applied, 1);
});

test('openChapter 分卷持续到末尾时不做任何加载', async () => {
  const { st, ctl } = makeCtl();
  st.chapters = [{ title: '卷一', url: 'v1', is_volume: true }];
  await ctl.openChapter(0);
  assert.equal(st.contentCalls.length, 0);
  assert.deepEqual(st.posCalls, []);
});

test('openChapter 旧请求晚返回时不覆盖新章节', async () => {
  let release;
  const gate = new Promise((r) => (release = r));
  const { st, ctl } = makeCtl({
    content: async (chapterUrl) => {
      if (chapterUrl === 'c1') await gate;
      return { title: chapterUrl, url: chapterUrl, blocks: [{ type: 'paragraph', text: 'x' }], content_type: 'text', images: [] };
    },
  });
  const first = ctl.openChapter(1);
  await ctl.openChapter(2);
  release();
  await first;
  assert.equal(st.current.url, 'c2');
  assert.equal(st.pos, 2);
});

test('openChapter 失败时展示错误并清空页带', async () => {
  const { st, ctl } = makeCtl({
    content: () => {
      throw new Error('boom');
    },
  });
  await ctl.openChapter(1);
  assert.equal(st.error, '加载正文失败');
  assert.deepEqual(st.pages, []);
  assert.equal(st.loading, false);
});

test('gotoSearchHit 定位到含关键词的段落', async () => {
  const { st, ctl } = makeCtl();
  st.paras = [
    { type: 'text', text: '无关' },
    { type: 'text', text: '这里有 Swift 关键字' },
  ];
  await ctl.gotoSearchHit({ chapter_index: 2, query: 'swift' });
  assert.equal(st.pos, 2);
  assert.equal(st.pageIndex, 0);
  assert.equal(st.applied, 2);
  assert.equal(st.panel, '');
});

test('gotoSearchHit 无命中关键词时只跳章不定位段落', async () => {
  const { st, ctl } = makeCtl();
  st.paras = [{ type: 'text', text: '无关' }];
  await ctl.gotoSearchHit({ chapter_index: 3, query: 'rust' });
  assert.equal(st.pos, 3);
  assert.equal(st.applied, 1);
});

test('loadChapterPages 缓存最多 3 章并复用同签名结果', async () => {
  const { st, ctl } = makeCtl();
  for (const pos of [1, 2, 3, 1, 2]) {
    const out = await ctl.loadChapterPages(pos);
    assert.equal(out.data.url, st.chapters[pos].url);
  }
  const before = st.contentCalls.length;
  await ctl.loadChapterPages(2);
  assert.equal(st.contentCalls.length, before);
});

test('chooseChapter 同章时只关面板，不重新请求', async () => {
  const { st, ctl } = makeCtl();
  st.pos = 2;
  st.panel = 'toc';
  ctl.chooseChapter(2);
  assert.equal(st.panel, '');
  assert.equal(st.contentCalls.length, 0);
});
