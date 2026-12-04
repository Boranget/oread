<script>
  import { createEventDispatcher, onMount, onDestroy, tick } from 'svelte';
  import { api, describeFailure, getRole } from '../lib/api.js';
  import ExportDialog from '../lib/ExportDialog.svelte';
  import BookEditor from '../lib/BookEditor.svelte';
  import ReaderBookmarks from './ReaderBookmarks.svelte';
  import ReaderContent from './ReaderContent.svelte';
  import ReaderProbe from './ReaderProbe.svelte';
  import ReaderJump from './ReaderJump.svelte';
  import ReaderSearch from './ReaderSearch.svelte';
  import ReaderSettings from './ReaderSettings.svelte';
  import ReaderToc from './ReaderToc.svelte';
  import ReaderToolbar from './ReaderToolbar.svelte';
  import { isEmptyChapter, isVolumeTitle } from './readerContent.js';
  import { plainChars } from './readerHtml.js';
  import { buildBlocks, parasFor, titleFor } from './readerContentModel.js';
  import { createImageLoader } from './readerImages.js';
  import { createReadingStats } from './readerStats.js';
  import { createAutoScroll } from './readerAuto.js';
  import { createProgressTracker } from './readerProgress.js';
  import { createToastTimer, resolveStartChapter } from './readerSession.js';
  import { loadReaderPrefs, saveReaderPref } from './readerPrefs.js';
  import { togglePanel as nextPanel, closePanel, createChromeAutoHide } from './readerChrome.js';
  import { createGestures } from './readerGestures.js';
  import { packPages, pageForPara } from './readerPaginate.js';
  import { createTurnController } from './readerTurns.js';
  import { createViewportController } from './readerViewport.js';
  import { createChapterController } from './readerChapters.js';
  import { clamp, clamp01, isReadable, sibling } from './readerMath.js';
  import { applyTheme, currentTheme, THEMES, setTheme as persistTheme } from '../lib/theme.js';
  import {
    FONT_STACKS,
    WIDTH_OPTIONS,
    fontServerValue,
    readLocalLayout,
    syncLayoutSettings,
    widthPxFromId,
    writeLocalLayout,
  } from '../lib/readingPrefs.js';

  export let book; // { bookUrl, sourceId, name, author, coverUrl, intro }
  const dispatch = createEventDispatcher();
  const isAdmin = getRole() === 'admin';

  const MODES = ['scroll', 'paged', 'fade'];

  let info = null;
  let chapters = [];
  let tocLoading = true;
  let tocError = '';

  // 搜索结果 / 书架带来的 name、author、cover、intro 作为详情与目录的 seed。
  $: seed = {
    name: book.name || '',
    author: book.author || '',
    intro: book.intro || '',
    coverUrl: book.coverUrl || '',
  };

  let current = null;
  let currentPos = -1;
  let contentLoading = false;
  let contentError = '';

  // ---- 正文内嵌图片 ----
  // 与漫画链路共用 /api/book/image 代理：先 fetch 成 Blob，再由 objectURL 渲染，
  // 这样 <img src> 也能带上 Bearer，不新增任何图片请求方式。
  const imageLoader = createImageLoader({
    load: (src, chapterUrl) =>
      api.comicImage(
        book.sourceId || '',
        src,
        chapterUrl || (current && current.url) || '',
        book.bookUrl || ''
      ),
  });
  const imgState = imageLoader.state;

  // 侧栏/弹层：同一时间只打开一个，用单个 active 名称代替 5 个布尔，
  // 避免「开 A 忘关 B」导致多个面板叠在一起。
  let panel = '';
  $: showToc = panel === 'toc';
  $: showPanel = panel === 'panel';
  $: showBookmarks = panel === 'bookmarks';
  $: showSearch = panel === 'search';
  $: showJump = panel === 'jump';
  let showExport = false;
  let showEditor = false;
  let editorSaved = false;
  let controlsVisible = true;
  let toast = '';
  const toastCtl = createToastTimer({ set: (m) => (toast = m), duration: 2200 });
  // 沉浸阅读：控制栏在无操作后自动隐藏，鼠标移到顶部/底部或点击中间区域再唤出。
  // 停留时间刻意短一些，点完按钮后尽快回到正文。

  // 排版偏好：初始来自后端 user_settings，宽度/亮度/字形/速度仅存本机
  let font = 18;
  let lineHeight = 1.75;
  let theme = currentTheme();
  // 页宽/字体族以服务端 user_settings 为准，本机 key 仅作离线兜底
  const initialLayout = readLocalLayout();
  let width = initialLayout.width;
  let fontFamily = initialLayout.fontFamily;

  // 本机阅读偏好（模式/亮度/字形/速度/跨页）统一从 readerPrefs 读取。
  const localPrefs = loadReaderPrefs();
  let readMode = localPrefs.readMode;
  let brightness = localPrefs.brightness;
  let zhMode = localPrefs.zhMode;
  let autoSpeed = localPrefs.autoSpeed;
  let autoOn = false;

  // 分页 / 仿真翻页：页模型是显式的 pages[]，不再用 CSS columns 的 scrollLeft
  // 反推页数。分页与动画都只依赖 pages + pageIndex。
  let viewW = 0;
  let viewH = 0;
  // 窗口宽度用于判断是否跨页：viewW 会被桌面 780px 栏宽限制，不能用来判断宽屏。
  let winW = typeof window !== 'undefined' ? window.innerWidth : 0;
  let pageCount = 1;
  let pageIndex = 0;
  let pages = [];
  // 宽屏跨页：auto 在 >=1080px 时自动双页，on 强制双页，off 始终单页。
  let spreadMode = localPrefs.spread;
  // 翻页状态机（turn/navPending/navBurst/navGen/paginatePending 等）由
  // readerTurns 持有；这里只保留模板要读的 turn 镜像，由 onTurnChange 回写。
  let turn = null;

  // 隐藏测量层：当前章与跨章预排版各一份。
  let probe = null;
  let pendingProbe = null;
  let pendingData = null;
  let pendingPos = -1;
  let pendingParas = [];
  let pendingBlocks = [];
  let lastLayoutSig = '';
  let lastImgSig = '';

  let scrollEl = null;

  let resizeTimer = null;
  let suppressScroll = false;
  let restored = false;

  // 阅读统计：本会话累计，定期增量上报
  let statsTimer = null;
  const stats = createReadingStats({
    recordReading: (payload, keepalive) => api.recordReading(payload, keepalive),
    getBookId: () => book.bookUrl,
    getName: () => (info && info.name) || book.name,
    getChapterIndex: () => currentPos,
    getTotalChapters: () => chapters.length,
    isVisible: () => document.visibilityState === 'visible',
  });

  // 自动滚动 / 自动翻页
  const auto = createAutoScroll({
    isPaged: () => isPaged,
    canStart: () => !!current && !contentLoading,
    getScrollEl: () => scrollEl,
    getNextPos: () => nextPos,
    openChapter,
    isLoading: () => contentLoading,
    hasError: () => contentError,
    setPage: (i) => setPage(i),
    getPageIndex: () => pageIndex,
    getPageCount: () => pageCount,
    getSpeed: () => autoSpeed,
    setOn: (v) => (autoOn = v),
    onStart: () => (panel = ''),
    toast: showToast,
  });

  // 阅读进度：本地 0..1 章内比例 + 30s 节流上报
  const progressKey = (id) => `oread_progress:${id}`;
  const progress = createProgressTracker({
    setProgress: (payload, keepalive) => api.setProgress(payload, keepalive),
    key: progressKey,
    getScrollEl: () => scrollEl,
    isPaged: () => isPaged,
    getViewW: () => viewW,
    getPageCount: () => pageCount,
    getPageIndex: () => pageIndex,
    setPageIndex: (i) => (pageIndex = i),
    getSuppress: () => suppressScroll,
    setSuppress: (v) => (suppressScroll = v),
    getPos: () => currentPos,
    getBookUrl: () => book.bookUrl,
    getChapterCount: () => chapters.length,
    getRestored: () => restored,
  });

  // 手势：点击分区翻页/显隐控制栏、上下滑切章、滚轮与键盘
  const gestures = createGestures({
    getScrollEl: () => scrollEl,
    isPaged: () => isPaged,
    isBlocked: () => !current || contentLoading || panel !== '',
    panelsOpen: () => panel !== '',
    prevPage,
    nextPage,
    toggleControls,
    toggleToc,
    openChapter,
    toggleAuto: auto.toggle,
    stopAuto: () => {
      if (autoOn) auto.stop();
    },
    getPrevPos: () => prevPos,
    getNextPos: () => nextPos,
    isExportOpen: () => showExport,
    onEscape: () => {
      if (showExport) showExport = false;
      else if (panel) panel = '';
    },
  });

  // 翻页状态机下沉到 readerTurns：队列自身状态全在控制器内部，页面状态一律
  // 通过 getter/setter 注入，组件不复制状态。turn 只作为模板镜像由 onTurnChange 回写。
  const turns = createTurnController({
    tick,
    getScrollEl: () => scrollEl,
    getViewW: () => viewW,
    getPages: () => pages,
    setPages: (v) => (pages = v),
    getPageIndex: () => pageIndex,
    setPageIndex: (v) => (pageIndex = v),
    getPageCount: () => pageCount,
    countForPages,
    getCurrent: () => current,
    getCurrentPos: () => currentPos,
    setCurrentPos: (v) => (currentPos = v),
    setCurrent: (v) => (current = v),
    getContentLoading: () => contentLoading,
    setContentLoading: (v) => (contentLoading = v),
    setContentError: (v) => (contentError = v),
    setRestored: (v) => (restored = v),
    getNextPos: () => nextPos,
    getPrevPos: () => prevPos,
    getAutoOn: () => autoOn,
    setSuppress: (v) => (suppressScroll = v),
    getIsPaged: () => isPaged,
    getIsFade: () => isFade,
    getSpread: () => effSpread,
    getPageW: () => pageW,
    loadChapterPages: (pos) => chaptersCtl.loadChapterPages(pos),
    schedulePaginate,
    applyPageScroll,
    progress,
    stats,
    showToast,
    plainChars,
    autoStop: () => auto.stop(),
    openChapter: (pos, opts) => chaptersCtl.openChapter(pos, opts),
    onTurnChange: (v) => (turn = v),
  });

  // 视口/分页下沉到 readerViewport：pages、viewW/viewH、pending* 仍是组件状态，
  // 防抖定时器与 paginateSeq 只在控制器内部。
  const viewport = createViewportController({
    tick,
    getScrollEl: () => scrollEl,
    getProbe: () => probe,
    getPendingProbe: () => pendingProbe,
    getViewW: () => viewW,
    getViewH: () => viewH,
    setViewW: (v) => (viewW = v),
    setViewH: (v) => (viewH = v),
    getPageBlocks: () => pageBlocks,
    getPages: () => pages,
    setPages: (v) => (pages = v),
    getPageIndex: () => pageIndex,
    setPageIndex: (v) => (pageIndex = v),
    getPageCount: () => pageCount,
    getPagesPerView: () => pagesPerView,
    getIsPaged: () => isPaged,
    getImgSig: () => imgSig,
    getCurrent: () => current,
    setSuppress: (v) => (suppressScroll = v),
    setPendingData: (v) => (pendingData = v),
    setPendingPos: (v) => (pendingPos = v),
    packPages,
    pageForPara,
    progress,
    cancelTurns: () => turns.cancelTurnQueue(),
    getIsTurning: () => turns.isTurning(),
    markPending: () => turns.markPaginatePending(),
  });

  // 章节加载/跳转/跨章预排版下沉到 readerChapters：请求令牌与章节缓存在控制器
  // 内部，正文数据、页带与面板状态仍通过 getter/setter 注入。
  const chaptersCtl = createChapterController({
    api,
    describeFailure,
    plainChars,
    tick,
    getBook: () => book,
    getInfo: () => info,
    getChapters: () => chapters,
    getZhMode: () => zhMode,
    getLayoutSig: () => layoutSig,
    getImgSig: () => imgSig,
    getParas: () => paras,
    getScrollEl: () => scrollEl,
    getCurrent: () => current,
    setCurrent: (v) => (current = v),
    getCurrentPos: () => currentPos,
    setCurrentPos: (v) => (currentPos = v),
    getPages: () => pages,
    setPages: (v) => (pages = v),
    getPageIndex: () => pageIndex,
    setPageIndex: (v) => (pageIndex = v),
    getPageCount: () => pageCount,
    getPagesPerView: () => pagesPerView,
    getIsPaged: () => isPaged,
    setContentLoading: (v) => (contentLoading = v),
    setContentError: (v) => (contentError = v),
    setPanel: (v) => (panel = v),
    setSuppress: (v) => (suppressScroll = v),
    setRestored: (v) => (restored = v),
    imageLoader,
    parasFor,
    pageForPara,
    isReadable,
    clamp,
    clamp01,
    stats,
    progress,
    showToast,
    cancelTurns: () => turns.cancelTurnQueue(),
    viewport,
  });

  // 面板/弹窗打开、自动滚动时保持控制栏；其余时间按阅读节奏自动隐藏。
  $: panelsOpen = panel !== '' || showExport || showEditor;

  const chromeAuto = createChromeAutoHide({
    isPanelOpen: () => panelsOpen,
    isAutoOn: () => autoOn,
    isVisible: () => controlsVisible,
    setVisible: (v) => (controlsVisible = v),
    hasSelection: () =>
      !!(window.getSelection && String(window.getSelection()).trim()),
  });

  $: if (panelsOpen || !controlsVisible || autoOn) {
    chromeAuto.clear();
  } else {
    chromeAuto.schedule();
  }

  function noteChromeActivity() {
    chromeAuto.noteActivity();
  }

  function onChromePointer(e) {
    if (controlsVisible) {
      noteChromeActivity();
      return;
    }
    if (e.pointerType && e.pointerType !== 'mouse' && e.pointerType !== 'pen') return;
    if (e.clientY <= 64 || e.clientY >= window.innerHeight - 80) {
      void setControlsVisible(true);
    }
  }

  onMount(() => {
    winW = window.innerWidth;
    try {
      localStorage.setItem(`oread_lastread:${book.bookUrl}`, String(Date.now()));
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
    return () => {
      window.removeEventListener('pagehide', onPageHide);
      window.removeEventListener('beforeunload', onPageHide);
      document.removeEventListener('visibilitychange', onVisibility);
      window.removeEventListener('keydown', gestures.onKeydown);
      window.removeEventListener('keydown', noteChromeActivity);
      window.removeEventListener('resize', onResize);
      window.removeEventListener('orientationchange', onResize);
    };
  });

  onDestroy(() => {
    turns.cancelTurnQueue();
    viewport.dispose();
    clearTimeout(resizeTimer);
    toastCtl.clear();
    chromeAuto.clear();
    clearInterval(statsTimer);
    stats.flush(true);
    auto.dispose();
    progress.dispose();
    imageLoader.dispose();
  });

  function onPageHide() {
    // 页面不可见/卸载：强制补发一次（fetch keepalive 可在卸载过程中完成）
    progress.flushSave(true);
    stats.flush(true);
  }

  function onVisibility() {
    if (document.visibilityState === 'hidden') {
      progress.flushSave(true);
      stats.flush(true);
    }
  }

  async function loadPrefs() {
    try {
      const s = await api.settings();
      if (!s) return;
      if (s.font_size) font = s.font_size;
      if (s.line_height) lineHeight = s.line_height;
      if (THEMES.includes(s.theme)) theme = applyTheme(s.theme);
      if (MODES.includes(s.read_mode) && s.read_mode !== readMode) {
        changeMode(s.read_mode, false);
      }
      // 页宽/字体族：服务端优先；首次读取时把旧本机值迁移到账号（服务端仍为默认值才写）
      const layout = await syncLayoutSettings(s);
      if (layout.width !== width || layout.fontFamily !== fontFamily) {
        if (restored) {
          await reflowKeepingPlace(() => {
            width = layout.width;
            fontFamily = layout.fontFamily;
          });
        } else {
          width = layout.width;
          fontFamily = layout.fontFamily;
        }
      }
    } catch {
      /* 离线：继续用本机缓存值 */
    }
  }

  // 替换规则只在「入馆 → 内容净化」里对落库文件执行，阅读时不再自动套用。
  async function loadAll() {
    tocLoading = true;
    tocError = '';
    contentError = '';
    loadPrefs();
    if (!book.bookUrl) {
      tocError = '缺少书籍地址，无法加载目录。请从书架或搜索结果重新打开这本书。';
      tocLoading = false;
      return;
    }
    // 详情是可选装饰：单独发起，失败/变慢都不阻塞目录与正文。
    // 之前把它和目录放在同一个 Promise.all 里，域名链路抖动时一个 45s 超时
    // 会让整页一直停在“正在打开书籍”，正文迟迟不出现。
    api
      .bookInfo(book.sourceId, book.bookUrl, seed)
      .then((b) => {
        info = b;
      })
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
      chapters = resolved.chapters;
      if (!chapters.length) {
        tocError = '目录为空：书源可能未返回章节，或目录规则失效。';
        return;
      }
      // 先渲染阅读容器，再加载正文：分页模式必须先有容器宽度/高度才能测量列数
      tocLoading = false;
      await tick();
      await openChapter(resolved.start, { ratio: resolved.ratio, initial: true });
    } catch (e) {
      tocError = describeFailure(e, '读取目录');
    } finally {
      tocLoading = false;
    }
  }

  $: prevPos = sibling(currentPos, -1, chapters);
  $: nextPos = sibling(currentPos, 1, chapters);

  // 正文语义块 → 阅读器段落。分页、滚动、跳转、搜索都共用这一份转换结果。
  // mode/list 显式传入：Svelte 只跟踪语句里直接出现的变量，闭包里的
  // zhMode/chapters 不会触发重算，繁简切换就会停在旧文本上。
  $: paras = current ? parasFor(current, currentPos, zhMode, chapters) : [];
  $: imageParas = paras.filter((p) => p.type === 'image');
  $: if (current && imageParas.length) imageLoader.queue(imageParas, current.url);
  // 阅读模式由用户在阅读器内选择；墨水屏主题只改配色，不改布局与模式
  $: isPaged = readMode !== 'scroll';
  $: isFade = readMode === 'fade';
  // 窄屏不跨页；auto 在宽屏自动开启，用户也可以强制开/关。
  $: effSpread =
    isPaged &&
    winW >= 760 &&
    (spreadMode === 'on' || (spreadMode === 'auto' && winW >= 1080));
  $: effFont = font;
  $: effLine = lineHeight;
  $: displayTitle = titleFor(current, currentPos, zhMode, info, chapters, book.name);
  // 空正文不再渲染成“只有标题的空白页”：给出明确原因与可操作入口（重试/下一章/目录）。
  $: chapterEmpty =
    !!current && !contentError && !contentLoading && paras.length === 0 && isEmptyChapter(current);
  $: emptyIsVolume = chapterEmpty && isVolumeTitle(displayTitle);
  $: emptyTitle = emptyIsVolume ? '这是分卷标题' : '本章内容为空';
  $: emptyHint = emptyIsVolume
    ? '该目录项只用于分卷分组，没有正文。请跳到下一章，或从目录选择正文。'
    : current?.placeholder_suspected
      ? '源站返回的是付费/占位内容，没有解析到正文。可以重试本章，或联系管理员重新导入这本书。'
      : '可能是书源规则失效、源站返回占位页，或上一次抓取失败。可以重试本章，或先阅读其他章节。';
  $: dimOpacity = ((100 - brightness) / 100) * 0.82;

  // 统一页模型：paged/fade 用固定页高，scroll 用一整页连续流。
  $: pagesPerView = effSpread ? 2 : 1;
  $: pageW = isPaged
    ? effSpread
      ? Math.max(1, Math.floor(viewW / 2))
      : Math.max(1, viewW)
    : Math.max(
        1,
        Math.min(viewW || 0, width === 'full' ? viewW || 0 : widthPxFromId(width))
      );
  $: probeWidth = Math.max(1, pageW - 36);
  $: pageCount = isPaged ? Math.max(1, Math.ceil(pages.length / pagesPerView)) : 1;
  $: pageBlocks = buildBlocks(current, currentPos, paras, info, zhMode, chapters, book.name);
  // 滚动模式没有分页：整章就是一页连续流。图片尺寸/繁简切换后要同步刷新，
  // 否则 pages[0] 会停留在旧文本上。加载中/加载失败时保持空页，让加载态和
  // 错误态优先显示，而不是只渲染一个章节标题。
  $: if (!isPaged && !contentLoading && !contentError) {
    pages = pageBlocks.length ? [{ fragments: pageBlocks }] : [];
  }
  $: pendingParas = pendingData ? parasFor(pendingData, pendingPos, zhMode, chapters) : [];
  $: pendingBlocks = pendingData
    ? buildBlocks(pendingData, pendingPos, pendingParas, info, zhMode, chapters, book.name)
    : [];
  $: layoutSig = `${viewW}|${viewH}|${effFont}|${effLine}|${fontFamily}|${effSpread}|${zhMode}|${width}|${readMode}|${chapters.length}|${info?.name || ''}|${info?.author || ''}|${info?.origin_name || ''}`;
  $: imgSig = Object.values($imgState)
    .map((r) => `${r.status}:${r.width || 0}x${r.height || 0}`)
    .join('|');
  $: if (imgSig !== lastImgSig) {
    lastImgSig = imgSig;
    if (current && isPaged) schedulePaginate();
  }
  // 视口、分页、锚点逻辑已下沉到 readerViewport，这里只保留组件侧薄包装。
  function measureViewport() {
    viewport.measureViewport();
  }

  function countForPages(list) {
    return viewport.countForPages(list);
  }

  async function paginateNow() {
    return viewport.paginateNow();
  }

  async function paginateData(data, pos) {
    return viewport.paginateData(data, pos);
  }

  // 重排锚点：记录「当前视口左上角所在的段落」，而不是一个 0..1 的比例。
  // 比例在分页下会随每页行数漂移（同样的比例落到的页会变），段落锚点更稳。
  // 如果视口顶部落在某段的续段上（段首在上一页/上方），就返回 -1 交给比例兜底，
  // 否则 pageForPara/querySelector 会把位置拉回段首，造成重排后向上跳一页。
  function captureAnchorPara() {
    return viewport.captureAnchorPara();
  }

  function applyPageScroll() {
    viewport.applyPageScroll();
  }

  async function restoreAnchorPage(anchor, ratio) {
    return viewport.restoreAnchorPage(anchor, ratio);
  }

  async function reflowKeepingPlace(mutate) {
    await viewport.reflowKeepingPlace(mutate);
  }

  function schedulePaginate() {
    viewport.schedulePaginate();
  }

  $: if (layoutSig !== lastLayoutSig) {
    lastLayoutSig = layoutSig;
    chaptersCtl.clearCache();
    if (current && isPaged && viewW > 0 && viewH > 0) schedulePaginate();
  }

  // 章节加载统一走 readerChapters，组件只留同名薄包装给模板/注入方。
  function openChapter(pos, opts) {
    return chaptersCtl.openChapter(pos, opts);
  }

  function retryChapter() {
    chaptersCtl.retryChapter();
  }

  function chooseChapter(pos) {
    chaptersCtl.chooseChapter(pos);
  }


  function toggleToc() {
    panel = nextPanel(panel, 'toc');
  }

  // ---- 跳转定位：章节 + 章内比例/页码 + 段落 ----
  function openJump() {
    if (currentPos < 0) return;
    panel = 'jump';
  }

  async function gotoJump(detail) {
    await chaptersCtl.gotoJump(detail);
  }

  // ---- 书签：位置沿用阅读进度同一套 0..1 章内比例 ----
  function togglePanel() {
    panel = nextPanel(panel, 'panel');
  }

  function toggleBookmarks() {
    panel = nextPanel(panel, 'bookmarks');
  }

  async function gotoBookmark(bm) {
    await chaptersCtl.gotoBookmark(bm);
  }

  // ---- 书内搜索：后端只检索已缓存正文，complete=false 要如实提示 ----
  function toggleBookSearch() {
    panel = nextPanel(panel, 'search');
  }

  async function gotoSearchHit(hit) {
    await chaptersCtl.gotoSearchHit(hit);
  }

  // ---- 模式切换：保持当前阅读锚点 ----
  async function changeMode(m, persist = true) {
    if (!MODES.includes(m) || m === readMode) return;
    const anchor = captureAnchorPara();
    const keep = restored ? progress.currentRatio() : 0;
    auto.stop();
    turns.cancelTurnQueue();
    readMode = m;
    saveReaderPref('readMode', m);
    if (persist) queueSettingsSave();
    await tick();
    measureViewport();
    await paginateNow();
    await restoreAnchorPage(anchor, keep);
    progress.recordRatio(progress.currentRatio());
  }

  // ---- 页模型驱动的翻页：动画只消费 pages[]，不再克隆整章 DOM ----
  // 状态机本体（turn 镜像之外的全部队列状态）已在 readerTurns.js，见上方 turns。
  // 下方只保留跨章预排版与组件侧的薄包装。

  // 跨章预排版：优先用缓存；缓存键带上排版签名，字号/页宽变化后自动失效。
  // 图片尺寸会影响页高，缓存里记下当时的 imgSig；图片加载完成后再用缓存的
  // 正文重新排版，避免把「占位图高度」算出来的旧分页直接拿去翻页。
  async function loadChapterPages(pos) {
    return chaptersCtl.loadChapterPages(pos);
  }

  // 组件侧薄包装：自动翻页、手势层与模板都走这三个入口，实现全在 readerTurns。
  async function setPage(idx, smooth = true) {
    await turns.setPage(idx, smooth);
  }

  function prevPage() {
    turns.prevPage();
  }

  function nextPage() {
    turns.nextPage();
  }

  // 标题栏的章节导航：上一章从末页进入，下一章从首页进入。
  function goPrevChapter() {
    if (prevPos >= 0) {
      if (autoOn) auto.stop();
      openChapter(prevPos, { ratio: 0.999 });
    }
  }

  function goNextChapter() {
    if (nextPos >= 0) {
      if (autoOn) auto.stop();
      openChapter(nextPos, { ratio: 0 });
    }
  }

  // 控制栏是覆盖层：显隐只切换浮层，正文视口尺寸不变，因此这里不重新分页。
  // 只有真实视口变化（全屏、缩放、横竖屏）才需要重排，见 onResize。
  async function setControlsVisible(visible) {
    if (controlsVisible === visible) return;
    controlsVisible = visible;
    if (visible) noteChromeActivity();
  }

  async function toggleControls() {
    await setControlsVisible(!controlsVisible);
  }

  // ---- 排版调整：保持当前阅读位置（段落锚点）不跳动 ----
  async function applyStyle(mutator) {
    await reflowKeepingPlace(mutator);
    queueSettingsSave();
  }

  function stepFont(delta) {
    applyStyle(() => (font = clamp(effFont + delta, 12, 30)));
  }
  function stepLine(delta) {
    applyStyle(() => (lineHeight = clamp(Math.round((effLine + delta) * 10) / 10, 1.2, 2.6)));
  }
  function setTheme(t) {
    // 与设置页共用全局主题（html[data-theme]）；写入口只有 theme.setTheme。
    theme = applyTheme(t);
    void persistTheme(t);
  }
  function setWidth(w) {
    if (!WIDTH_OPTIONS.some((x) => x.id === w)) return;
    writeLocalLayout(w, fontFamily);
    applyStyle(() => (width = w));
  }
  function setFontFamily(f) {
    if (!FONT_STACKS[f]) return;
    writeLocalLayout(width, f);
    applyStyle(() => (fontFamily = f));
  }
  function setSpread(m) {
    if (!['auto', 'on', 'off'].includes(m)) return;
    turns.cancelTurnQueue();
    applyStyle(() => (spreadMode = m));
    saveReaderPref('spread', m);
  }
  function setZh(m) {
    zhMode = m;
    saveReaderPref('zhMode', m);
  }
  function setBrightness(v) {
    brightness = clamp(Number(v), 0, 100);
    saveReaderPref('brightness', brightness);
  }
  function setAutoSpeed(v) {
    autoSpeed = clamp(Number(v), 1, 10);
    saveReaderPref('autoSpeed', autoSpeed);
    if (autoOn && isPaged) auto.schedule();
  }

  let settingsTimer = null;
  function queueSettingsSave() {
    clearTimeout(settingsTimer);
    settingsTimer = setTimeout(() => {
      api
        .saveSettings({
          font_size: font,
          line_height: lineHeight,
          read_mode: readMode,
          page_width: widthPxFromId(width),
          font_family: fontServerValue(fontFamily),
        })
        .catch(() => {});
    }, 800);
  }

  function showToast(msg) {
    toastCtl.show(msg);
  }

  // 窗口缩放/横竖屏切换：按当前视口顶部段落重排，而不是按章内比例。
  function onResize() {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(async () => {
      if (!scrollEl) return;
      await reflowKeepingPlace(() => {
        winW = window.innerWidth;
      });
    }, 280);
  }

  function close() {
    auto.stop();
    progress.flushSave();
    stats.flush(true);
    dispatch('close');
  }
</script>

<div
  class="rd-root theme-{theme}"
  on:pointermove={onChromePointer}
  on:wheel={noteChromeActivity}
>
  <ReaderToolbar
    visible={controlsVisible}
    title={info?.name || book.name || '阅读'}
    {showToc}
    {showBookmarks}
    {prevPos}
    {nextPos}
    on:back={close}
    on:toc={toggleToc}
    on:bookmarks={toggleBookmarks}
    on:export={() => (showExport = true)}
    on:settings={togglePanel}
    on:prev-chapter={goPrevChapter}
    on:next-chapter={goNextChapter}
  />

  <ReaderContent
    session={{
      tocLoading,
      tocError,
      current,
      currentPos,
      chapters,
      info,
      contentLoading,
      contentError,
      chapterEmpty,
      emptyTitle,
      emptyHint,
      nextPos,
      currentRatio: progress.currentRatio,
      loadAll,
      retryChapter,
      openChapter,
    }}
    view={{
      isPaged,
      isFade,
      pages,
      pageIndex,
      pageCount,
      viewW,
      viewH,
      pageW,
      pagesPerView,
      fontSize: effFont,
      lineHeight: effLine,
      fontStack: FONT_STACKS[fontFamily],
      spread: effSpread,
      turn,
      imgState: $imgState,
      controlsVisible,
      dimOpacity,
      autoOn,
      autoSpeed,
      toast,
      onScroll: progress.onScroll,
      onReaderClick: gestures.onClick,
      onTouchStart: gestures.onTouchStart,
      onTouchEnd: gestures.onTouchEnd,
      onTouchCancel: gestures.onTouchCancel,
      onWheel: gestures.onWheel,
      retryImage: imageLoader.retry,
      onImgError: imageLoader.markError,
      toggleToc,
      stopAuto: auto.stop,
      prevPage,
      nextPage,
    }}
    bind:scrollEl
    on:turnend={turns.onTurnEnd}
  />

  {#if isPaged}
    <ReaderProbe
      blocks={pageBlocks}
      contentWidth={probeWidth}
      contentHeight={Math.max(0, viewH - 36)}
      fontSize={effFont}
      lineHeight={effLine}
      fontStack={FONT_STACKS[fontFamily]}
      imgState={$imgState}
      onImgError={imageLoader.markError}
      retryImage={imageLoader.retry}
      onImgLoad={imageLoader.noteSize}
      bind:this={probe}
    />
    {#if pendingData}
      <ReaderProbe
        blocks={pendingBlocks}
        contentWidth={probeWidth}
        contentHeight={Math.max(0, viewH - 36)}
        fontSize={effFont}
        lineHeight={effLine}
        fontStack={FONT_STACKS[fontFamily]}
        imgState={$imgState}
        onImgError={imageLoader.markError}
        retryImage={imageLoader.retry}
        onImgLoad={imageLoader.noteSize}
        bind:this={pendingProbe}
      />
    {/if}
  {/if}

  <ReaderToc
    show={showToc}
    chapters={chapters}
    currentPos={currentPos}
    on:close={() => (panel = closePanel(panel, 'toc'))}
    on:choose={(e) => chooseChapter(e.detail)}
  />

  <ReaderSettings
    show={showPanel}
    readMode={readMode}
    spreadMode={spreadMode}
    effFont={effFont}
    effLine={effLine}
    fontFamily={fontFamily}
    theme={theme}
    zhMode={zhMode}
    isPaged={isPaged}
    width={width}
    brightness={brightness}
    autoOn={autoOn}
    autoSpeed={autoSpeed}
    canEdit={isAdmin}
    on:close={() => (panel = closePanel(panel, 'panel'))}
    on:mode={(e) => changeMode(e.detail)}
    on:spread={(e) => setSpread(e.detail)}
    on:font-step={(e) => stepFont(e.detail)}
    on:line-step={(e) => stepLine(e.detail)}
    on:font-family={(e) => setFontFamily(e.detail)}
    on:jump={openJump}
    on:theme={(e) => setTheme(e.detail)}
    on:zh={(e) => setZh(e.detail)}
    on:width={(e) => setWidth(e.detail)}
    on:brightness={(e) => setBrightness(e.detail)}
    on:toggle-auto={auto.toggle}
    on:speed={(e) => setAutoSpeed(e.detail)}
    on:bookmarks={toggleBookmarks}
    on:search={toggleBookSearch}
    on:edit={() => {
      panel = '';
      editorSaved = false;
      showEditor = true;
    }}
  />

  <ReaderBookmarks
    bookUrl={book.bookUrl}
    show={showBookmarks}
    currentPos={currentPos}
    chapterTitle={chapters[currentPos]?.title || ''}
    hasContent={!!current}
    getRatio={() => progress.currentRatio()}
    on:close={() => (panel = closePanel(panel, 'bookmarks'))}
    on:goto={(e) => gotoBookmark(e.detail)}
    on:toast={(e) => showToast(e.detail)}
  />

  <ReaderSearch
    bookUrl={book.bookUrl}
    show={showSearch}
    on:close={() => (panel = closePanel(panel, 'search'))}
    on:goto={(e) => gotoSearchHit(e.detail)}
  />

  <ReaderJump
    show={showJump}
    chapters={chapters}
    currentPos={currentPos}
    getRatio={() => progress.currentRatio()}
    pageIndex={pageIndex}
    pageCount={pageCount}
    isPaged={isPaged}
    parasCount={paras.length}
    on:close={() => (panel = closePanel(panel, 'jump'))}
    on:jump={(e) => gotoJump(e.detail)}
  />

  {#if showExport}
    <ExportDialog
      bookUrl={book.bookUrl}
      name={info?.name || book.name || ''}
      on:close={() => (showExport = false)}
    />
  {/if}

  {#if showEditor}
    <BookEditor
      bookUrl={book.bookUrl}
      initialTab="content"
      initialChapter={current?.url || ''}
      on:close={() => {
        showEditor = false;
        // 保存过正文就重拉本章，避免继续显示旧段落。
        if (editorSaved && currentPos >= 0) openChapter(currentPos);
      }}
      on:saved={() => (editorSaved = true)}
    />
  {/if}
</div>

<style>
  .rd-root {
    --rd-bg: #faf9f6;
    --rd-fg: #202124;
    --rd-muted: #7c7c80;
    --rd-panel: #ffffff;
    --rd-border: #e6e3dc;
    --rd-accent: #b3392f;
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 20;
    display: flex;
    flex-direction: column;
    background: var(--rd-bg);
    color: var(--rd-fg);
    font-family: system-ui, -apple-system, 'PingFang SC', 'Microsoft YaHei', serif;
  }
  .theme-dark {
    --rd-bg: #15171b;
    --rd-fg: #c9ccd1;
    --rd-muted: #8b9096;
    --rd-panel: #1e2127;
    --rd-border: #2c313a;
    --rd-accent: #d8756b;
  }
  .theme-sepia {
    --rd-bg: #f5ecd9;
    --rd-fg: #2f2a22;
    --rd-muted: #6b6357;
    --rd-panel: #fbf6ea;
    --rd-border: #d8ccb6;
    --rd-accent: #8a5a2b;
  }
  .theme-eink {
    --rd-bg: #ffffff;
    --rd-fg: #000000;
    --rd-muted: #333333;
    --rd-panel: #ffffff;
    --rd-border: #cccccc;
    --rd-accent: #000000;
  }

</style>
