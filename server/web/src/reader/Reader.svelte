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
  import { convertZh } from '../lib/zhconvert.js';
  import { isEmptyChapter, isVolumeTitle } from './readerContent.js';
  import { blocksToParas, htmlToParas, plainChars } from './readerHtml.js';
  import { createImageLoader } from './readerImages.js';
  import { createReadingStats } from './readerStats.js';
  import { createAutoScroll } from './readerAuto.js';
  import { createProgressTracker } from './readerProgress.js';
  import { createToastTimer } from './readerSession.js';
  import { createGestures } from './readerGestures.js';
  import { packPages, pageForPara } from './readerPaginate.js';
  import { turnDuration, turnStep } from './readerTurn.js';
  import { clamp, clamp01, clampPos, isReadable, num, sibling } from './readerMath.js';
  import { setTheme as persistTheme } from '../lib/theme.js';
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

  let showToc = false;
  let showPanel = false;
  let showExport = false;
  let showEditor = false;
  let editorSaved = false;
  let controlsVisible = true;
  let toast = '';
  const toastCtl = createToastTimer({ set: (m) => (toast = m), duration: 2200 });
  // 沉浸阅读：控制栏在无操作后自动隐藏，鼠标移到顶部/底部或点击中间区域再唤出。
  // 停留时间刻意短一些，点完按钮后尽快回到正文。
  const CHROME_HIDE_MS = 2200;
  let chromeTimer = null;

  // 排版偏好：初始来自后端 user_settings，宽度/亮度/字形/速度仅存本机
  let font = 18;
  let lineHeight = 1.75;
  let theme = 'light';
  // 页宽/字体族以服务端 user_settings 为准，本机 key 仅作离线兜底
  const initialLayout = readLocalLayout();
  let width = initialLayout.width;
  let fontFamily = initialLayout.fontFamily;

  // 书签 / 书内搜索
  let showBookmarks = false;
  let showSearch = false;

  // 跳转定位（章节 + 章内比例/页码 + 段落）
  let showJump = false;
  let readMode = MODES.includes(localStorage.getItem('oread_read_mode'))
    ? localStorage.getItem('oread_read_mode')
    : 'scroll';
  let brightness = clamp(num(localStorage.getItem('oread_brightness'), 100), 0, 100);
  let zhMode = ['off', 's', 't'].includes(localStorage.getItem('oread_zh_mode'))
    ? localStorage.getItem('oread_zh_mode')
    : 'off';
  let autoSpeed = clamp(num(localStorage.getItem('oread_auto_speed'), 3), 1, 10);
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
  let spreadMode = ['auto', 'on', 'off'].includes(localStorage.getItem('oread_spread'))
    ? localStorage.getItem('oread_spread')
    : 'auto';
  let turn = null;
  // 每次翻页递增，让翻页层重新触发 CSS animation。
  let turnSeq = 0;
  let turnResolve = null;
  let turnFallback = null;
  // 快速连翻：记录相对 committed 页的待翻页数，动画结束后继续消费。
  let navPending = 0;
  // 最近一小段时间内的翻页输入次数：用于缩短动画、合并多页。
  let navBurst = 0;
  let navBurstAt = 0;
  let navBurstTimer = null;
  let turning = false;
  // 每次取消翻页队列递增：网络加载跨章页期间用户跳章/重排时，
  // 旧的 pump 循环不能再用过期目标提交。
  let navGen = 0;
  // 翻页动画期间图片加载完成会请求重排，先记下来，动画提交后再排。
  let paginatePending = false;

  // 隐藏测量层：当前章与跨章预排版各一份。
  let probe = null;
  let pendingProbe = null;
  let pendingData = null;
  let pendingPos = -1;
  let pendingParas = [];
  let pendingBlocks = [];
  let paginateTimer = null;
  let paginateSeq = 0;
  let lastLayoutSig = '';
  let lastImgSig = '';
  const chapterCache = new Map();

  let scrollEl = null;

  let resizeTimer = null;
  let reqId = 0;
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
    onStart: () => (showPanel = false),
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
    isBlocked: () =>
      !current || contentLoading || showToc || showPanel || showBookmarks || showSearch || showJump,
    panelsOpen: () => showToc || showPanel || showBookmarks || showSearch || showJump,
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
      else if (showSearch) showSearch = false;
      else if (showBookmarks) showBookmarks = false;
      else if (showJump) showJump = false;
      else if (showPanel) showPanel = false;
      else if (showToc) showToc = false;
    },
  });

  // 面板/弹窗打开、自动滚动时保持控制栏；其余时间按阅读节奏自动隐藏。
  $: panelsOpen =
    showToc || showPanel || showBookmarks || showSearch || showJump || showExport || showEditor;
  $: if (panelsOpen || !controlsVisible || autoOn) {
    clearTimeout(chromeTimer);
    chromeTimer = null;
  } else {
    scheduleChromeHide();
  }

  function scheduleChromeHide() {
    clearTimeout(chromeTimer);
    chromeTimer = setTimeout(() => {
      chromeTimer = null;
      if (!controlsVisible || panelsOpen || autoOn) return;
      if (window.getSelection && String(window.getSelection()).trim()) {
        scheduleChromeHide();
        return;
      }
      void setControlsVisible(false);
    }, CHROME_HIDE_MS);
  }

  function noteChromeActivity() {
    if (controlsVisible && !panelsOpen && !autoOn) scheduleChromeHide();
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
    cancelTurnQueue();
    clearTimeout(paginateTimer);
    clearTimeout(resizeTimer);
    toastCtl.clear();
    clearTimeout(chromeTimer);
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
      if (['light', 'dark', 'sepia', 'eink'].includes(s.theme)) theme = s.theme;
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
      chapters = (toc || []).slice().sort((x, y) => x.index - y.index);
      if (!chapters.length) {
        tocError = '目录为空：书源可能未返回章节，或目录规则失效。';
        return;
      }
      let prog = await progP;
      if (!prog || (prog.chapter_index === 0 && prog.position === 0)) {
        prog = progress.readLocal() || prog || { chapter_index: 0, position: 0 };
      }
      // position 约定为 0..1 的章内比例；若来自其他客户端的字符偏移则从章首开始
      const ratio = prog.position > 0 && prog.position <= 1 ? prog.position : 0;
      const start = clampPos(prog.chapter_index || 0, chapters.length);
      // 先渲染阅读容器，再加载正文：分页模式必须先有容器宽度/高度才能测量列数
      tocLoading = false;
      await tick();
      await openChapter(start, { ratio, initial: true });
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
  function parasFor(data, pos, mode, list) {
    if (!data) return [];
    const base = data.url || (list[pos] && list[pos].url) || '';
    const raw = Array.isArray(data.blocks)
      ? blocksToParas(data.blocks, base)
      : data.content
        ? htmlToParas(data.content, base)
        : [];
    return raw.map((p) => {
      if (p.type === 'text' || p.type === 'heading' || p.type === 'li') {
        return { ...p, text: convertZh(p.text, mode) };
      }
      if (p.type === 'table') {
        return {
          ...p,
          caption: p.caption ? convertZh(p.caption, mode) : '',
          rows: p.rows.map((row) => ({
            ...row,
            cells: row.cells.map((cell) => ({ ...cell, text: convertZh(cell.text, mode) })),
          })),
        };
      }
      if (p.type === 'math') {
        return { ...p, text: convertZh(p.text || '', mode) };
      }
      return p;
    });
  }

  function titleFor(data, pos, mode, meta, list) {
    return convertZh(
      (data && data.title) ||
        (list[pos] && list[pos].title) ||
        (meta && meta.name) ||
        book.name ||
        '',
      mode
    );
  }

  // 每章开头固定插入元信息与章节标题；它们也参与分页，但 paraIndex=-1，
  // 不会被书签/搜索/跳转误认成正文段落。
  function buildBlocks(data, pos, paras, meta, mode, chapterList) {
    if (!data) return [];
    const out = [
      {
        type: 'meta',
        paraIndex: -1,
        author: (meta && meta.author) || '',
        origin: (meta && meta.origin_name) || '',
        chapter: pos + 1,
        total: chapterList.length,
        stale: !!data.stale,
      },
    ];
    const title = titleFor(data, pos, mode, meta, chapterList);
    if (title) out.push({ type: 'title', paraIndex: -1, text: title });
    for (let i = 0; i < paras.length; i += 1) out.push({ ...paras[i], paraIndex: i });
    return out;
  }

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
  $: displayTitle = titleFor(current, currentPos, zhMode, info, chapters);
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
  $: pageBlocks = buildBlocks(current, currentPos, paras, info, zhMode, chapters);
  // 滚动模式没有分页：整章就是一页连续流。图片尺寸/繁简切换后要同步刷新，
  // 否则 pages[0] 会停留在旧文本上。加载中/加载失败时保持空页，让加载态和
  // 错误态优先显示，而不是只渲染一个章节标题。
  $: if (!isPaged && !contentLoading && !contentError) {
    pages = pageBlocks.length ? [{ fragments: pageBlocks }] : [];
  }
  $: pendingParas = pendingData ? parasFor(pendingData, pendingPos, zhMode, chapters) : [];
  $: pendingBlocks = pendingData
    ? buildBlocks(pendingData, pendingPos, pendingParas, info, zhMode, chapters)
    : [];
  $: layoutSig = `${viewW}|${viewH}|${effFont}|${effLine}|${fontFamily}|${effSpread}|${zhMode}|${width}|${readMode}|${chapters.length}|${info?.name || ''}|${info?.author || ''}|${info?.origin_name || ''}`;
  $: imgSig = Object.values($imgState)
    .map((r) => `${r.status}:${r.width || 0}x${r.height || 0}`)
    .join('|');
  $: if (imgSig !== lastImgSig) {
    lastImgSig = imgSig;
    if (current && isPaged) schedulePaginate();
  }
  function measureViewport() {
    if (!scrollEl) return;
    viewW = scrollEl.clientWidth || viewW;
    viewH = scrollEl.clientHeight || viewH;
  }

  function pageContentHeight() {
    return Math.max(1, viewH - 36);
  }

  // 重新测量当前章并生成 pages[]。滚动模式只生成一整页连续流。
  async function paginateNow() {
    const seq = ++paginateSeq;
    if (!isPaged) {
      pages = pageBlocks.length ? [{ fragments: pageBlocks }] : [];
      pageCount = 1;
      return pages;
    }
    await tick();
    if (seq !== paginateSeq) return pages;
    if (!probe || !viewW || !viewH) return pages;
    const metrics = probe.measure();
    const packed = packPages({ metrics, pageHeight: pageContentHeight() });
    if (seq !== paginateSeq) return pages;
    pages = packed;
    pageCount = Math.max(1, Math.ceil(packed.length / pagesPerView));
    pageIndex = clamp(pageIndex, 0, pageCount - 1);
    return pages;
  }

  // 跨章预排版：把目标章渲染进第二份隐藏测量层，拿到 pages 后再启动动画。
  // 测量期间图片可能刚好解码完成（imgSig 变化、占位高度失效），此时要等
  // 测量层按真实尺寸重绘后再量一次；否则动画会拿占位高度分出的页去翻。
  async function paginateData(data, pos) {
    pendingData = data;
    pendingPos = pos;
    try {
      let sig = imgSig;
      for (let attempt = 0; attempt < 4; attempt += 1) {
        await tick();
        if (!pendingProbe || !viewW || !viewH) return null;
        const metrics = pendingProbe.measure();
        if (sig !== imgSig) {
          sig = imgSig;
          continue;
        }
        const packed = packPages({ metrics, pageHeight: pageContentHeight() });
        return {
          pages: packed,
          pageCount: Math.max(1, Math.ceil(packed.length / pagesPerView)),
        };
      }
      // 图片持续变化：用最后一轮测量结果兜底，至少不会卡住翻页。
      const metrics = pendingProbe ? pendingProbe.measure() : [];
      const packed = packPages({ metrics, pageHeight: pageContentHeight() });
      return {
        pages: packed,
        pageCount: Math.max(1, Math.ceil(packed.length / pagesPerView)),
      };
    } finally {
      pendingData = null;
      pendingPos = -1;
    }
  }

  // 重排锚点：记录「当前视口左上角所在的段落」，而不是一个 0..1 的比例。
  // 比例在分页下会随每页行数漂移（同样的比例落到的页会变），段落锚点更稳。
  // 如果视口顶部落在某段的续段上（段首在上一页/上方），就返回 -1 交给比例兜底，
  // 否则 pageForPara/querySelector 会把位置拉回段首，造成重排后向上跳一页。
  function captureAnchorPara() {
    if (!scrollEl) return -1;
    if (isPaged) {
      if (!pages.length) return -1;
      const start = pageIndex * pagesPerView;
      for (let p = start; p < Math.min(pages.length, start + pagesPerView); p += 1) {
        const f = pages[p].fragments.find((x) => x.paraIndex >= 0);
        if (f) return f.first === false ? -1 : f.paraIndex;
      }
      return -1;
    }
    const host = scrollEl.getBoundingClientRect();
    const nodes = scrollEl.querySelectorAll('[data-para]');
    for (const el of nodes) {
      const r = el.getBoundingClientRect();
      if (r.bottom - host.top > 2) {
        // 段首在视口上方：按段落定位会跳回段首，改用比例。
        if (r.top - host.top < -2) return -1;
        return Number(el.dataset.para);
      }
    }
    return -1;
  }

  function applyPageScroll() {
    if (!scrollEl || !isPaged) return;
    suppressScroll = true;
    scrollEl.scrollLeft = pageIndex * Math.max(1, viewW);
    setTimeout(() => {
      suppressScroll = false;
    }, 0);
  }

  async function restoreAnchorPage(anchor, ratio) {
    if (isPaged) {
      // 页带宽度/页数可能刚变：等新 pages 挂到 DOM 后再设 scrollLeft，
      // 否则会把页码设到旧页带的范围内（重排/模式切换后跳回第一页）。
      await tick();
      if (anchor >= 0) {
        const p = pageForPara(pages, anchor);
        if (p >= 0) {
          pageIndex = clamp(Math.floor(p / pagesPerView), 0, pageCount - 1);
          applyPageScroll();
          return true;
        }
      }
      progress.applyRatio(ratio);
      return false;
    }
    await tick();
    if (!scrollEl) return false;
    if (anchor >= 0) {
      const el = scrollEl.querySelector(`[data-para="${anchor}"]`);
      if (el) {
        suppressScroll = true;
        const host = scrollEl.getBoundingClientRect();
        const top = el.getBoundingClientRect().top - host.top + scrollEl.scrollTop;
        scrollEl.scrollTop = Math.max(0, top - 6);
        setTimeout(() => {
          suppressScroll = false;
        }, 0);
        return true;
      }
    }
    progress.applyRatio(ratio);
    return false;
  }

  // 真实视口/字号变化后的重排：先抓段落锚点，重排后用锚点定位。
  async function reflowKeepingPlace(mutate) {
    if (!scrollEl) return;
    const anchor = captureAnchorPara();
    const keep = progress.currentRatio();
    cancelTurnQueue();
    if (mutate) mutate();
    await tick();
    measureViewport();
    await paginateNow();
    await restoreAnchorPage(anchor, keep);
    progress.recordRatio(progress.currentRatio());
  }

  function schedulePaginate() {
    clearTimeout(paginateTimer);
    paginateTimer = setTimeout(async () => {
      if (!current || !isPaged || !viewW || !viewH) return;
      // 翻页动画进行中不要替换底层页带：等 pump 提交后再按最新图片尺寸重排。
      if (turning) {
        paginatePending = true;
        return;
      }
      const anchor = captureAnchorPara();
      const keep = progress.currentRatio();
      await paginateNow();
      await restoreAnchorPage(anchor, keep);
    }, 60);
  }

  $: if (layoutSig !== lastLayoutSig) {
    lastLayoutSig = layoutSig;
    chapterCache.clear();
    if (current && isPaged && viewW > 0 && viewH > 0) schedulePaginate();
  }

  // 后端 /api/book/content 会三级回填 book_url；但若仍返回 400 missing_book_url，
  // 用本地 book_id（书架 book_id / info.book_url）重试一次，重试也失败才提示。
  function isMissingBookUrl(e) {
    return !!(e && e.status === 400 && e.data && e.data.error === 'missing_book_url');
  }

  async function fetchContent(chapterUrl, bookUrl, title) {
    try {
      return await api.content(book.sourceId, chapterUrl, bookUrl, title, false);
    } catch (e) {
      if (!isMissingBookUrl(e)) throw e;
      const localId = book.bookUrl || (info && info.book_url) || '';
      if (!localId || localId === bookUrl) throw e;
      return api.content(book.sourceId, chapterUrl, localId, title, false);
    }
  }

  async function openChapter(pos, opts = {}) {
    if (!isReadable(pos, chapters)) {
      if (pos < 0) return;
      // 点到分卷标题：自动进入它后面的第一段正文
      let i = pos;
      while (i < chapters.length && chapters[i].is_volume) i += 1;
      if (i >= chapters.length) return;
      pos = i;
    }
    if (!opts.initial) stats.flush();
    cancelTurnQueue();
    // 手动跳章/重试可能对应正文已被编辑：清掉跨章预排版缓存，避免回翻时
    // 继续用旧正文/旧分页。
    chapterCache.clear();
    const myReq = ++reqId;
    currentPos = pos;
    pages = [];
    pageIndex = 0;
    // 先渲染标题与加载态，正文接口返回后再填充：慢源（1–5s）下不再是整页空白。
    current = {
      title: chapters[pos].title,
      url: chapters[pos].url,
      content: '',
      content_type: 'text',
      images: [],
    };
    contentLoading = true;
    contentError = '';
    showToc = false;
    suppressScroll = true;
    restored = false;
    // book_url 三级回填（缓存 → 请求参数 → library_chapters 反查）由后端负责，
    // 本地没地址也照发，不硬停；后端仍判 missing_book_url 时才用本地地址重试一次。
    const contentBookUrl = book.bookUrl || (info && info.book_url) || '';
    try {
      const data = await fetchContent(
        chapters[pos].url,
        contentBookUrl,
        (info && info.name) || book.name || chapters[pos].title || ''
      );
      if (myReq !== reqId) return;
      current = data;
      stats.addChapter(pos, plainChars(data && data.content));
      await tick();
      measureViewport();
      await paginateNow();
      if (myReq !== reqId) return;
      const ratio = clamp01(opts.ratio || 0);
      const hasPara = opts.para != null && opts.para >= 0;
      if (isPaged) {
        // 分页模式先在数据层定好页码，等页带挂载后再同步 scrollLeft，
        // 否则加载态下没有页带，scrollLeft 会被忽略，首帧会停在第一页。
        if (hasPara) {
          const p = pageForPara(pages, opts.para);
          if (p >= 0) pageIndex = clamp(Math.floor(p / pagesPerView), 0, pageCount - 1);
          else progress.applyRatio(ratio);
        } else {
          progress.applyRatio(ratio);
        }
        contentLoading = false;
        restored = true;
        await tick();
        applyPageScroll();
      } else {
        // 滚动模式必须等正文 DOM 挂载后才能按 scrollTop 定位。
        contentLoading = false;
        restored = true;
        await tick();
        if (hasPara) await jumpToParagraph(opts.para);
        else progress.applyRatio(ratio);
      }
      if (!opts.initial) progress.saveNow(progress.currentRatio());
      suppressScroll = false;
    } catch (e) {
      if (myReq !== reqId) return;
      pages = [];
      contentError = describeFailure(e, '加载正文');
      contentLoading = false;
      suppressScroll = false;
    }
  }

  function retryChapter() {
    if (currentPos >= 0) openChapter(currentPos, { ratio: progress.currentRatio() });
  }

  function chooseChapter(pos) {
    if (pos === currentPos) {
      showToc = false;
      return;
    }
    openChapter(pos, { ratio: 0 });
  }

  function toggleToc() {
    if (!showToc) {
      showPanel = false;
      showBookmarks = false;
      showSearch = false;
      showJump = false;
    }
    showToc = !showToc;
  }

  // ---- 跳转定位：章节 + 章内比例/页码 + 段落 ----
  function openJump() {
    if (currentPos < 0) return;
    showPanel = false;
    showToc = false;
    showBookmarks = false;
    showSearch = false;
    showJump = true;
  }

  async function gotoJump({ idx, ratio, para }) {
    if (idx !== currentPos) {
      await openChapter(idx, { ratio, para: para > 0 ? para - 1 : undefined });
      return;
    }
    if (para > 0) {
      await jumpToParagraph(para - 1);
      return;
    }
    cancelTurnQueue();
    progress.applyRatio(ratio);
    progress.saveNow(ratio);
  }

  async function jumpToParagraph(i) {
    await tick();
    if (!current || i >= paras.length) {
      showToast(`本章只有 ${paras.length} 段`);
      return;
    }
    if (isPaged) {
      cancelTurnQueue();
      const p = pageForPara(pages, i);
      if (p < 0) return;
      pageIndex = clamp(Math.floor(p / pagesPerView), 0, pageCount - 1);
      applyPageScroll();
      progress.saveNow(progress.currentRatio());
      return;
    }
    if (!scrollEl) return;
    const el = scrollEl.querySelector(`[data-para="${i}"]`);
    if (!el) return;
    suppressScroll = true;
    const host = scrollEl.getBoundingClientRect();
    const top = el.getBoundingClientRect().top - host.top + scrollEl.scrollTop;
    scrollEl.scrollTop = Math.max(0, top - 6);
    setTimeout(() => {
      suppressScroll = false;
      progress.saveNow(progress.currentRatio());
    }, 60);
  }

  // ---- 书签：位置沿用阅读进度同一套 0..1 章内比例 ----
  function togglePanel() {
    if (!showPanel) {
      showToc = false;
      showBookmarks = false;
      showSearch = false;
      showJump = false;
    }
    showPanel = !showPanel;
  }

  function toggleBookmarks() {
    showSearch = false;
    showPanel = false;
    showToc = false;
    showJump = false;
    showBookmarks = !showBookmarks;
  }

  async function gotoBookmark(bm) {
    const idx = clamp(Number(bm.chapter_index) || 0, 0, Math.max(0, chapters.length - 1));
    const ratio = clamp01(bm.position);
    showBookmarks = false;
    if (idx === currentPos && current) {
      // 同章直接复用已有比例定位，不重新请求正文
      cancelTurnQueue();
      progress.applyRatio(ratio);
      progress.saveNow(ratio);
      showToast('已跳到书签位置');
      return;
    }
    await openChapter(idx, { ratio });
  }

  // ---- 书内搜索：后端只检索已缓存正文，complete=false 要如实提示 ----
  function toggleBookSearch() {
    showBookmarks = false;
    showPanel = false;
    showToc = false;
    showJump = false;
    showSearch = !showSearch;
  }

  async function gotoSearchHit(hit) {
    const idx = clamp(Number(hit.chapter_index) || 0, 0, Math.max(0, chapters.length - 1));
    const q = String(hit.query || '').trim().toLowerCase();
    showSearch = false;
    await openChapter(idx, { ratio: 0 });
    // 复用段落定位：找到第一个含关键词的段落再滚过去
    if (!q) return;
    const p = paras.findIndex(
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

  // ---- 模式切换：保持当前阅读锚点 ----
  async function changeMode(m, persist = true) {
    if (!MODES.includes(m) || m === readMode) return;
    const anchor = captureAnchorPara();
    const keep = restored ? progress.currentRatio() : 0;
    auto.stop();
    cancelTurnQueue();
    readMode = m;
    localStorage.setItem('oread_read_mode', m);
    if (persist) queueSettingsSave();
    await tick();
    measureViewport();
    await paginateNow();
    await restoreAnchorPage(anchor, keep);
    progress.recordRatio(progress.currentRatio());
  }

  // ---- 页模型驱动的翻页：动画只消费 pages[]，不再克隆整章 DOM ----

  // 取消当前动画与排队中的翻页。重排、跳章、模式切换都走这里，
  // 保证不会留下半截动画或旧目标。
  function cancelTurnQueue() {
    navGen += 1;
    navPending = 0;
    navBurst = 0;
    clearTimeout(navBurstTimer);
    navBurstTimer = null;
    paginatePending = false;
    clearTimeout(turnFallback);
    turnFallback = null;
    if (turnResolve) {
      const resolve = turnResolve;
      turnResolve = null;
      resolve(false);
    }
    turn = null;
  }

  function onTurnEnd(e) {
    if (!turn || (e.detail && e.detail.id !== turn.id)) return;
    if (turnResolve) {
      const resolve = turnResolve;
      turnResolve = null;
      resolve(true);
    }
  }

  function prefersReducedMotion() {
    return (
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    );
  }

  // 记录一次用户翻页输入。700ms 内没有新输入就回到单翻节奏。
  // 如果当前动画还在播，顺便把它也加速：CSS 动画改 duration 不会重播，
  // 只会按新时长重新计算进度，表现为“页面突然翻快了一点”，不会倒退。
  function noteNavInput() {
    if (!isFade) return;
    const now = typeof performance !== 'undefined' ? performance.now() : Date.now();
    if (now - navBurstAt > 520) navBurst = 0;
    navBurst = Math.min(12, navBurst + 1);
    navBurstAt = now;
    clearTimeout(navBurstTimer);
    navBurstTimer = setTimeout(() => {
      navBurst = 0;
      navBurstTimer = null;
    }, 700);
    if (turn && turn.run) {
      const next = turnDuration(navPending, navBurst, prefersReducedMotion());
      if (next < turn.duration) turn = { ...turn, duration: next };
    }
  }

  // 等两帧：第一帧让翻页层真正画到屏幕上，第二帧确认这一帧已经提交。
  // 可见页面只等真实 rAF；标签页不可见（rAF 被暂停）时直接放行。
  function nextPaint() {
    return new Promise((resolve) => {
      let done = false;
      const onVisibility = () => {
        if (typeof document !== 'undefined' && document.visibilityState === 'hidden') finish();
      };
      const cleanup = () => {
        if (typeof document !== 'undefined') {
          document.removeEventListener('visibilitychange', onVisibility);
        }
      };
      const finish = () => {
        if (done) return;
        done = true;
        cleanup();
        resolve();
      };
      if (typeof requestAnimationFrame !== 'function') {
        setTimeout(finish, 0);
        return;
      }
      if (typeof document !== 'undefined') {
        document.addEventListener('visibilitychange', onVisibility);
        if (document.visibilityState === 'hidden') {
          finish();
          return;
        }
      }
      requestAnimationFrame(() => requestAnimationFrame(finish));
    });
  }

  // 跨章预排版：优先用缓存；缓存键带上排版签名，字号/页宽变化后自动失效。
  // 图片尺寸会影响页高，缓存里记下当时的 imgSig；图片加载完成后再用缓存的
  // 正文重新排版，避免把「占位图高度」算出来的旧分页直接拿去翻页。
  async function loadChapterPages(pos) {
    const key = `${pos}|${layoutSig}`;
    const cached = chapterCache.get(key);
    if (cached) {
      if (cached.imgSig === imgSig) return cached;
      // 尺寸变了：先把缓存章节的图片重新排上队，再用真实尺寸重排。
      imageLoader.queue(
        parasFor(cached.data, pos, zhMode, chapters).filter((p) => p.type === 'image'),
        chapters[pos].url
      );
      const reloaded = await paginateData(cached.data, pos);
      if (!reloaded) return null;
      const result = {
        data: cached.data,
        pages: reloaded.pages,
        pageCount: reloaded.pageCount,
        imgSig,
      };
      chapterCache.set(key, result);
      return result;
    }
    stats.flush();
    const contentBookUrl = book.bookUrl || (info && info.book_url) || '';
    try {
      const data = await fetchContent(
        chapters[pos].url,
        contentBookUrl,
        (info && info.name) || book.name || chapters[pos].title || ''
      );
      // 翻页动画会用到目标章：先触发图片加载，避免整页停在占位图。
      imageLoader.queue(
        parasFor(data, pos, zhMode, chapters).filter((p) => p.type === 'image'),
        chapters[pos].url
      );
      const loaded = await paginateData(data, pos);
      if (!loaded) return null;
      const result = { data, pages: loaded.pages, pageCount: loaded.pageCount, imgSig };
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

  // 提交目标页：先把底层页带滚到目标页，确认绘制后再移除翻页层。
  // 动画期间底层一直停在 committed 页，所以即使翻页层晚一帧，也只会看到旧页。
  async function commitTurn(target, id) {
    const cross = target.chapterIndex !== currentPos;
    if (cross) {
      currentPos = target.chapterIndex;
      current = target.data;
      contentLoading = false;
      contentError = '';
      restored = true;
      stats.addChapter(target.chapterIndex, plainChars(target.data && target.data.content));
    }
    pages = target.pages;
    pageCount = target.pageCount;
    pageIndex = clamp(target.pageIndex, 0, Math.max(0, target.pageCount - 1));
    await tick();
    if (scrollEl) {
      suppressScroll = true;
      scrollEl.scrollLeft = pageIndex * Math.max(1, viewW);
    }
    if (isFade) await nextPaint();
    if (!id || (turn && turn.id === id)) turn = null;
    suppressScroll = false;
    const ratio = pageCount > 1 ? pageIndex / (pageCount - 1) : 0;
    progress.recordRatio(ratio);
    if (cross) progress.saveNow(ratio);
  }

  // 一轮翻页动画。非仿真模式直接提交，不创建翻页层。
  async function animateTurn(target, dir, duration = 620) {
    if (!isFade) {
      await commitTurn(target, 0);
      return true;
    }
    const id = ++turnSeq;
    turn = {
      id,
      run: false,
      dir,
      spread: effSpread,
      oldIndex: pageIndex,
      oldPages: pages,
      newIndex: target.pageIndex,
      newPages: target.pages,
      pageW,
      duration,
    };
    await tick();
    await nextPaint();
    if (!turn || turn.id !== id) return false;
    // 先把 resolve 挂好再启动动画：prefers-reduced-motion 下动画只有 1ms，
    // 可能在 tick 之前就结束；晚挂 resolve 会让这次翻页白等 2.5s 兜底。
    let settle = null;
    const ended = new Promise((resolve) => {
      settle = resolve;
      turnResolve = resolve;
    });
    turn = { ...turn, run: true };
    await tick();
    clearTimeout(turnFallback);
    turnFallback = setTimeout(() => settle(false), 2500);
    const done = await ended;
    clearTimeout(turnFallback);
    turnFallback = null;
    turnResolve = null;
    if (!done && (!turn || turn.id !== id)) return false;
    await commitTurn(target, id);
    return true;
  }

  // 快速连翻：pending 是相对 committed 的页数，动画结束后继续消费。
  // 每一轮动画的旧页都来自 committed，不会拿“还没显示过的页”当动画起点。
  // 连按时一次动画可以跨多页（turnStep），把积压快速消费掉。
  async function pump() {
    if (turning || navPending === 0) return;
    turning = true;
    const gen = navGen;
    try {
      while (navPending !== 0) {
        if (gen !== navGen) break;
        if (!current || contentLoading || !isPaged) break;
        const backlog = navPending;
        const dir = Math.sign(backlog);
        // 本章内先合并连翻；到章边界后只跨一页，进入下一章再继续合并。
        const room = dir > 0 ? pageCount - 1 - pageIndex : pageIndex;
        const want = Math.min(Math.abs(backlog), turnStep(backlog), Math.max(0, room));
        let target = null;
        let consumed = 0;
        if (want > 0) {
          target = {
            chapterIndex: currentPos,
            pageIndex: pageIndex + dir * want,
            pages,
            pageCount,
            data: current,
          };
          consumed = dir * want;
        } else {
          const pos = dir > 0 ? nextPos : prevPos;
          if (pos < 0) {
            showToast(dir > 0 ? '已经是最后一页' : '已经是第一页');
            navPending = 0;
            break;
          }
          const loaded = await loadChapterPages(pos);
          // 等网络期间用户可能已跳章/重排：旧目标必须丢弃。
          if (gen !== navGen) break;
          // 等网络期间用户可能又按了反方向：让下一轮 pump 重新判断。
          if (!navPending || Math.sign(navPending) !== dir) break;
          if (!loaded) {
            navPending = 0;
            break;
          }
          target = {
            chapterIndex: pos,
            pageIndex: dir > 0 ? 0 : Math.max(0, loaded.pageCount - 1),
            pages: loaded.pages,
            pageCount: loaded.pageCount,
            data: loaded.data,
          };
          consumed = dir;
        }
        const duration = turnDuration(navPending, navBurst, prefersReducedMotion());
        const ok = await animateTurn(target, dir, duration);
        if (gen !== navGen) break;
        if (!ok) {
          navPending = 0;
          break;
        }
        navPending -= consumed;
      }
    } finally {
      turning = false;
      if (paginatePending) {
        paginatePending = false;
        schedulePaginate();
      }
      if (navPending !== 0 && current && !contentLoading) void pump();
    }
  }

  // 绝对页跳转（自动翻页、页码按钮）。相邻页在仿真模式下走动画，
  // 远距离跳转直接定位，避免一次播放多轮动画。
  async function setPage(idx, smooth = true) {
    if (!isPaged || !scrollEl || contentLoading) return;
    const target = clamp(idx, 0, pageCount - 1);
    if (target === pageIndex) return;
    if (isFade) {
      if (target === pageIndex + 1) {
        navPending += 1;
        void pump();
        return;
      }
      if (target === pageIndex - 1) {
        navPending -= 1;
        void pump();
        return;
      }
      cancelTurnQueue();
      pageIndex = target;
      applyPageScroll();
      progress.recordRatio(pageCount > 1 ? target / (pageCount - 1) : 0);
      return;
    }
    pageIndex = target;
    scrollEl.scrollTo({
      left: target * Math.max(1, viewW),
      behavior: smooth ? 'smooth' : 'auto',
    });
    progress.recordRatio(pageCount > 1 ? target / (pageCount - 1) : 0);
    progress.cancelSnap();
  }

  function prevPage() {
    if (autoOn) auto.stop();
    if (!scrollEl || contentLoading) return;
    if (isPaged) {
      if (pageIndex > 0 || prevPos >= 0) {
        navPending -= 1;
        noteNavInput();
        void pump();
      } else {
        showToast('已经是第一页');
      }
      return;
    }
    if (scrollEl.scrollTop <= 2) {
      if (prevPos >= 0) openChapter(prevPos, { ratio: 0.999 });
      else showToast('已经是第一页');
      return;
    }
    scrollEl.scrollBy({ top: -Math.max(120, scrollEl.clientHeight * 0.9), behavior: 'smooth' });
  }

  function nextPage() {
    if (autoOn) auto.stop();
    if (!scrollEl || contentLoading) return;
    if (isPaged) {
      if (pageIndex < pageCount - 1 || nextPos >= 0) {
        navPending += 1;
        noteNavInput();
        void pump();
      } else {
        showToast('已经是最后一页');
      }
      return;
    }
    const max = scrollEl.scrollHeight - scrollEl.clientHeight;
    if (scrollEl.scrollTop >= max - 2) {
      if (nextPos >= 0) openChapter(nextPos, { ratio: 0 });
      else showToast('已经是最后一页');
      return;
    }
    scrollEl.scrollBy({ top: Math.max(120, scrollEl.clientHeight * 0.9), behavior: 'smooth' });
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
    applyStyle(() => (theme = t));
    // 与设置页共用全局主题（html[data-theme]）并持久化到账号设置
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
    cancelTurnQueue();
    applyStyle(() => (spreadMode = m));
    localStorage.setItem('oread_spread', m);
  }
  function setZh(m) {
    zhMode = m;
    localStorage.setItem('oread_zh_mode', m);
  }
  function setBrightness(v) {
    brightness = clamp(Number(v), 0, 100);
    localStorage.setItem('oread_brightness', String(brightness));
  }
  function setAutoSpeed(v) {
    autoSpeed = clamp(Number(v), 1, 10);
    localStorage.setItem('oread_auto_speed', String(autoSpeed));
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
          theme,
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
    on:turnend={onTurnEnd}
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
    on:close={() => (showToc = false)}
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
    on:close={() => (showPanel = false)}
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
      showPanel = false;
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
    on:close={() => (showBookmarks = false)}
    on:goto={(e) => gotoBookmark(e.detail)}
    on:toast={(e) => showToast(e.detail)}
  />

  <ReaderSearch
    bookUrl={book.bookUrl}
    show={showSearch}
    on:close={() => (showSearch = false)}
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
    on:close={() => (showJump = false)}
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
