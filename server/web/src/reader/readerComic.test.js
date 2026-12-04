import test from 'node:test';
import assert from 'node:assert/strict';
import { createComicController, imageErrorText } from './readerComic.js';
import { createComicImageCache } from './readerComicImages.js';

function chs(n) {
  return Array.from({ length: n }, (_, i) => ({
    index: i,
    title: `第${i + 1}话`,
    url: `/c${i + 1}`,
  }));
}

function imgs(n) {
  return Array.from({ length: n }, (_, i) => ({ url: `u${i + 1}` }));
}

function deferred() {
  let resolve;
  let reject;
  const p = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { p, resolve, reject };
}

function makeCtl(overrides = {}) {
  const calls = {
    toc: [],
    progress: [],
    chapter: [],
    image: [],
    saved: [],
    toasts: [],
    scrollToPage: [],
    ensureWindow: [],
    scrollPageBy: [],
    revoked: [],
    cleared: 0,
    closed: 0,
    resetScroll: 0,
  };
  const st = {
    chapters: overrides.chapters || [],
    currentPos: -1,
    images: [],
    imgIndex: 0,
    tocLoading: false,
    tocError: '',
    chapterLoading: false,
    chapterError: '',
    imageLoading: false,
    imageError: '',
    currentImg: null,
    showToc: false,
    zoom: 1,
    freeZoom: 1,
    freeZoomUserSet: false,
    loadedNaturalW: 0,
    viewMode: 'page',
  };
  const cache = createComicImageCache({ revoke: (url) => calls.revoked.push(url) });
  const api = {
    toc: async (...args) => {
      calls.toc.push(args);
      if (overrides.tocError) throw overrides.tocError;
      return overrides.toc !== undefined ? overrides.toc : chs(2);
    },
    progress: async (...args) => {
      calls.progress.push(args);
      if (overrides.progressError) throw overrides.progressError;
      return overrides.progress !== undefined ? overrides.progress : null;
    },
    comicChapter: async (...args) => {
      calls.chapter.push(args);
      if (overrides.chapterError) throw overrides.chapterError;
      return overrides.chapter !== undefined ? overrides.chapter : { images: imgs(1) };
    },
    comicImage: async (...args) => {
      calls.image.push(args);
      if (overrides.imageError) throw overrides.imageError;
      if (overrides.image) return overrides.image(...args);
      return { objectUrl: `blob:${args[1]}` };
    },
  };
  const ctl = createComicController({
    api,
    describeFailure: (e, what) => `${what}失败：${(e && e.message) || e}`,
    book: { bookUrl: overrides.bookUrl === undefined ? 'bk1' : overrides.bookUrl, sourceId: 'src1' },
    seed: { name: 'n' },
    tick: async () => {},
    clamp: (v, lo, hi) => Math.min(hi, Math.max(lo, v)),
    imageCache: cache,
    toast: (m) => calls.toasts.push(m),
    progressSaver: { save: (payload, opts) => calls.saved.push({ payload, opts }) },
    getViewMode: () => st.viewMode,
    getChapterLoading: () => st.chapterLoading,
    getChapters: () => st.chapters,
    setChapters: (v) => {
      st.chapters = v;
    },
    getCurrentPos: () => st.currentPos,
    setCurrentPos: (v) => {
      st.currentPos = v;
    },
    getImages: () => st.images,
    setImages: (v) => {
      st.images = v;
    },
    getImgIndex: () => st.imgIndex,
    setImgIndex: (v) => {
      st.imgIndex = v;
    },
    setTocLoading: (v) => {
      st.tocLoading = v;
    },
    setTocError: (v) => {
      st.tocError = v;
    },
    setChapterLoading: (v) => {
      st.chapterLoading = v;
    },
    setChapterError: (v) => {
      st.chapterError = v;
    },
    setImageLoading: (v) => {
      st.imageLoading = v;
    },
    setImageError: (v) => {
      st.imageError = v;
    },
    setCurrentImg: (v) => {
      st.currentImg = v;
    },
    setShowToc: (v) => {
      st.showToc = v;
    },
    setZoom: (v) => {
      st.zoom = v;
    },
    setFreeZoom: (v) => {
      st.freeZoom = v;
    },
    setFreeZoomUserSet: (v) => {
      st.freeZoomUserSet = v;
    },
    setLoadedNaturalW: (v) => {
      st.loadedNaturalW = v;
    },
    clearPageState: () => {
      calls.cleared += 1;
    },
    resetStageScroll: () => {
      calls.resetScroll += 1;
    },
    scrollToPage: (i) => calls.scrollToPage.push(i),
    ensureWindow: (i) => calls.ensureWindow.push(i),
    scrollPageBy: (d) => calls.scrollPageBy.push(d),
    revoke: (url) => calls.revoked.push(url),
    onClose: () => {
      calls.closed += 1;
    },
  });
  return { ctl, calls, st, cache };
}

test('loadToc 按进度 ratio 定位章节并进入该页', async () => {
  const { ctl, calls, st } = makeCtl({
    toc: chs(4),
    progress: { chapter_index: 2, position: 0.5 },
    chapter: { images: imgs(3) },
  });
  await ctl.loadToc();
  assert.equal(calls.chapter.length, 1);
  assert.deepEqual(calls.chapter[0], ['src1', 'bk1', '/c3', 3]);
  assert.equal(st.currentPos, 2);
  assert.equal(st.imgIndex, 1);
  assert.equal(st.tocError, '');
  assert.equal(st.tocLoading, false);
});

test('loadToc 空目录给出空目录文案且不请求章节', async () => {
  const { ctl, calls, st } = makeCtl({ toc: [] });
  await ctl.loadToc();
  assert.equal(st.chapters.length, 0);
  assert.equal(
    st.tocError,
    '目录为空：这本书可能没有可读章节，请联系管理员重新导入或稍后重试。'
  );
  assert.equal(calls.chapter.length, 0);
});

test('loadToc 进度读取失败仍从第一章开始', async () => {
  const { ctl, calls, st } = makeCtl({
    toc: chs(3),
    progressError: new Error('boom'),
    chapter: { images: imgs(2) },
  });
  await ctl.loadToc();
  assert.equal(calls.progress.length, 1);
  assert.equal(st.currentPos, 0);
  assert.deepEqual(calls.chapter[0], ['src1', 'bk1', '/c1', 1]);
});

test('loadChapter 遇到分卷行跳到下一个可读章', async () => {
  const { ctl, calls, st } = makeCtl({
    chapters: [
      { index: 0, url: '/v1', is_volume: true },
      { index: 1, url: '/c1' },
      { index: 2, url: '/c2' },
    ],
    chapter: { images: imgs(2) },
  });
  await ctl.loadChapter(0, 'first');
  assert.equal(st.chapters[0].is_volume, true);
  assert.deepEqual(calls.chapter[0], ['src1', 'bk1', '/c1', 2]);
  assert.equal(st.currentPos, 1);
});

test('loadChapter mode=last 定位到最后一张', async () => {
  const { ctl, st } = makeCtl({ chapters: chs(2), chapter: { images: imgs(5) } });
  await ctl.loadChapter(0, 'last');
  assert.equal(st.imgIndex, 4);
});

test('loadChapter mode=ratio 四舍五入到中间页', async () => {
  const { ctl, st } = makeCtl({ chapters: chs(2), chapter: { images: imgs(3) } });
  await ctl.loadChapter(1, { ratio: 0.5 });
  assert.equal(st.currentPos, 1);
  assert.equal(st.imgIndex, 1);
});

test('loadChapter 空图片两种文案分别命中', async () => {
  const paid = makeCtl({ chapters: chs(1), chapter: { images: [], placeholder_suspected: true } });
  await paid.ctl.loadChapter(0, 'first');
  assert.equal(paid.st.chapterError, '本章疑似付费/会员占位图，未解析到可用图片。');

  const empty = makeCtl({ chapters: chs(1), chapter: { images: [] } });
  await empty.ctl.loadChapter(0, 'first');
  assert.equal(
    empty.st.chapterError,
    '本章没有解析到图片（目录规则或正文规则可能失效）。'
  );
});

test('loadChapter truncated 时提示只显示前 N 张', async () => {
  const { ctl, calls } = makeCtl({
    chapters: chs(1),
    chapter: { images: imgs(2), truncated: true },
  });
  await ctl.loadChapter(0, 'first');
  assert.deepEqual(calls.toasts, ['本章图片超过上限，仅显示前 2 张']);
});

test('showImage 命中缓存不再发请求', async () => {
  const { ctl, calls, st, cache } = makeCtl({ chapters: chs(1) });
  st.chapters = chs(1);
  st.currentPos = 0;
  st.images = imgs(2);
  cache.put('u1', { objectUrl: 'blob:cached', naturalW: 640 });
  await ctl.showImage(0);
  assert.equal(st.currentImg.objectUrl, 'blob:cached');
  assert.equal(st.currentImg.sourceUrl, 'u1');
  assert.equal(
    calls.image.some((a) => a[1] === 'u1'),
    false
  );
});

test('showImage 旧代次返回时 revoke 并丢弃', async () => {
  const d = deferred();
  const overrides = { chapters: chs(1), chapter: { images: [] } };
  overrides.image = () => d.p;
  const { ctl, calls, st } = makeCtl(overrides);
  st.chapters = chs(1);
  st.currentPos = 0;
  st.images = imgs(2);
  const pending = ctl.showImage(0);
  // 让 loadChapter 抢到新的请求代次（空图片直接返回，不会自己发图片请求）
  await ctl.loadChapter(0, 'first');
  d.resolve({ objectUrl: 'blob:old', naturalW: 10 });
  await pending;
  assert.deepEqual(calls.revoked, ['blob:old']);
  assert.equal(st.currentImg, null);
});

test('showImage 失败时使用映射文案', async () => {
  const { ctl, st } = makeCtl({
    chapters: chs(1),
    imageError: { code: 'upstream_not_found' },
  });
  st.chapters = chs(1);
  st.currentPos = 0;
  st.images = imgs(2);
  await ctl.showImage(0);
  assert.equal(st.imageError, '源站 404：这张图不存在或已失效');
  assert.equal(imageErrorText(null), '图片加载失败');
});

test('prefetchNext 只预取后两张且跳过已缓存', async () => {
  const { ctl, calls, st, cache } = makeCtl({ chapters: chs(1) });
  st.chapters = chs(1);
  st.currentPos = 0;
  st.images = imgs(5);
  await ctl.showImage(0);
  assert.deepEqual(
    calls.image.map((a) => a[1]),
    ['u1', 'u2', 'u3']
  );

    calls.image.length = 0;
  cache.put('u2', { objectUrl: 'blob:u2' });
  await ctl.showImage(1);
  assert.deepEqual(
    calls.image.map((a) => a[1]),
    ['u4']
  );

  calls.image.length = 0;
  st.viewMode = 'scroll';
  st.imgIndex = 0;
  await ctl.showImage(1);
  assert.deepEqual(
    calls.image.map((a) => a[1]),
    []
  );
});

test('saveProgress payload 与 imageRatio 正确', () => {
  const { ctl, calls, st } = makeCtl({ chapters: chs(4) });
  st.chapters = chs(4);
  st.currentPos = 2;
  st.images = imgs(3);
  st.imgIndex = 1;
  ctl.saveProgress();
  assert.deepEqual(calls.saved[0].payload, {
    book_id: 'bk1',
    chapter_index: 2,
    position: 0.5,
    total_chapters: 4,
  });
  assert.deepEqual(calls.saved[0].opts, { force: false, keepalive: false });

  ctl.onPageHide();
  assert.deepEqual(calls.saved[1].opts, { force: true, keepalive: true });
});

test('nextPage/prevPage 边界与滚动模式分支', async () => {
  const { ctl, calls, st } = makeCtl({ chapters: chs(1) });
  st.chapters = chs(1);
  st.currentPos = 0;
  st.images = imgs(1);
  st.imgIndex = 0;

  ctl.nextPage();
  ctl.prevPage();
  assert.deepEqual(calls.toasts, ['已经是最后一章', '已经是第一章']);

  st.viewMode = 'scroll';
  ctl.nextPage();
  ctl.prevPage();
  assert.deepEqual(calls.scrollPageBy, [1, -1]);

  st.viewMode = 'page';
  st.chapterLoading = true;
  calls.toasts.length = 0;
  ctl.nextPage();
  ctl.prevPage();
  assert.deepEqual(calls.toasts, []);
});

test('goChapter 无下一章给出 Toast 文案', () => {
  const { ctl, calls, st } = makeCtl({ chapters: chs(2) });
  st.chapters = chs(2);
  st.currentPos = 1;
  ctl.goChapter(1, 'first');
  assert.deepEqual(calls.toasts, ['已经是最后一章']);
  assert.equal(calls.chapter.length, 0);
});

test('jumpChapter 同章只关目录，close 先存进度再关', () => {
  const { ctl, calls, st } = makeCtl({ chapters: chs(2) });
  st.chapters = chs(2);
  st.currentPos = 1;
  st.showToc = true;
  ctl.jumpChapter(1);
  assert.equal(st.showToc, false);
  assert.equal(calls.chapter.length, 0);

  st.images = imgs(2);
  st.imgIndex = 0;
  ctl.close();
  assert.equal(calls.closed, 1);
  assert.deepEqual(calls.saved[0].opts, { force: true, keepalive: true });
});
