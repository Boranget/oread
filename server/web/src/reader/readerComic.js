// 漫画阅读的编排层：目录加载、章节切换、图片加载与预取、进度上报、请求代次守卫。
//
// 与 readerChapters.js 同一形态：阅读状态（chapters/images/imgIndex/loading 等）全在
// ComicReader.svelte 里，本模块只通过 getter/setter 读写，也不直接 import api，
// 因此可以在 node --test 下用普通对象 fake 验证，不需要 DOM。
import { sibling } from './readerMath.js';
import { resolveStartChapter } from './readerSession.js';

const CODE_MSG = {
  upstream_not_found: '源站 404：这张图不存在或已失效',
  not_an_image: '源站返回了网页/非图片内容，已拦截（避免把 HTML 错误页当图片）',
  image_too_large: '图片超过单图大小上限，已拒绝',
  upstream_forbidden: '源站拒绝访问（防盗链/需要 Referer 或登录）',
  unsupported_image_format: '源站返回 WebP，墨水屏无法显示',
  upstream_timeout: '图片回源超时，请重试这张图',
  private_address: '图片地址指向内网，已拦截',
  invalid_url: '图片地址无效',
};

// 把接口错误转成阅读页能直接展示的一句话。
export function imageErrorText(e) {
  if (e && e.code && CODE_MSG[e.code]) return CODE_MSG[e.code];
  return (e && e.message) || '图片加载失败';
}

const revokeObjectUrl = (url) => {
  try {
    URL.revokeObjectURL(url);
  } catch {
    /* ignore */
  }
};

export function createComicController({
  api,
  describeFailure,
  book,
  seed,
  tick,
  clamp,
  imageCache,
  toast,
  progressSaver,
  getViewMode,
  getChapterLoading,
  getChapters,
  setChapters,
  getCurrentPos,
  setCurrentPos,
  getImages,
  setImages,
  getImgIndex,
  setImgIndex,
  setTocLoading,
  setTocError,
  setChapterLoading,
  setChapterError,
  setImageLoading,
  setImageError,
  setCurrentImg,
  setShowToc,
  setZoom,
  setFreeZoom,
  setFreeZoomUserSet,
  setLoadedNaturalW,
  clearPageState,
  // 视图协作：DOM 侧的事全交给组件，本模块不碰 document/window
  onImageShown = () => {},
  onImageFailed = () => {},
  resetStageScroll = () => {},
  scrollToPage = () => {},
  ensureWindow = () => {},
  scrollPageBy = () => {},
  onClose = () => {},
  revoke = revokeObjectUrl,
}) {
  // 章节/图片加载的请求代次：旧代次回来的响应用 revoke + 丢弃，不污染当前页。
  let reqId = 0;

  function currentChapter() {
    const pos = getCurrentPos();
    return pos >= 0 ? getChapters()[pos] || null : null;
  }

  // 跳过卷标题，找上一/下一可读章节。
  function nextReadable(from, dir) {
    return sibling(from, dir, getChapters());
  }

  function imageRatio() {
    const list = getImages();
    if (list.length <= 1) return 0;
    return getImgIndex() / (list.length - 1);
  }

  function saveProgress(force = false, keepalive = false) {
    if (!book.bookUrl || getCurrentPos() < 0) return;
    progressSaver.save(
      {
        book_id: book.bookUrl,
        chapter_index: getCurrentPos(),
        position: imageRatio(),
        total_chapters: getChapters().length,
      },
      { force, keepalive }
    );
  }

  async function loadToc() {
    setTocLoading(true);
    setTocError('');
    try {
      const list = await api.toc(book.sourceId || '', book.bookUrl, seed);
      let prog = null;
      try {
        prog = await api.progress(book.bookUrl);
      } catch {
        /* 进度读取失败不影响阅读 */
      }
      const resolved = resolveStartChapter(list, prog, { skipVolume: true });
      setChapters(resolved.chapters);
      if (!resolved.chapters.length) {
        setTocError('目录为空：这本书可能没有可读章节，请联系管理员重新导入或稍后重试。');
        return;
      }
      // 先退出“加载目录”分支，章节页才能渲染并定位到进度页。
      setTocLoading(false);
      await loadChapter(resolved.start, resolved.ratio > 0 ? { ratio: resolved.ratio } : 'first');
    } catch (e) {
      setTocError(describeFailure(e, '读取目录'));
    } finally {
      setTocLoading(false);
    }
  }

  async function loadChapter(pos, mode) {
    const chapters = getChapters();
    if (pos < 0 || pos >= chapters.length) return;
    if (chapters[pos].is_volume) {
      pos = nextReadable(pos, 1);
      if (pos < 0) return;
    }
    const my = ++reqId;
    setCurrentPos(pos);
    setChapterLoading(true);
    setChapterError('');
    setImageError('');
    setImageLoading(false);
    setCurrentImg(null);
    clearPageState();
    setZoom(1);
    setFreeZoom(1);
    setFreeZoomUserSet(false);
    setLoadedNaturalW(0);
    setImages([]);
    setImgIndex(0);
    setShowToc(false);
    try {
      const res = await api.comicChapter(
        book.sourceId || '',
        book.bookUrl,
        chapters[pos].url,
        pos + 1
      );
      if (my !== reqId) return;
      const list = (res && res.images) || [];
      if (!list.length) {
        setChapterError(
          res && res.placeholder_suspected
            ? '本章疑似付费/会员占位图，未解析到可用图片。'
            : '本章没有解析到图片（目录规则或正文规则可能失效）。'
        );
        return;
      }
      setImages(list);
      let target = 0;
      if (mode === 'last') target = list.length - 1;
      else if (mode && typeof mode.ratio === 'number') {
        target = Math.round(clamp(mode.ratio, 0, 1) * (list.length - 1));
      }
      if (res && res.truncated) toast(`本章图片超过上限，仅显示前 ${list.length} 张`);
      if (getViewMode() === 'scroll') {
        setImgIndex(target);
        // 先结束 loading 分支，页表才会渲染出来，tick 后才能定位。
        setChapterLoading(false);
        await tick();
        scrollToPage(target);
        ensureWindow(target);
      } else {
        await showImage(target);
      }
      saveProgress(true);
    } catch (e) {
      if (my !== reqId) return;
      setChapterError(describeFailure(e, '加载漫画章节'));
    } finally {
      if (my === reqId) setChapterLoading(false);
    }
  }

  async function showImage(i) {
    const list = getImages();
    if (i < 0 || i >= list.length) return;
    setImgIndex(i);
    setImageError('');
    setLoadedNaturalW(0);
    if (getViewMode() === 'page') resetStageScroll();
    const src = list[i].url;
    const cached = imageCache.get(src);
    if (cached) {
      setCurrentImg({ ...cached, sourceUrl: src });
      setImageLoading(false);
      onImageShown({ rec: cached, src });
      saveProgress();
      prefetchNext();
      return;
    }
    const my = reqId;
    setImageLoading(true);
    setCurrentImg(null);
    try {
      const chapter = currentChapter();
      const rec = await api.comicImage(
        book.sourceId || '',
        src,
        chapter ? chapter.url : '',
        book.bookUrl
      );
      if (my !== reqId) {
        revoke(rec && rec.objectUrl);
        return;
      }
      imageCache.put(src, rec);
      setCurrentImg({ ...rec, sourceUrl: src });
      onImageShown({ rec, src });
    } catch (e) {
      if (my !== reqId) return;
      const msg = imageErrorText(e);
      setImageError(msg);
      onImageFailed(msg);
    } finally {
      if (my === reqId) setImageLoading(false);
    }
    saveProgress();
    prefetchNext();
  }

  // 预取后面两张：单页模式翻页更顺，内存仍只保留少量 objectURL
  function prefetchNext() {
    if (getViewMode() !== 'page') return;
    const list = getImages();
    const chapter = currentChapter();
    const chapterUrl = chapter ? chapter.url : '';
    for (let n = getImgIndex() + 1; n <= Math.min(list.length - 1, getImgIndex() + 2); n++) {
      const src = list[n].url;
      if (imageCache.has(src)) continue;
      api
        .comicImage(book.sourceId || '', src, chapterUrl, book.bookUrl)
        .then((rec) => {
          if (imageCache.has(src) || !getImages().some((im) => im.url === src)) {
            revoke(rec && rec.objectUrl);
            return;
          }
          imageCache.put(src, rec);
        })
        .catch(() => {});
    }
  }

  function retryImage() {
    const list = getImages();
    const src = list[getImgIndex()] && list[getImgIndex()].url;
    if (src) imageCache.delete(src);
    return showImage(getImgIndex());
  }

  function nextPage() {
    if (getChapterLoading()) return;
    if (getViewMode() === 'scroll') {
      scrollPageBy(1);
      return;
    }
    const list = getImages();
    if (getImgIndex() + 1 < list.length) showImage(getImgIndex() + 1);
    else goChapter(1, 'first');
  }

  function prevPage() {
    if (getChapterLoading()) return;
    if (getViewMode() === 'scroll') {
      scrollPageBy(-1);
      return;
    }
    if (getImgIndex() > 0) showImage(getImgIndex() - 1);
    else goChapter(-1, 'last');
  }

  function goChapter(dir, mode) {
    const p = nextReadable(getCurrentPos(), dir);
    if (p < 0) {
      toast(dir > 0 ? '已经是最后一章' : '已经是第一章');
      return;
    }
    return loadChapter(p, mode);
  }

  function jumpChapter(pos) {
    if (pos !== getCurrentPos()) return loadChapter(pos, 'first');
    setShowToc(false);
    return undefined;
  }

  function onPageHide() {
    saveProgress(true, true);
  }

  function close() {
    saveProgress(true, true);
    onClose();
  }

  return {
    loadToc,
    loadChapter,
    showImage,
    prefetchNext,
    retryImage,
    nextPage,
    prevPage,
    goChapter,
    jumpChapter,
    saveProgress,
    onPageHide,
    close,
    imageRatio,
    nextReadable,
    currentChapter,
  };
}
