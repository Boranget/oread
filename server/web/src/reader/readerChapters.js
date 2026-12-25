// 章节加载与跳转：openChapter / fetchContent / 跨章预排版缓存 / 书签与搜索命中定位。
// 页面状态（current / pages / panel / 进度）全在 Reader.svelte，本模块只通过
// getter/setter 读写，保证 node --test 下可脱离 DOM 验证。

import { pageIndexForAnchor, sanitizeAnchor } from './readerAnchor.js';

export function createChapterController({
  api,
  describeFailure,
  blocksPlainChars,
  tick,
  getBook,
  getInfo,
  getChapters,
  getZhMode,
  getLayoutSig,
  getImgSig,
  getParas,
  getScrollEl,
  getCurrent,
  setCurrent,
  getCurrentPos,
  setCurrentPos,
  getPages,
  setPages,
  getPageIndex,
  setPageIndex,
  getPageCount,
  getPagesPerView,
  getIsPaged,
  setContentLoading,
  setContentError,
  setPanel,
  setSuppress,
  setRestored,
  imageLoader,
  parasFor,
  pageForPara,
  isReadable,
  clamp,
  clamp01,
  stats,
  progress,
  showToast,
  cancelTurns,
  viewport,
}) {
  // 跨章预排版缓存：key = `${pos}|${layoutSig}`，最多 3 章。
  const chapterCache = new Map();
  let reqId = 0;

  // 后端 /api/book/content 会三级回填 book_url；但若仍返回 400 missing_book_url，
  // 用本地 book_id（书架 book_id / info.book_url）重试一次，重试也失败才提示。
  function isMissingBookUrl(e) {
    return !!(e && e.status === 400 && e.data && e.data.error === 'missing_book_url');
  }

  function localBookId() {
    const info = getInfo();
    const book = getBook();
    return book.bookUrl || (info && info.book_url) || '';
  }

  function contentBookUrl() {
    return localBookId();
  }

  function contentTitle(fallback) {
    const info = getInfo();
    const book = getBook();
    return (info && info.name) || book.name || fallback || '';
  }

  async function fetchContent(chapterUrl, bookUrl, title) {
    const book = getBook();
    try {
      return await api.content(book.sourceId, chapterUrl, bookUrl, title, false);
    } catch (e) {
      if (!isMissingBookUrl(e)) throw e;
      const localId = localBookId();
      if (!localId || localId === bookUrl) throw e;
      return api.content(book.sourceId, chapterUrl, localId, title, false);
    }
  }

  async function openChapter(pos, opts = {}) {
    const chapters = getChapters();
    if (!isReadable(pos, chapters)) {
      if (pos < 0) return;
      // 点到分卷标题：自动进入它后面的第一段正文
      let i = pos;
      while (i < chapters.length && chapters[i].is_volume) i += 1;
      if (i >= chapters.length) return;
      pos = i;
    }
    if (!opts.initial) stats.flush();
    cancelTurns();
    // 手动跳章/重试可能对应正文已被编辑：清掉跨章预排版缓存，避免回翻时
    // 继续用旧正文/旧分页。
    chapterCache.clear();
    const myReq = ++reqId;
    setCurrentPos(pos);
    setPages([]);
    setPageIndex(0);
    // 先渲染标题与加载态，正文接口返回后再填充：慢源（1–5s）下不再是整页空白。
    setCurrent({
      title: chapters[pos].title,
      url: chapters[pos].url,
      content: '',
      content_type: 'text',
      images: [],
    });
    setContentLoading(true);
    setContentError('');
    setPanel('');
    setSuppress(true);
    setRestored(false);
    try {
      const data = await fetchContent(
        chapters[pos].url,
        contentBookUrl(),
        contentTitle(chapters[pos].title)
      );
      if (myReq !== reqId) return;
      setCurrent(data);
      stats.addChapter(pos, blocksPlainChars(data && data.blocks));
      await tick();
      viewport.measureViewport();
      await viewport.paginateNow();
      if (myReq !== reqId) return;
      const ratio = clamp01(opts.ratio || 0);
      const anchor = sanitizeAnchor(opts.anchor);
      const hasPara = opts.para != null && opts.para >= 0;
      if (getIsPaged()) {
        // 分页模式先在数据层定好页码，等页带挂载后再同步 scrollLeft，
        // 否则加载态下没有页带，scrollLeft 会被忽略，首帧会停在第一页。
        const page = anchor ? pageIndexForAnchor(getPages(), anchor) : -1;
        if (page >= 0) {
          setPageIndex(clamp(Math.floor(page / getPagesPerView()), 0, getPageCount() - 1));
        } else if (hasPara) {
          const p = pageForPara(getPages(), opts.para);
          if (p >= 0) {
            setPageIndex(clamp(Math.floor(p / getPagesPerView()), 0, getPageCount() - 1));
          } else {
            progress.applyRatio(ratio);
          }
        } else {
          progress.applyRatio(ratio);
        }
        setContentLoading(false);
        setRestored(true);
        await tick();
        viewport.applyPageScroll();
      } else {
        // 滚动模式必须等正文 DOM 挂载后才能按 scrollTop 定位。
        setContentLoading(false);
        setRestored(true);
        await tick();
        if (anchor) await viewport.restoreReadingAnchor(anchor, ratio);
        else if (hasPara) await jumpToParagraph(opts.para);
        else progress.applyRatio(ratio);
      }
      if (!opts.initial) progress.saveNow(progress.currentRatio());
      setSuppress(false);
    } catch (e) {
      if (myReq !== reqId) return;
      setPages([]);
      setContentError(describeFailure(e, '加载正文'));
      setContentLoading(false);
      setSuppress(false);
    }
  }

  function retryChapter() {
    if (getCurrentPos() >= 0) openChapter(getCurrentPos(), { ratio: progress.currentRatio() });
  }

  function chooseChapter(pos) {
    if (pos === getCurrentPos()) {
      setPanel('');
      return;
    }
    openChapter(pos, { ratio: 0 });
  }

  async function gotoJump({ idx, ratio, para }) {
    if (idx !== getCurrentPos()) {
      await openChapter(idx, { ratio, para: para > 0 ? para - 1 : undefined });
      return;
    }
    if (para > 0) {
      await jumpToParagraph(para - 1);
      return;
    }
    cancelTurns();
    progress.applyRatio(ratio);
    progress.saveNow(ratio);
  }

  async function jumpToParagraph(i) {
    await tick();
    const paras = getParas();
    if (!getCurrent() || i >= paras.length) {
      showToast(`本章只有 ${paras.length} 段`);
      return;
    }
    if (getIsPaged()) {
      cancelTurns();
      const p = pageForPara(getPages(), i);
      if (p < 0) return;
      setPageIndex(clamp(Math.floor(p / getPagesPerView()), 0, getPageCount() - 1));
      viewport.applyPageScroll();
      progress.saveNow(progress.currentRatio());
      return;
    }
    const scrollEl = getScrollEl();
    if (!scrollEl) return;
    const el = scrollEl.querySelector(`[data-para="${i}"]`);
    if (!el) return;
    setSuppress(true);
    const host = scrollEl.getBoundingClientRect();
    const top = el.getBoundingClientRect().top - host.top + scrollEl.scrollTop;
    scrollEl.scrollTop = Math.max(0, top - 6);
    setTimeout(() => {
      setSuppress(false);
      progress.saveNow(progress.currentRatio());
    }, 60);
  }

  async function gotoBookmark(bm) {
    const chapters = getChapters();
    const idx = clamp(Number(bm.chapter_index) || 0, 0, Math.max(0, chapters.length - 1));
    const ratio = clamp01(bm.position);
    setPanel('');
    if (idx === getCurrentPos() && getCurrent()) {
      // 同章直接复用已有锚点/比例定位，不重新请求正文
      cancelTurns();
      const anchor = sanitizeAnchor(bm.anchor);
      if (anchor) await viewport.restoreReadingAnchor(anchor, ratio);
      else progress.applyRatio(ratio);
      progress.saveNow(progress.currentRatio());
      showToast('已跳到书签位置');
      return;
    }
    await openChapter(idx, { ratio, anchor: bm.anchor });
  }

  async function gotoSearchHit(hit) {
    const chapters = getChapters();
    const idx = clamp(Number(hit.chapter_index) || 0, 0, Math.max(0, chapters.length - 1));
    const q = String(hit.query || '').trim().toLowerCase();
    setPanel('');
    await openChapter(idx, { ratio: 0 });
    // 复用段落定位：找到第一个含关键词的段落再滚过去
    if (!q) return;
    const p = getParas().findIndex(
      (x) =>
        (x.type === 'text' ||
          x.type === 'li' ||
          x.type === 'code' ||
          x.type === 'table' ||
          x.type === 'math') &&
        String(x.text || '').toLowerCase().includes(q)
    );
    if (p < 0) return;
    await jumpToParagraph(p);
  }

  // 跨章预排版：优先用缓存；缓存键带上排版签名，字号/页宽变化后自动失效。
  // 图片尺寸会影响页高，缓存里记下当时的 imgSig；图片加载完成后再用缓存的
  // 正文重新排版，避免把「占位图高度」算出来的旧分页直接拿去翻页。
  async function loadChapterPages(pos) {
    const chapters = getChapters();
    const imgSig = getImgSig();
    const key = `${pos}|${getLayoutSig()}`;
    const cached = chapterCache.get(key);
    if (cached) {
      if (cached.imgSig === imgSig) return cached;
      // 尺寸变了：先把缓存章节的图片重新排上队，再用真实尺寸重排。
      imageLoader.queue(
        parasFor(cached.data, pos, getZhMode(), chapters).filter((p) => p.type === 'image'),
        chapters[pos].url
      );
      const reloaded = await viewport.paginateData(cached.data, pos);
      if (!reloaded) return null;
      const result = {
        data: cached.data,
        pages: reloaded.pages,
        imgSig,
      };
      chapterCache.set(key, result);
      return result;
    }
    stats.flush();
    try {
      const data = await fetchContent(
        chapters[pos].url,
        contentBookUrl(),
        contentTitle(chapters[pos].title)
      );
      // 翻页动画会用到目标章：先触发图片加载，避免整页停在占位图。
      imageLoader.queue(
        parasFor(data, pos, getZhMode(), chapters).filter((p) => p.type === 'image'),
        chapters[pos].url
      );
      const loaded = await viewport.paginateData(data, pos);
      if (!loaded) return null;
      const result = { data, pages: loaded.pages, imgSig };
      chapterCache.set(key, result);
      while (chapterCache.size > 3) {
        chapterCache.delete(chapterCache.keys().next().value);
      }
      return result;
    } catch (e) {
      showToast(describeFailure(e, '加载下一章'));
      return null;
    }
  }

  function clearCache() {
    chapterCache.clear();
  }

  return {
    isMissingBookUrl,
    fetchContent,
    openChapter,
    retryChapter,
    chooseChapter,
    gotoJump,
    jumpToParagraph,
    gotoBookmark,
    gotoSearchHit,
    loadChapterPages,
    clearCache,
  };
}
