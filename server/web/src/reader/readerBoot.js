// 阅读器启动与装载：目录/正文/偏好的首次拉取、页面可见性与卸载时的保存。
// 纯编排逻辑，所有组件状态通过 getter/setter 注入，不直接依赖组件实例。
// 重点保留：
// - 详情请求与目录/进度并行，详情失败不阻塞目录与正文；
// - 先渲染容器再加载正文（分页需要容器宽高才能测量列数）；
// - 页宽/字体族服务端优先，重排时保持阅读位置。
export function createBootController({
  api,
  describeFailure,
  resolveStartChapter,
  tick,
  syncLayoutSettings,
  themes = [],
  modes = [],
  getBook,
  getSeed,
  setInfo,
  setChapters,
  setTocLoading,
  setTocError,
  setContentError,
  getFont,
  setFont,
  getLineHeight,
  setLineHeight,
  getTheme,
  setTheme,
  getReadMode,
  getWidth,
  setWidth,
  getFontFamily,
  setFontFamily,
  getRestored,
  reflowKeepingPlace,
  changeMode,
  progress,
  stats,
  gestures,
  openChapter,
  getWinW,
  setWinW,
  chromeAuto,
  noteChromeActivity,
  onResize,
}) {
  let statsTimer = null;

  async function loadPrefs() {
    try {
      const s = await api.settings();
      if (!s) return;
      if (s.font_size) setFont(s.font_size);
      if (s.line_height) setLineHeight(s.line_height);
      if (themes.includes(s.theme)) setTheme(s.theme);
      if (modes.includes(s.read_mode) && s.read_mode !== getReadMode()) {
        changeMode(s.read_mode, false);
      }
      // 页宽/字体族：服务端优先；首次读取时把旧本机值迁移到账号（服务端仍为默认值才写）
      const layout = await syncLayoutSettings(s);
      if (layout.width !== getWidth() || layout.fontFamily !== getFontFamily()) {
        if (getRestored()) {
          await reflowKeepingPlace(() => {
            setWidth(layout.width);
            setFontFamily(layout.fontFamily);
          });
        } else {
          setWidth(layout.width);
          setFontFamily(layout.fontFamily);
        }
      }
    } catch {
      /* 离线：继续用本机缓存值 */
    }
  }

  // 替换规则只在「入馆 → 内容净化」里对落库文件执行，阅读时不再自动套用。
  async function loadAll() {
    const book = getBook();
    const seed = getSeed();
    setTocLoading(true);
    setTocError('');
    setContentError('');
    loadPrefs();
    if (!book.bookUrl) {
      setTocError('缺少书籍地址，无法加载目录。请从书架或搜索结果重新打开这本书。');
      setTocLoading(false);
      return;
    }
    // 详情是可选装饰：单独发起，失败/变慢都不阻塞目录与正文。
    // 之前把它和目录放在同一个 Promise.all 里，域名链路抖动时一个 45s 超时
    // 会让整页一直停在“正在打开书籍”，正文迟迟不出现。
    api
      .bookInfo(book.sourceId, book.bookUrl, seed)
      .then((b) => setInfo(b))
      .catch(() => {});
    // 进度与目录互不依赖，同时发起；目录返回后通常进度也已就绪。
    const progP = api.progress(book.bookUrl).catch(() => progress.readLocal());
    try {
      api
        .addToShelf({
          book_id: book.bookUrl,
          source_id: book.sourceId,
          name: seed.name,
          author: seed.author,
          cover: seed.coverUrl,
        })
        .catch(() => {});
      const toc = await api.toc(book.sourceId, book.bookUrl, seed);
      let prog = await progP;
      if (!prog || (prog.chapter_index === 0 && prog.position === 0)) {
        prog = progress.readLocal() || prog || { chapter_index: 0, position: 0 };
      }
      const resolved = resolveStartChapter(toc, prog);
      setChapters(resolved.chapters);
      if (!resolved.chapters.length) {
        setTocError('目录为空：书源可能未返回章节，或目录规则失效。');
        return;
      }
      // 先渲染阅读容器，再加载正文：分页模式必须先有容器宽度/高度才能测量列数
      setTocLoading(false);
      await tick();
      await openChapter(resolved.start, { ratio: resolved.ratio, initial: true });
    } catch (e) {
      setTocError(describeFailure(e, '读取目录'));
    } finally {
      setTocLoading(false);
    }
  }

  function onPageHide() {
    // 页面不可见/卸载：强制补发一次（fetch keepalive 可在卸载过程中完成）
    progress.flushSave(true);
    stats.flush(true);
  }

  function onVisibility() {
    if (document?.visibilityState === 'hidden') {
      progress.flushSave(true);
      stats.flush(true);
    }
  }

  function mount() {
    setWinW(getWinW());
    try {
      localStorage.setItem(`oread_lastread:${getBook().bookUrl}`, String(Date.now()));
    } catch {
      /* ignore */
    }
    loadAll();
    statsTimer = setInterval(stats.tick, 1000);
    window.addEventListener('pagehide', onPageHide);
    window.addEventListener('beforeunload', onPageHide);
    document.addEventListener('visibilitychange', onVisibility);
    window.addEventListener('keydown', gestures.onKeydown);
    window.addEventListener('keydown', noteChromeActivity);
    window.addEventListener('resize', onResize);
    window.addEventListener('orientationchange', onResize);
  }

  function unmount() {
    window.removeEventListener('pagehide', onPageHide);
    window.removeEventListener('beforeunload', onPageHide);
    document.removeEventListener('visibilitychange', onVisibility);
    window.removeEventListener('keydown', gestures.onKeydown);
    window.removeEventListener('keydown', noteChromeActivity);
    window.removeEventListener('resize', onResize);
    window.removeEventListener('orientationchange', onResize);
    clearInterval(statsTimer);
    chromeAuto.clear();
  }

  return { loadPrefs, loadAll, mount, unmount, onPageHide, onVisibility };
}
