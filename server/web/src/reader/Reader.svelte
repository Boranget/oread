<script>
  import { createEventDispatcher, onMount, onDestroy, tick } from 'svelte';
  import { api, describeFailure, getRole } from '../lib/api.js';
  import ExportDialog from '../lib/ExportDialog.svelte';
  import BookEditor from '../lib/BookEditor.svelte';
  import ReaderBookmarks from './ReaderBookmarks.svelte';
  import ReaderContent from './ReaderContent.svelte';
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
  import { createGestures } from './readerGestures.js';
  import { clamp, clamp01, clampPos, isReadable, num, sibling } from './readerMath.js';
  import { applyTheme } from '../lib/theme.js';
  import {
    FONT_STACKS,
    WIDTH_OPTIONS,
    fontServerValue,
    readLocalLayout,
    syncLayoutSettings,
    widthCss,
    widthPxFromId,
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
    load: (src) =>
      api.comicImage(book.sourceId || '', src, (current && current.url) || '', book.bookUrl || ''),
  });
  const imgState = imageLoader.state;

  let showToc = false;
  let showPanel = false;
  let showExport = false;
  let showEditor = false;
  let editorSaved = false;
  let controlsVisible = true;
  let toast = '';
  // 沉浸阅读：控制栏在无操作后自动隐藏，鼠标移到顶部/底部或点击中间区域再唤出。
  const CHROME_HIDE_MS = 4000;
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

  // 分页 / 仿真翻页
  let viewW = 0;
  let viewH = 0;
  // 窗口宽度用于判断是否跨页：viewW 会被桌面 780px 栏宽限制，不能用来判断宽屏。
  let winW = typeof window !== 'undefined' ? window.innerWidth : 0;
  let pageCount = 1;
  let pageIndex = 0;
  // 宽屏跨页：auto 在 >=1080px 时自动双页，on 强制双页，off 始终单页。
  let spreadMode = ['auto', 'on', 'off'].includes(localStorage.getItem('oread_spread'))
    ? localStorage.getItem('oread_spread')
    : 'auto';
  let turn = null;
  // 每次翻页递增，让 ReaderContent 用 key 重建翻页层：
  // 连续快翻时复用同一个 DOM 不会重新触发 CSS animation，动画会被跳过。
  let turnSeq = 0;
  // 跨章翻页要等新正文加载完，期间禁止再次触发。
  let chapterTurning = false;

  let scrollEl = null;

  let turnTimer = null;
  let resizeTimer = null;
  let toastTimer = null;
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
    setPageCount: (n) => (pageCount = n),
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
    clearTurn();
    clearTimeout(resizeTimer);
    clearTimeout(toastTimer);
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
  // 后端优先返回语义块；旧服务端/缓存没有 blocks 时退回 HTML 解析。
  $: paras = current
    ? Array.isArray(current.blocks)
      ? blocksToParas(
          current.blocks,
          current.url || (chapters[currentPos] && chapters[currentPos].url) || ''
        )
      : current.content
        ? htmlToParas(
            current.content,
            current.url || (chapters[currentPos] && chapters[currentPos].url) || ''
          )
        : []
    : [];
  $: imageParas = paras.filter((p) => p.type === 'image');
  $: if (current && imageParas.length) imageLoader.queue(imageParas);
  // 阅读模式由用户在阅读器内选择；墨水屏主题只改配色，不改布局与模式
  $: isPaged = readMode !== 'scroll';
  $: isFade = readMode === 'fade';
  // 窄屏不跨页；auto 在宽屏自动开启，用户也可以强制开/关。
  $: effSpread =
    isPaged &&
    winW >= 760 &&
    (spreadMode === 'on' || (spreadMode === 'auto' && winW >= 1080));
  $: pagedColW = effSpread ? Math.max(1, Math.floor(viewW / 2)) : viewW;
  $: effFont = font;
  $: effLine = lineHeight;
  $: displayTitle = convertZh(current?.title || chapters[currentPos]?.title || (info && info.name) || book.name || '', zhMode);
  $: displayParas = paras.map((p) => {
    if (p.type === 'text' || p.type === 'heading' || p.type === 'li') {
      return { ...p, text: convertZh(p.text, zhMode) };
    }
    if (p.type === 'table') {
      return {
        ...p,
        caption: p.caption ? convertZh(p.caption, zhMode) : '',
        rows: p.rows.map((row) => ({
          ...row,
          cells: row.cells.map((cell) => ({ ...cell, text: convertZh(cell.text, zhMode) })),
        })),
      };
    }
    if (p.type === 'math') {
      return { ...p, text: convertZh(p.text || '', zhMode) };
    }
    return p;
  });
  // 空正文不再渲染成“只有标题的空白页”：给出明确原因与可操作入口（重试/下一章/目录）。
  $: chapterEmpty = !!current && !contentError && !contentLoading && displayParas.length === 0 && isEmptyChapter(current);
  $: emptyIsVolume = chapterEmpty && isVolumeTitle(displayTitle);
  $: emptyTitle = emptyIsVolume ? '这是分卷标题' : '本章内容为空';
  $: emptyHint = emptyIsVolume
    ? '该目录项只用于分卷分组，没有正文。请跳到下一章，或从目录选择正文。'
    : current?.placeholder_suspected
      ? '源站返回的是付费/占位内容，没有解析到正文。可以重试本章，或联系管理员重新导入这本书。'
      : '可能是书源规则失效、源站返回占位页，或上一次抓取失败。可以重试本章，或先阅读其他章节。';
  $: dimOpacity = ((100 - brightness) / 100) * 0.82;
  $: contentStyle = isPaged && viewW > 0 && viewH > 0
    ? `width:${viewW}px;height:${viewH}px;max-width:none;margin:0;padding:18px 0 calc(18px + env(safe-area-inset-bottom)) 0;column-width:${pagedColW}px;column-gap:0;column-fill:auto;font-size:${effFont}px;line-height:${effLine};font-family:${FONT_STACKS[fontFamily]}`
    : `max-width:${widthCss(width)};font-size:${effFont}px;line-height:${effLine};font-family:${FONT_STACKS[fontFamily]}`;
  async function measurePages() {
    await tick();
    if (!scrollEl) return;
    viewW = scrollEl.clientWidth || viewW;
    viewH = scrollEl.clientHeight || viewH;
    await tick();
    if (isPaged) {
      const w = Math.max(1, viewW);
      // 跨页时最后一屏可能只剩一栏，用 ceil 保留它；减 1px 吸收列宽取整误差。
      pageCount = Math.max(1, Math.ceil((scrollEl.scrollWidth - 1) / w));
      pageIndex = clamp(Math.round(scrollEl.scrollLeft / w), 0, pageCount - 1);
    } else {
      pageCount = 1;
      pageIndex = 0;
    }
  }

  // 重排锚点：记录「当前视口左上角所在的段落」，而不是一个 0..1 的比例。
  // 比例在分页下会随每页行数漂移（同样的比例落在不同的句子），
  // 段落锚点能保证全屏/缩放/换字号后仍从同一句话继续读。
  function captureAnchor() {
    if (!scrollEl) return null;
    const host = scrollEl.getBoundingClientRect();
    const nodes = scrollEl.querySelectorAll('[data-para]');
    if (!nodes.length) return null;
    if (isPaged) {
      const w = Math.max(1, viewW);
      const pageLeft = scrollEl.scrollLeft;
      const pageRight = pageLeft + w;
      let best = null;
      for (const el of nodes) {
        const r = el.getBoundingClientRect();
        const left = r.left - host.left + pageLeft;
        // 只认从当前页开始的段落：跨页续排的段落在上一页就开始了，
        // 拿它当锚点会把页面拉回上一页。
        if (left < pageLeft - 2 || left >= pageRight - 2) continue;
        const top = r.top - host.top;
        // 阅读顺序：先列（从左到右），同列再按纵向位置
        const key = Math.round((left - pageLeft) / w) * 100000 + Math.max(0, top);
        if (!best || key < best.key) best = { key, index: Number(el.dataset.para) };
      }
      return best ? { index: best.index } : null;
    }
    // 滚动模式：第一个底边进入视口的段落
    for (const el of nodes) {
      const r = el.getBoundingClientRect();
      if (r.bottom - host.top > 2) return { index: Number(el.dataset.para) };
    }
    return null;
  }

  // 把锚点段落放回视口顶部；找不到时返回 false，由调用方回退到比例还原。
  async function restoreAnchor(anchor) {
    if (!anchor || !scrollEl) return false;
    await tick();
    const el = scrollEl.querySelector(`[data-para="${anchor.index}"]`);
    if (!el) return false;
    const prevSuppress = suppressScroll;
    suppressScroll = true;
    const host = scrollEl.getBoundingClientRect();
    if (isPaged) {
      const w = Math.max(1, viewW);
      const left = el.getBoundingClientRect().left - host.left + scrollEl.scrollLeft;
      scrollEl.scrollLeft = Math.max(0, Math.floor(left / w) * w);
    } else {
      const top = el.getBoundingClientRect().top - host.top + scrollEl.scrollTop;
      scrollEl.scrollTop = Math.max(0, top - 6);
    }
    await measurePages();
    suppressScroll = prevSuppress;
    progress.recordRatio(progress.currentRatio());
    return true;
  }

  // 真实视口变化后的重排：先抓段落锚点，重排后用锚点定位；没有锚点才退回比例。
  async function reflowKeepingPlace(mutate) {
    if (!scrollEl) return;
    const anchor = captureAnchor();
    const keep = progress.currentRatio();
    clearTurn();
    if (mutate) mutate();
    await tick();
    await measurePages();
    if (!(await restoreAnchor(anchor))) {
      progress.applyRatio(keep);
    }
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
    clearTurn();
    const myReq = ++reqId;
    currentPos = pos;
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
      contentLoading = false;
      stats.addChapter(pos, plainChars(data && data.content));
      await tick();
      await measurePages();
      progress.applyRatio(opts.ratio || 0);
      restored = true;
      if (!opts.initial) progress.saveNow(opts.ratio || 0);
    } catch (e) {
      if (myReq !== reqId) return;
      contentError = describeFailure(e, '加载正文');
      contentLoading = false;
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
      await openChapter(idx, { ratio });
    } else {
      progress.applyRatio(ratio);
      progress.saveNow(ratio);
    }
    if (para > 0) {
      // applyRatio 会在 240ms 后做一次布局校正，等它落定再按段精确定位
      await new Promise((r) => setTimeout(r, 320));
      await jumpToParagraph(para - 1);
    }
  }

  async function jumpToParagraph(i) {
    await tick();
    if (!scrollEl) return;
    if (!current || i >= paras.length) {
      showToast(`本章只有 ${paras.length} 段`);
      return;
    }
    const el = scrollEl.querySelector(`[data-para="${i}"]`);
    if (!el) return;
    suppressScroll = true;
    const host = scrollEl.getBoundingClientRect();
    if (isPaged) {
      const left = el.getBoundingClientRect().left - host.left + scrollEl.scrollLeft;
      const w = Math.max(1, viewW);
      scrollEl.scrollLeft = Math.max(0, Math.floor(left / w) * w);
    } else {
      const top = el.getBoundingClientRect().top - host.top + scrollEl.scrollTop;
      scrollEl.scrollTop = Math.max(0, top - 6);
    }
    setTimeout(() => {
      suppressScroll = false;
      measurePages();
      progress.saveNow(progress.currentRatio());
    }, 260);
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
    await new Promise((r) => setTimeout(r, 320));
    await jumpToParagraph(p);
  }

  // ---- 模式切换：保持当前阅读比例 ----
  async function changeMode(m, persist = true) {
    if (!MODES.includes(m) || m === readMode) return;
    const keep = restored ? progress.currentRatio() : 0;
    auto.stop();
    clearTurn();
    readMode = m;
    localStorage.setItem('oread_read_mode', m);
    if (persist) queueSettingsSave();
    await measurePages();
    progress.applyRatio(keep);
  }

  // ---- 仿真翻页：把旧页（或翻入的新页）做成一层 3D 叶子，底下直接切到目标页 ----
  function clearTurn() {
    clearTimeout(turnTimer);
    turnTimer = null;
    turn = null;
  }

  function contentHtml() {
    const el = scrollEl && scrollEl.querySelector('.rd-content');
    return el ? el.outerHTML : '';
  }

  // 等两帧：第一帧让暂停态的翻页层真正画到屏幕上，第二帧让底层新页也画完。
  // 只有在这之后才启动动画，才能保证不会先露出下一页再补动画。
  function nextPaint() {
    return new Promise((resolve) => {
      let done = false;
      const finish = () => {
        if (done) return;
        done = true;
        resolve();
      };
      if (typeof requestAnimationFrame === 'function') {
        requestAnimationFrame(() => requestAnimationFrame(finish));
      }
      // 后台标签页或极慢设备上 rAF 可能长时间不触发，兜底放行，避免翻页卡死。
      setTimeout(finish, 80);
    });
  }

  function beginTurn(fields) {
    clearTurn();
    const id = ++turnSeq;
    turn = { id, run: false, ...fields };
    return id;
  }

  // 动画只由 runTurn 启动；未启动时叶子停在 0°/180°，刚好盖住旧页。
  async function runTurn(id) {
    if (!id) return;
    await tick();
    await nextPaint();
    if (!turn || turn.id !== id) return;
    turn = { ...turn, run: true };
    await tick();
    clearTimeout(turnTimer);
    turnTimer = setTimeout(() => {
      if (turn && turn.id === id) clearTurn();
    }, 680);
  }

  function startTurn(dir, oldLeft, newLeft) {
    if (!isFade || !scrollEl || !viewW) return 0;
    const html = contentHtml();
    if (!html) return 0;
    const spread = effSpread;
    const pageW = spread ? pagedColW : viewW;
    // 桌面单页栏宽 780px 时会居中，翻页层必须跟着正文栏的左偏移，否则会横移。
    const baseLeft = scrollEl.offsetLeft || 0;

    // 跨页按“一张纸”翻：书脊在中间，纸张绕书脊旋转。
    //  - 前进：旧右页绕左边缘翻到左半，背面是新左页；左半先垫旧左页。
    //  - 后退：旧左页绕右边缘翻到右半，背面是新右页；右半先垫旧右页。
    // 单页：前进让旧页翻出，后退让新页翻入并先垫旧页。
    if (spread) {
      if (dir > 0) {
        return beginTurn({
          mode: 'out',
          spread: true,
          pageW,
          baseLeft,
          leafLeft: baseLeft + pageW,
          html,
          frontOffset: oldLeft + pageW,
          backHtml: html,
          backOffset: newLeft,
          staticHtml: html,
          staticOffset: oldLeft,
          staticLeft: baseLeft,
          staticW: pageW,
        });
      }
      return beginTurn({
        mode: 'in',
        spread: true,
        pageW,
        baseLeft,
        leafLeft: baseLeft,
        html,
        frontOffset: oldLeft,
        backHtml: html,
        backOffset: newLeft + pageW,
        staticHtml: html,
        staticOffset: oldLeft + pageW,
        staticLeft: baseLeft + pageW,
        staticW: pageW,
      });
    }
    if (dir > 0) {
      return beginTurn({
        mode: 'out',
        spread: false,
        pageW,
        baseLeft,
        leafLeft: baseLeft,
        html,
        frontOffset: oldLeft,
        // 单页前进：转过 90° 后露出底下已滚到的新页。
        backHtml: html,
        backOffset: newLeft,
        staticHtml: '',
        staticOffset: 0,
        staticLeft: baseLeft,
        staticW: viewW,
      });
    }
    return beginTurn({
      mode: 'in-single',
      spread: false,
      pageW,
      baseLeft,
      leafLeft: baseLeft,
      html: html,
      frontOffset: newLeft,
      backHtml: '',
      backOffset: 0,
      staticHtml: html,
      staticOffset: oldLeft,
      staticLeft: baseLeft,
      staticW: viewW,
    });
  }

  // 跨章翻页：先拿旧页盖住视口，再请求新章；新正文排好后把新页填到纸背，
  // 最后才启动动画。这样章节切换也走同一套 3D 翻页，而不是直接跳过去。
  async function crossChapter(pos, dir) {
    const ratio = dir > 0 ? 0 : 1;
    if (!isFade || !isPaged || !scrollEl || !viewW || chapterTurning) {
      if (chapterTurning) return;
      return openChapter(pos, { ratio });
    }
    const oldHtml = contentHtml();
    if (!oldHtml) return openChapter(pos, { ratio });

    chapterTurning = true;
    const oldLeft = scrollEl.scrollLeft;
    const oldSpread = effSpread;
    const oldPageW = oldSpread ? pagedColW : viewW;
    const oldBase = scrollEl.offsetLeft || 0;
    // 先把旧页的翻页层挂成暂停态，再动底层。
    const id = oldSpread
      ? dir > 0
        ? beginTurn({
            mode: 'out',
            spread: true,
            pageW: oldPageW,
            baseLeft: oldBase,
            leafLeft: oldBase + oldPageW,
            html: oldHtml,
            frontOffset: oldLeft + oldPageW,
            backHtml: '',
            backOffset: 0,
            staticHtml: oldHtml,
            staticOffset: oldLeft,
            staticLeft: oldBase,
            staticW: oldPageW,
          })
        : beginTurn({
            mode: 'in',
            spread: true,
            pageW: oldPageW,
            baseLeft: oldBase,
            leafLeft: oldBase,
            html: oldHtml,
            frontOffset: oldLeft,
            backHtml: '',
            backOffset: 0,
            staticHtml: oldHtml,
            staticOffset: oldLeft + oldPageW,
            staticLeft: oldBase + oldPageW,
            staticW: oldPageW,
          })
      : dir > 0
        ? beginTurn({
            mode: 'out',
            spread: false,
            pageW: oldPageW,
            baseLeft: oldBase,
            leafLeft: oldBase,
            html: oldHtml,
            frontOffset: oldLeft,
            backHtml: '',
            backOffset: 0,
            staticHtml: '',
            staticOffset: 0,
            staticLeft: oldBase,
            staticW: viewW,
          })
        : beginTurn({
            mode: 'in-single',
            spread: false,
            pageW: oldPageW,
            baseLeft: oldBase,
            leafLeft: oldBase,
            html: oldHtml,
            frontOffset: oldLeft,
            backHtml: '',
            backOffset: 0,
            staticHtml: oldHtml,
            staticOffset: oldLeft,
            staticLeft: oldBase,
            staticW: viewW,
          });
    await tick();
    await nextPaint();
    if (!turn || turn.id !== id) {
      chapterTurning = false;
      return;
    }

    stats.flush();
    const myReq = ++reqId;
    showToc = false;
    contentError = '';
    contentLoading = true;
    suppressScroll = true;
    restored = false;
    const contentBookUrl = book.bookUrl || (info && info.book_url) || '';
    try {
      const data = await fetchContent(
        chapters[pos].url,
        contentBookUrl,
        (info && info.name) || book.name || chapters[pos].title || ''
      );
      if (myReq !== reqId) {
        chapterTurning = false;
        return;
      }
      currentPos = pos;
      current = data;
      contentLoading = false;
      stats.addChapter(pos, plainChars(data && data.content));
      await tick();
      await measurePages();
      const maxLeft = Math.max(0, scrollEl.scrollWidth - scrollEl.clientWidth);
      const targetPage = dir > 0 ? 0 : Math.max(0, pageCount - 1);
      const targetLeft = Math.min(targetPage * viewW, maxLeft);
      scrollEl.scrollLeft = targetLeft;
      pageIndex = targetPage;
      await tick();
      // 新正文已经排好：前进把新左页贴到纸背，后退把新右页贴到纸背；
      // 单页后退则让新页从左侧翻入。旧页在动画期间始终盖住底层。
      const newHtml = contentHtml();
      if (newHtml && turn && turn.id === id) {
        if (dir > 0) {
          turn = { ...turn, backHtml: newHtml, backOffset: targetLeft };
        } else if (oldSpread) {
          turn = { ...turn, backHtml: newHtml, backOffset: targetLeft + oldPageW };
        } else {
          turn = { ...turn, html: newHtml, frontOffset: targetLeft };
        }
        await tick();
      }
      const keepRatio = maxLeft > 0 ? targetLeft / maxLeft : 0;
      progress.recordRatio(keepRatio);
      restored = true;
      progress.saveNow(keepRatio);
      setTimeout(() => {
        suppressScroll = false;
        if (scrollEl) {
          pageIndex = clamp(
            Math.round(scrollEl.scrollLeft / Math.max(1, viewW)),
            0,
            pageCount - 1
          );
        }
      }, 320);
      void runTurn(id);
    } catch (e) {
      if (myReq !== reqId) {
        chapterTurning = false;
        return;
      }
      clearTurn();
      currentPos = pos;
      current = {
        title: chapters[pos].title,
        url: chapters[pos].url,
        content: '',
        content_type: 'text',
        images: [],
      };
      contentError = describeFailure(e, '加载正文');
      contentLoading = false;
      suppressScroll = false;
    } finally {
      chapterTurning = false;
    }
  }

  // ---- 翻页 ----
  async function setPage(idx, smooth = true) {
    if (!isPaged || !scrollEl || contentLoading) return;
    const target = clamp(idx, 0, pageCount - 1);
    const maxLeft = Math.max(0, scrollEl.scrollWidth - scrollEl.clientWidth);
    const targetLeft = Math.min(target * viewW, maxLeft);
    if (target === pageIndex && Math.abs(scrollEl.scrollLeft - targetLeft) < 2) return;
    const prevIndex = pageIndex;
    const dir = target > pageIndex ? 1 : -1;
    const ratio = pageCount > 1 ? target / (pageCount - 1) : 0;
    pageIndex = target;
    suppressScroll = true;

    // 快速连翻时底层滚动还没完成，用上一页的逻辑位置而不是 scrollLeft 取旧页。
    const oldLeft = isFade ? Math.min(prevIndex * viewW, maxLeft) : scrollEl.scrollLeft;
    // 先抓旧 DOM 再做滚动：仿真层需要旧页内容，滚过去之后就拿不到了。
    let turnId = 0;
    let scrolled = false;
    if (isFade) {
      turnId = startTurn(dir, oldLeft, targetLeft);
      if (turnId) {
        // 暂停态翻页层先画一帧，确保旧页盖住视口后才滚动。
        await tick();
        await nextPaint();
        if (!turn || turn.id !== turnId || !scrollEl) return;
        scrollEl.scrollTo({ left: targetLeft, behavior: 'auto' });
        scrolled = true;
      }
    }
    if (!scrolled && scrollEl) {
      scrollEl.scrollTo({
        left: targetLeft,
        behavior: isFade || !smooth ? 'auto' : 'smooth',
      });
    }
    progress.recordRatio(ratio);
    progress.cancelSnap();
    setTimeout(() => {
      suppressScroll = false;
      if (scrollEl) pageIndex = clamp(Math.round(scrollEl.scrollLeft / Math.max(1, viewW)), 0, pageCount - 1);
    }, 300);
    if (turnId) void runTurn(turnId);
  }

  function prevPage() {
    if (autoOn) auto.stop();
    if (!scrollEl || contentLoading) return;
    if (isPaged) {
      if (pageIndex > 0) setPage(pageIndex - 1);
      else if (prevPos >= 0) crossChapter(prevPos, -1);
      else showToast('已经是第一页');
      return;
    }
    if (scrollEl.scrollTop <= 2) {
      if (prevPos >= 0) crossChapter(prevPos, -1);
      else showToast('已经是第一页');
      return;
    }
    scrollEl.scrollBy({ top: -Math.max(120, scrollEl.clientHeight * 0.9), behavior: 'smooth' });
  }

  function nextPage() {
    if (autoOn) auto.stop();
    if (!scrollEl || contentLoading) return;
    if (isPaged) {
      if (pageIndex < pageCount - 1) setPage(pageIndex + 1);
      else if (nextPos >= 0) crossChapter(nextPos, 1);
      else showToast('已经是最后一页');
      return;
    }
    const max = scrollEl.scrollHeight - scrollEl.clientHeight;
    if (scrollEl.scrollTop >= max - 2) {
      if (nextPos >= 0) crossChapter(nextPos, 1);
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
    // 与设置页共用全局主题（html[data-theme]），阅读器内选择也会同步整站配色
    applyTheme(t);
  }
  function setWidth(w) {
    if (!WIDTH_OPTIONS.some((x) => x.id === w)) return;
    localStorage.setItem('oread_read_width', w);
    applyStyle(() => (width = w));
  }
  function setFontFamily(f) {
    if (!FONT_STACKS[f]) return;
    localStorage.setItem('oread_font_family', f);
    applyStyle(() => (fontFamily = f));
  }
  function setSpread(m) {
    if (!['auto', 'on', 'off'].includes(m)) return;
    clearTurn();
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
    toast = msg;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = ''), 2200);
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
    {tocLoading}
    {tocError}
    {current}
    {currentPos}
    {chapters}
    {info}
    {isPaged}
    {pageIndex}
    {pageCount}
    {contentStyle}
    {viewW}
    {viewH}
    spread={effSpread}
    {turn}
    {displayTitle}
    {displayParas}
    {contentLoading}
    {contentError}
    {chapterEmpty}
    {emptyTitle}
    {emptyHint}
    imgState={$imgState}
    {nextPos}
    {controlsVisible}
    {dimOpacity}
    {autoOn}
    {autoSpeed}
    {toast}
    bind:scrollEl
    onScroll={progress.onScroll}
    onReaderClick={gestures.onClick}
    onTouchStart={gestures.onTouchStart}
    onTouchEnd={gestures.onTouchEnd}
    onTouchCancel={gestures.onTouchCancel}
    onWheel={gestures.onWheel}
    {loadAll}
    {retryChapter}
    {openChapter}
    currentRatio={progress.currentRatio}
    retryImage={imageLoader.retry}
    onImgError={imageLoader.markError}
    {toggleToc}
    stopAuto={auto.stop}
    {prevPage}
    {nextPage}
  />

  <ReaderToc
    bind:show={showToc}
    chapters={chapters}
    currentPos={currentPos}
    on:choose={(e) => chooseChapter(e.detail)}
  />

  <ReaderSettings
    bind:show={showPanel}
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
    bind:show={showBookmarks}
    currentPos={currentPos}
    chapterTitle={chapters[currentPos]?.title || ''}
    hasContent={!!current}
    getRatio={() => progress.currentRatio()}
    on:goto={(e) => gotoBookmark(e.detail)}
    on:toast={(e) => showToast(e.detail)}
  />

  <ReaderSearch
    bookUrl={book.bookUrl}
    bind:show={showSearch}
    on:goto={(e) => gotoSearchHit(e.detail)}
  />

  <ReaderJump
    bind:show={showJump}
    chapters={chapters}
    currentPos={currentPos}
    getRatio={() => progress.currentRatio()}
    pageIndex={pageIndex}
    pageCount={pageCount}
    isPaged={isPaged}
    parasCount={paras.length}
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
