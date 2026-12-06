import { closePanel } from './readerChrome.js';
import { FONT_STACKS } from '../lib/readingPrefs.js';

// 模板属性装配层：Reader.svelte 的模板只做解构，不再写大段对象字面量。
// 所有值都来自 s（本次渲染的状态快照）与 engine（控制器），不复制状态。
export function buildReaderProps(engine, s, d) {
  const { commands: cmds, chapters, viewport, turns, auto, progress, gestures, layout, imageLoader } = engine;

  const session = {
    tocLoading: s.tocLoading,
    tocError: s.tocError,
    current: s.current,
    currentPos: s.currentPos,
    chapters: s.chapters,
    info: s.info,
    contentLoading: s.contentLoading,
    contentError: s.contentError,
    chapterEmpty: s.chapterEmpty,
    emptyTitle: s.emptyTitle,
    emptyHint: s.emptyHint,
    nextPos: s.nextPos,
    currentRatio: progress.currentRatio,
    loadAll: () => engine.boot.loadAll(),
    retryChapter: () => chapters.retryChapter(),
    openChapter: (pos, opts) => chapters.openChapter(pos, opts),
  };

  const view = {
    isPaged: s.isPaged, isFade: s.isFade, pages: s.pages, pageIndex: s.pageIndex,
    pageCount: s.pageCount, viewW: s.viewW, viewH: s.viewH, pageW: s.pageW,
    pagesPerView: s.pagesPerView, fontSize: s.effFont, lineHeight: s.effLine,
    fontStack: FONT_STACKS[s.fontFamily], spread: s.effSpread, turn: s.turn,
    imgState: s.imgState, controlsVisible: s.controlsVisible, dimOpacity: s.dimOpacity,
    autoOn: s.autoOn, autoSpeed: s.autoSpeed, toast: s.toast,
    onScroll: progress.onScroll,
    onReaderClick: gestures.onClick,
    onTouchStart: gestures.onTouchStart,
    onTouchEnd: gestures.onTouchEnd,
    onTouchCancel: gestures.onTouchCancel,
    onWheel: gestures.onWheel,
    retryImage: imageLoader.retry,
    onImgError: imageLoader.markError,
    toggleToc: cmds.toggleToc,
    stopAuto: auto.stop,
    prevPage: () => turns.prevPage(),
    nextPage: () => turns.nextPage(),
  };

  const toolbar = {
    visible: s.controlsVisible,
    title: (s.info && s.info.name) || s.book.name || '阅读',
    showToc: s.showToc,
    showBookmarks: s.showBookmarks,
    prevPos: s.prevPos,
    nextPos: s.nextPos,
    // 试读标记所有用户可见；「入馆」按钮仅管理员（服务端 collect 也是管理员权限）。
    tempLabel: s.isTemp ? '试读' : '',
    tempHint: s.isTemp && !s.isAdmin ? '联系管理员入馆' : '',
    collectLabel: s.isTemp && s.isAdmin ? '入馆' : '',
    collectBusy: s.collecting,
  };

  const handlers = {
    back: () => d.requestClose(),
    toc: cmds.toggleToc,
    bookmarks: cmds.toggleBookmarks,
    export: cmds.openExport,
    settings: cmds.togglePanel,
    prevChapter: cmds.goPrevChapter,
    nextChapter: cmds.goNextChapter,
    collect: () => d.collectBook(),
  };

  const probeProps = {
    blocks: s.pageBlocks,
    contentWidth: s.probeWidth,
    contentHeight: Math.max(0, s.viewH - 36),
    fontSize: s.effFont,
    lineHeight: s.effLine,
    fontStack: FONT_STACKS[s.fontFamily],
    imgState: s.imgState,
    onImgError: imageLoader.markError,
    retryImage: imageLoader.retry,
    onImgLoad: imageLoader.noteSize,
  };

  const panels = {
    state: {
      showToc: s.showToc,
      chapters: s.chapters,
      currentPos: s.currentPos,
      showPanel: s.showPanel,
      readMode: s.readMode,
      spreadMode: s.spreadMode,
      effFont: s.effFont,
      effLine: s.effLine,
      fontFamily: s.fontFamily,
      theme: s.theme,
      zhMode: s.zhMode,
      isPaged: s.isPaged,
      width: s.width,
      brightness: s.brightness,
      autoOn: s.autoOn,
      autoSpeed: s.autoSpeed,
      canEdit: s.isAdmin,
      bookUrl: s.book.bookUrl,
      showBookmarks: s.showBookmarks,
      chapterTitle: (s.chapters[s.currentPos] || {}).title || '',
      hasContent: !!s.current,
      getRatio: () => progress.currentRatio(),
      showSearch: s.showSearch,
      showJump: s.showJump,
      pageIndex: s.pageIndex,
      pageCount: s.pageCount,
      parasCount: s.parasCount,
      showExport: s.showExport,
      exportName: (s.info && s.info.name) || s.book.name || '',
      showEditor: s.showEditor,
      editorChapter: (s.current && s.current.url) || '',
    },
    handlers: {
      choose: (pos) => chapters.chooseChapter(pos),
      mode: cmds.changeMode,
      spread: (m) => layout.setSpread(m),
      fontStep: (x) => layout.stepFont(x),
      lineStep: (x) => layout.stepLine(x),
      fontFamily: (f) => layout.setFontFamily(f),
      jump: cmds.openJump,
      theme: (t) => layout.setTheme(t),
      zh: (m) => layout.setZh(m),
      width: (w) => layout.setWidth(w),
      brightness: (v) => layout.setBrightness(v),
      toggleAuto: auto.toggle,
      speed: (v) => layout.setAutoSpeed(v),
      bookmarks: cmds.toggleBookmarks,
      search: cmds.toggleBookSearch,
      edit: cmds.startEdit,
      gotoBookmark: (bm) => chapters.gotoBookmark(bm),
      toast: cmds.showToast,
      gotoSearch: (hit) => chapters.gotoSearchHit(hit),
      jumpDetail: (detail) => chapters.gotoJump(detail),
    },
  };

  const onClose = (e) => d.setPanel(closePanel(d.getPanel(), e.detail));
  const onCloseExport = () => d.setShowExport(false);
  const onCloseEditor = () => {
    const saved = d.getEditorSaved();
    const pos = d.getCurrentPos();
    d.setShowEditor(false);
    // 保存过正文就重拉本章，避免继续显示旧段落。
    if (saved && pos >= 0) chapters.openChapter(pos);
  };
  const onSaved = () => d.setEditorSaved(true);

  return {
    session, view, toolbar, handlers, probeProps, panels,
    pendingProbeProps: { blocks: s.pendingBlocks },
    showPendingProbe: !!s.pendingData,
    onClose, onCloseExport, onCloseEditor, onSaved,
  };
}
