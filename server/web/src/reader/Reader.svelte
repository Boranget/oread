<script>
  import { createEventDispatcher, onMount, onDestroy, tick } from 'svelte';
  import { api, describeFailure, getRole } from '../lib/api.js';
  import ReaderView from './ReaderView.svelte';
  import ReaderPanels from './ReaderPanels.svelte';
  import { isEmptyChapter, isVolumeTitle } from './readerContent.js';
  import { buildBlocks, parasFor, titleFor } from './readerContentModel.js';
  import { resolveStartChapter } from './readerSession.js';
  import { loadReaderPrefs } from './readerPrefs.js';
  import { sibling } from './readerMath.js';
  import { createReaderEngine } from './readerEngine.js';
  import { buildReaderProps } from './readerProps.js';
  import { askCollect, confirmLeaveTemp, loadLibraryTier } from './readerLibrary.js';
  import { currentTheme } from '../lib/theme.js';
  import { readLocalLayout, syncLayoutSettings, widthPxFromId } from '../lib/readingPrefs.js';

  export let book; // { bookUrl, sourceId, name, author, coverUrl, intro }
  const dispatch = createEventDispatcher();
  const isAdmin = getRole() === 'admin';

  // ---- 状态声明：阅读状态只存在于此，控制器一律通过 getter/setter 读写 ----
  let info = null;
  let chapters = [];
  let tocLoading = true;
  let tocError = '';
  let current = null;
  let currentPos = -1;
  let contentLoading = false;
  let contentError = '';
  // 搜索结果 / 书架带来的 name、author、cover、intro 作为详情与目录的 seed。
  $: seed = {
    name: book.name || '',
    author: book.author || '',
    intro: book.intro || '',
    coverUrl: book.coverUrl || '',
  };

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

  // 馆藏层：试读（temp）时工具栏显示「入馆」，离开前再询问一次。
  let tier = book.tier || '';
  let collecting = false;
  $: isTemp = tier === 'temp';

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
  // 翻页状态机（navPending/navBurst/navGen/paginatePending）全在 readerTurns 内部，
  // 这里只保留模板要读的 turn 镜像，由 onTurnChange 回写。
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
  let suppressScroll = false;
  let restored = false;

  // ---- 状态转发器：控制器的唯一读写入口（控制器不保存阅读状态） ----
  const d = {
    api, describeFailure, resolveStartChapter, syncLayoutSettings, dispatch, tick,
    getBook: () => book, getSeed: () => seed, getInfo: () => info,
    setInfo: (v) => (info = v), getChapters: () => chapters, setChapters: (v) => (chapters = v),
    requestClose: () => requestClose(), collectBook: () => collectNow(),
    getTocLoading: () => tocLoading, setTocLoading: (v) => (tocLoading = v),
    getTocError: () => tocError, setTocError: (v) => (tocError = v),
    getCurrent: () => current, setCurrent: (v) => (current = v),
    getCurrentPos: () => currentPos, setCurrentPos: (v) => (currentPos = v),
    getContentLoading: () => contentLoading, setContentLoading: (v) => (contentLoading = v),
    getContentError: () => contentError, setContentError: (v) => (contentError = v),
    getPanel: () => panel, setPanel: (v) => (panel = v),
    getPanelsOpen: () => panelsOpen, getShowExport: () => showExport,
    setShowExport: (v) => (showExport = v),
    getShowEditor: () => showEditor, setShowEditor: (v) => (showEditor = v),
    getEditorSaved: () => editorSaved, setEditorSaved: (v) => (editorSaved = v),
    getControlsVisible: () => controlsVisible, setControlsVisible: (v) => (controlsVisible = v),
    getToast: () => toast, setToast: (v) => (toast = v),
    getFont: () => font, setFont: (v) => (font = v),
    getLineHeight: () => lineHeight, setLineHeight: (v) => (lineHeight = v),
    getTheme: () => theme, setTheme: (v) => (theme = v),
    getWidth: () => width, setWidth: (v) => (width = v),
    getFontFamily: () => fontFamily, setFontFamily: (v) => (fontFamily = v),
    getReadMode: () => readMode, setReadMode: (v) => (readMode = v),
    getBrightness: () => brightness, setBrightness: (v) => (brightness = v),
    getZhMode: () => zhMode, setZhMode: (v) => (zhMode = v),
    getAutoSpeed: () => autoSpeed, setAutoSpeed: (v) => (autoSpeed = v),
    getAutoOn: () => autoOn, setAutoOn: (v) => (autoOn = v),
    getSpreadMode: () => spreadMode, setSpreadMode: (v) => (spreadMode = v),
    getViewW: () => viewW, setViewW: (v) => (viewW = v),
    getViewH: () => viewH, setViewH: (v) => (viewH = v),
    getWinW: () => winW, setWinW: (v) => (winW = v),
    getPages: () => pages, setPages: (v) => (pages = v),
    getPageIndex: () => pageIndex, setPageIndex: (v) => (pageIndex = v),
    getPageCount: () => pageCount, getPagesPerView: () => pagesPerView,
    getPageBlocks: () => pageBlocks, getPageW: () => pageW,
    getTurn: () => turn, setTurn: (v) => (turn = v),
    getProbe: () => probe,
    getPendingProbe: () => pendingProbe,
    getPendingData: () => pendingData, setPendingData: (v) => (pendingData = v),
    getPendingPos: () => pendingPos, setPendingPos: (v) => (pendingPos = v),
    getParas: () => paras, getScrollEl: () => scrollEl,
    getIsPaged: () => isPaged, getIsFade: () => isFade, getEffSpread: () => effSpread,
    getImgSig: () => imgSig, getLayoutSig: () => layoutSig,
    getNextPos: () => nextPos, getPrevPos: () => prevPos,
    getSuppress: () => suppressScroll, setSuppress: (v) => (suppressScroll = v),
    getRestored: () => restored, setRestored: (v) => (restored = v),
  };

  // 控制器装配集中在 readerEngine，模板属性集中在 readerProps。
  const engine = createReaderEngine(d);
  const { imgState, turns, viewport, chapters: chaptersCtl, commands, boot } = engine;

  $: prevPos = sibling(currentPos, -1, chapters);
  $: nextPos = sibling(currentPos, 1, chapters);

  // 正文语义块 → 阅读器段落。分页、滚动、跳转、搜索都共用这一份转换结果。
  // mode/list 显式传入：Svelte 只跟踪语句里直接出现的变量，闭包里的
  // zhMode/chapters 不会触发重算，繁简切换就会停在旧文本上。
  $: paras = current ? parasFor(current, currentPos, zhMode, chapters) : [];
  $: imageParas = paras.filter((p) => p.type === 'image');
  $: if (current && imageParas.length) engine.imageLoader.queue(imageParas, current.url);
  // 阅读模式由用户在阅读器内选择；墨水屏主题只改配色，不改布局与模式
  $: isPaged = readMode !== 'scroll';
  $: isFade = readMode === 'fade';
  // 窄屏不跨页；auto 在宽屏自动开启，用户也可以强制开/关。
  $: effSpread = isPaged && winW >= 760 && (spreadMode === 'on' || (spreadMode === 'auto' && winW >= 1080));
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
    if (current && isPaged) viewport.schedulePaginate();
  }

  // 视口/分页/锚点/章节加载的薄包装已全部移除，调用方直接走 viewport / chaptersCtl。
  $: if (layoutSig !== lastLayoutSig) {
    lastLayoutSig = layoutSig;
    chaptersCtl.clearCache();
    if (current && isPaged && viewW > 0 && viewH > 0) viewport.schedulePaginate();
  }

  // 面板/弹窗打开、自动滚动时保持控制栏；其余时间按阅读节奏自动隐藏。
  $: panelsOpen = panel !== '' || showExport || showEditor;
  $: if (panelsOpen || !controlsVisible || autoOn) {
    engine.chromeAuto.clear();
  } else {
    engine.chromeAuto.schedule();
  }

  // 馆藏层只在打开时查一次；失败保持未知，不影响阅读。
  async function loadTier() {
    const t = await loadLibraryTier(api, book.bookUrl);
    if (t) tier = t;
  }

  // 入馆：确认后调用 collect，成功则切到 collection，工具栏的「入馆」消失。
  async function collectNow() {
    if (collecting) return false;
    collecting = true;
    try {
      const ok = await askCollect(api, book, seed, describeFailure);
      if (ok) {
        tier = 'collection';
        commands.showToast('已入馆，后台开始下载整本');
      }
      return ok;
    } finally {
      collecting = false;
    }
  }

  // 关闭阅读器：试读且是管理员时先问是否入馆，避免临时缓存被清理。
  let leaving = false;
  async function requestClose() {
    if (leaving) return;
    if (!isTemp || !isAdmin) {
      engine.commands.close();
      return;
    }
    leaving = true;
    try {
      const canClose = await confirmLeaveTemp(api, book, seed, describeFailure);
      if (canClose) engine.commands.close();
    } finally {
      leaving = false;
    }
  }

  onMount(() => {
    boot.mount();
    loadTier();
  });

  onDestroy(() => {
    boot.unmount();
    turns.cancelTurnQueue();
    viewport.dispose();
    engine.layout.dispose();
    engine.toastCtl.clear();
    engine.stats.flush(true);
    engine.auto.dispose();
    engine.progress.dispose();
    engine.imageLoader.dispose();
  });

  // 模板属性：每轮由快照一次性装配，模板只做解构。
  $: p = buildReaderProps(engine, {
    book, theme, panel, readMode, spreadMode, width, brightness, zhMode, autoOn, autoSpeed,
    fontFamily, effFont, effLine, effSpread, isPaged, isFade, isAdmin, isTemp, collecting, toast, turn,
    tocLoading, tocError, current, currentPos, chapters, info, contentLoading, contentError,
    chapterEmpty, emptyTitle, emptyHint, nextPos, prevPos, pages, pageIndex, pageCount,
    viewW, viewH, pageW, pagesPerView, imgState: $imgState, controlsVisible, dimOpacity,
    pageBlocks, pendingBlocks, probeWidth, showToc, showPanel, showBookmarks, showSearch,
    showJump, showExport, showEditor, editorSaved, parasCount: paras.length,
    pendingData, pendingPos,
  }, d);
</script>

<ReaderView
  {theme}
  session={p.session}
  view={p.view}
  toolbar={p.toolbar}
  handlers={p.handlers}
  probeProps={p.probeProps}
  pendingProbeProps={p.pendingProbeProps}
  showPendingProbe={p.showPendingProbe}
  bind:scrollEl
  bind:probeEl={probe}
  bind:pendingProbeEl={pendingProbe}
  onChromePointer={commands.onChromePointer}
  onChromeWheel={commands.noteChromeActivity}
  on:turnend={turns.onTurnEnd}
>
  <ReaderPanels
    state={p.panels.state}
    handlers={p.panels.handlers}
    on:close={p.onClose}
    on:close-export={p.onCloseExport}
    on:close-editor={p.onCloseEditor}
    on:saved={p.onSaved}
  />
</ReaderView>
