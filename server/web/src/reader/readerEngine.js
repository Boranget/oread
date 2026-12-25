import { createImageLoader } from './readerImages.js';
import { createReadingStats } from './readerStats.js';
import { createAutoScroll } from './readerAuto.js';
import { createProgressTracker } from './readerProgress.js';
import { createToastTimer } from './readerSession.js';
import { createChromeAutoHide, togglePanel as nextPanel } from './readerChrome.js';
import { createGestures } from './readerGestures.js';
import { createTurnController } from './readerTurns.js';
import { createViewportController } from './readerViewport.js';
import { createChapterController } from './readerChapters.js';
import { createLayoutController } from './readerLayout.js';
import { createBootWiring } from './readerBootWiring.js';
import { createReaderCommands, READ_MODES } from './readerCommands.js';
import { packPages, pageForPara } from './readerPaginate.js';
import { parasFor } from './readerContentModel.js';
import { blocksPlainChars } from './readerHtml.js';
import { clamp, clamp01, isReadable } from './readerMath.js';
import {
  FONT_STACKS,
  WIDTH_OPTIONS,
  fontServerValue,
  widthPxFromId,
  writeLocalLayout,
} from '../lib/readingPrefs.js';
import { applyTheme, setTheme as persistTheme } from '../lib/theme.js';
import { saveReaderPref } from './readerPrefs.js';

export { READ_MODES };

// 控制器装配层：Reader.svelte 只留状态声明与 $: 派生，
// 各控制器的构造顺序与依赖关系全部集中在这里。
// d 是状态转发器（getter/setter），控制器不复制任何阅读状态。
export function createReaderEngine(d) {
  const imageLoader = createImageLoader({
    load: (src, chapterUrl) =>
      d.api.comicImage(
        d.getBook().sourceId || '',
        src,
        chapterUrl || (d.getCurrent() && d.getCurrent().url) || '',
        d.getBook().bookUrl || ''
      ),
  });
  const imgState = imageLoader.state;
  const toastCtl = createToastTimer({ set: (m) => d.setToast(m), duration: 2200 });

  // 阅读统计：本会话累计，定期增量上报（心跳定时器由 boot 启停）
  const stats = createReadingStats({
    recordReading: (p, keepalive) => d.api.recordReading(p, keepalive),
    getBookId: () => d.getBook().bookUrl,
    getName: () => (d.getInfo() && d.getInfo().name) || d.getBook().name,
    getChapterIndex: () => d.getCurrentPos(),
    getTotalChapters: () => d.getChapters().length,
    isVisible: () => document.visibilityState === 'visible',
  });

  // 自动滚动 / 自动翻页
  const auto = createAutoScroll({
    isPaged: () => d.getIsPaged(),
    canStart: () => !!d.getCurrent() && !d.getContentLoading(),
    getScrollEl: () => d.getScrollEl(),
    getNextPos: () => d.getNextPos(),
    openChapter: (pos, opts) => chapters.openChapter(pos, opts),
    isLoading: () => d.getContentLoading(),
    hasError: () => d.getContentError(),
    setPage: (i) => turns.setPage(i),
    getPageIndex: () => d.getPageIndex(),
    getPageCount: () => d.getPageCount(),
    getSpeed: () => d.getAutoSpeed(),
    setOn: (v) => d.setAutoOn(v),
    onStart: () => d.setPanel(''),
    toast: (m) => cmds.showToast(m),
  });

  // 阅读进度：本地 0..1 章内比例 + 30s 节流上报
  const progress = createProgressTracker({
    setProgress: (p, keepalive) => d.api.setProgress(p, keepalive),
    key: (id) => `oread_progress:${id}`,
    getScrollEl: () => d.getScrollEl(),
    isPaged: () => d.getIsPaged(),
    getViewW: () => d.getViewW(),
    getPageCount: () => d.getPageCount(),
    getPageIndex: () => d.getPageIndex(),
    getPages: () => d.getPages(),
    getPagesPerView: () => d.getPagesPerView(),
    setPageIndex: (i) => d.setPageIndex(i),
    getSuppress: () => d.getSuppress(),
    setSuppress: (v) => d.setSuppress(v),
    getPos: () => d.getCurrentPos(),
    getBookUrl: () => d.getBook().bookUrl,
    getChapterCount: () => d.getChapters().length,
    getRestored: () => d.getRestored(),
  });

  // 手势：点击分区翻页/显隐控制栏、上下滑切章、滚轮与键盘
  const gestures = createGestures({
    getScrollEl: () => d.getScrollEl(),
    isPaged: () => d.getIsPaged(),
    isBlocked: () => !d.getCurrent() || d.getContentLoading() || d.getPanel() !== '',
    panelsOpen: () => d.getPanel() !== '',
    prevPage: () => turns.prevPage(),
    nextPage: () => turns.nextPage(),
    toggleControls: () => cmds.setControlsVisible(!d.getControlsVisible()),
    toggleToc: () => d.setPanel(nextPanel(d.getPanel(), 'toc')),
    openChapter: (pos, opts) => chapters.openChapter(pos, opts),
    toggleAuto: auto.toggle,
    stopAuto: () => { if (d.getAutoOn()) auto.stop(); },
    getPrevPos: () => d.getPrevPos(),
    getNextPos: () => d.getNextPos(),
    beginDrag: (dir) => turns.beginDrag(dir),
    updateDrag: (p) => turns.updateDrag(p),
    endDrag: (commit) => turns.endDrag(commit),
    isExportOpen: () => d.getShowExport(),
    onEscape: () => {
      if (d.getShowExport()) d.setShowExport(false);
      else if (d.getPanel()) d.setPanel('');
    },
  });

  // 翻页状态机：队列状态全在控制器内部，turn 只作为模板镜像回写。
  const turns = createTurnController({
    tick: d.tick,
    getScrollEl: () => d.getScrollEl(),
    getViewW: () => d.getViewW(),
    getPages: () => d.getPages(),
    setPages: (v) => d.setPages(v),
    getPageIndex: () => d.getPageIndex(),
    setPageIndex: (v) => d.setPageIndex(v),
    getPageCount: () => d.getPageCount(),
    countForPages: (list) => viewport.countForPages(list),
    getCurrent: () => d.getCurrent(),
    setCurrent: (v) => d.setCurrent(v),
    getCurrentPos: () => d.getCurrentPos(),
    setCurrentPos: (v) => d.setCurrentPos(v),
    getContentLoading: () => d.getContentLoading(),
    setContentLoading: (v) => d.setContentLoading(v),
    setContentError: (v) => d.setContentError(v),
    setRestored: (v) => d.setRestored(v),
    getNextPos: () => d.getNextPos(),
    getPrevPos: () => d.getPrevPos(),
    getAutoOn: () => d.getAutoOn(),
    setSuppress: (v) => d.setSuppress(v),
    getIsPaged: () => d.getIsPaged(),
    getIsFade: () => d.getIsFade(),
    getSpread: () => d.getEffSpread(),
    getTurnAnimation: () => d.getTurnAnimation(),
    getPageW: () => d.getPageW(),
    loadChapterPages: (pos) => chapters.loadChapterPages(pos),
    schedulePaginate: () => viewport.schedulePaginate(),
    applyPageScroll: () => viewport.applyPageScroll(),
    progress,
    stats,
    blocksPlainChars,
    showToast: (m) => cmds.showToast(m),
    autoStop: () => auto.stop(),
    openChapter: (pos, opts) => chapters.openChapter(pos, opts),
    onTurnChange: (v) => d.setTurn(v),
  });

  // 视口/分页：pages、viewW/viewH、pending* 是组件状态，防抖定时器在控制器内部
  const viewport = createViewportController({
    tick: d.tick,
    getScrollEl: () => d.getScrollEl(),
    getProbe: () => d.getProbe(),
    getPendingProbe: () => d.getPendingProbe(),
    getViewW: () => d.getViewW(),
    getViewH: () => d.getViewH(),
    setViewW: (v) => d.setViewW(v),
    setViewH: (v) => d.setViewH(v),
    getPageBlocks: () => d.getPageBlocks(),
    getPages: () => d.getPages(),
    setPages: (v) => d.setPages(v),
    getPageIndex: () => d.getPageIndex(),
    setPageIndex: (v) => d.setPageIndex(v),
    getPageCount: () => d.getPageCount(),
    getPagesPerView: () => d.getPagesPerView(),
    getIsPaged: () => d.getIsPaged(),
    getImgSig: () => d.getImgSig(),
    getCurrent: () => d.getCurrent(),
    setSuppress: (v) => d.setSuppress(v),
    setPendingData: (v) => d.setPendingData(v),
    setPendingPos: (v) => d.setPendingPos(v),
    packPages,
    pageForPara,
    progress,
    cancelTurns: () => turns.cancelTurnQueue(),
    getIsTurning: () => turns.isTurning(),
    markPending: () => turns.markPaginatePending(),
  });

  // 章节加载/跳转/跨章预排版：请求令牌与章节缓存在控制器内部
  const chapters = createChapterController({
    api: d.api,
    describeFailure: d.describeFailure,
    blocksPlainChars,
    tick: d.tick,
    getBook: () => d.getBook(),
    getInfo: () => d.getInfo(),
    getChapters: () => d.getChapters(),
    getZhMode: () => d.getZhMode(),
    getLayoutSig: () => d.getLayoutSig(),
    getImgSig: () => d.getImgSig(),
    getParas: () => d.getParas(),
    getScrollEl: () => d.getScrollEl(),
    getCurrent: () => d.getCurrent(),
    setCurrent: (v) => d.setCurrent(v),
    getCurrentPos: () => d.getCurrentPos(),
    setCurrentPos: (v) => d.setCurrentPos(v),
    getPages: () => d.getPages(),
    setPages: (v) => d.setPages(v),
    getPageIndex: () => d.getPageIndex(),
    setPageIndex: (v) => d.setPageIndex(v),
    getPageCount: () => d.getPageCount(),
    getPagesPerView: () => d.getPagesPerView(),
    getIsPaged: () => d.getIsPaged(),
    setContentLoading: (v) => d.setContentLoading(v),
    setContentError: (v) => d.setContentError(v),
    setPanel: (v) => d.setPanel(v),
    setSuppress: (v) => d.setSuppress(v),
    setRestored: (v) => d.setRestored(v),
    imageLoader,
    parasFor,
    pageForPara,
    isReadable,
    clamp,
    clamp01,
    stats,
    progress,
    showToast: (m) => cmds.showToast(m),
    cancelTurns: () => turns.cancelTurnQueue(),
    viewport,
  });

  // 面板/弹窗打开、自动滚动时保持控制栏；其余时间按阅读节奏自动隐藏。
  const chromeAuto = createChromeAutoHide({
    isPanelOpen: () => d.getPanelsOpen(),
    isAutoOn: () => d.getAutoOn(),
    isVisible: () => d.getControlsVisible(),
    setVisible: (v) => d.setControlsVisible(v),
    hasSelection: () => !!(window.getSelection && String(window.getSelection()).trim()),
  });

  // 排版调整：保持当前阅读位置（段落锚点）不跳动
  const layout = createLayoutController({
    clamp,
    reflowKeepingPlace: (mutate) => viewport.reflowKeepingPlace(mutate),
    saveSettings: (payload) => d.api.saveSettings(payload),
    widthPxFromId,
    fontServerValue,
    writeLocalLayout,
    widthOptions: WIDTH_OPTIONS,
    fontStacks: FONT_STACKS,
    applyTheme,
    persistTheme,
    savePref: saveReaderPref,
    cancelTurns: () => turns.cancelTurnQueue(),
    scheduleAuto: () => auto.schedule(),
    getFont: () => d.getFont(),
    setFont: (v) => d.setFont(v),
    getLineHeight: () => d.getLineHeight(),
    setLineHeight: (v) => d.setLineHeight(v),
    getWidth: () => d.getWidth(),
    setWidth: (v) => d.setWidth(v),
    getFontFamily: () => d.getFontFamily(),
    setFontFamily: (v) => d.setFontFamily(v),
    setTheme: (v) => d.setTheme(v),
    setSpreadMode: (v) => d.setSpreadMode(v),
    setTurnAnimation: (v) => d.setTurnAnimation(v),
    setZhMode: (v) => d.setZhMode(v),
    setBrightness: (v) => d.setBrightness(v),
    setAutoSpeed: (v) => d.setAutoSpeed(v),
    getReadMode: () => d.getReadMode(),
    getIsPaged: () => d.getIsPaged(),
    getAutoOn: () => d.getAutoOn(),
    getScrollEl: () => d.getScrollEl(),
    setWinW: (v) => d.setWinW(v),
  });

  const controllers = {
    imageLoader, toastCtl, stats, auto, progress, gestures, turns, viewport,
    chapters, chromeAuto, layout,
  };
  const cmds = createReaderCommands(d, controllers);
  controllers.commands = cmds;

  // 启动装载与页面生命周期的装配已下沉到 readerBootWiring，依赖顺序不变
  const boot = createBootWiring(d, controllers);

  return {
    imageLoader, imgState, toastCtl, stats, auto, progress, gestures, turns, viewport,
    chapters, chromeAuto, layout, boot, commands: cmds,
  };
}
