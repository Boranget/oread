import { saveReaderPref } from './readerPrefs.js';
import { togglePanel as nextPanel } from './readerChrome.js';

// 阅读模式：滚动 / 分页 / 淡入翻页
export const READ_MODES = ['scroll', 'paged', 'fade'];

// 阅读器命令层：面板开关、模式切换、章节导航、控制栏显隐、关闭。
// 状态一律通过注入的 getter/setter 读写，命令本身不持有阅读状态。
export function createReaderCommands(d, c) {
  function toggleToc() {
    d.setPanel(nextPanel(d.getPanel(), 'toc'));
  }

  function togglePanel() {
    d.setPanel(nextPanel(d.getPanel(), 'panel'));
  }

  function toggleBookmarks() {
    d.setPanel(nextPanel(d.getPanel(), 'bookmarks'));
  }

  function toggleBookSearch() {
    d.setPanel(nextPanel(d.getPanel(), 'search'));
  }

  function openJump() {
    if (d.getCurrentPos() < 0) return;
    d.setPanel('jump');
  }

  function showToast(msg) {
    c.toastCtl.show(msg);
  }

  // 模式切换：先取段落锚点，再换布局，最后按锚点回到同一处文字。
  async function changeMode(m, persist = true) {
    if (!READ_MODES.includes(m) || m === d.getReadMode()) return;
    const anchor = c.viewport.captureAnchorPara();
    const keep = d.getRestored() ? c.progress.currentRatio() : 0;
    c.auto.stop();
    c.turns.cancelTurnQueue();
    d.setReadMode(m);
    saveReaderPref('readMode', m);
    if (persist) c.layout.queueSettingsSave();
    await d.tick();
    c.viewport.measureViewport();
    await c.viewport.paginateNow();
    await c.viewport.restoreAnchorPage(anchor, keep);
    c.progress.recordRatio(c.progress.currentRatio());
  }

  // 标题栏的章节导航：上一章从末页进入，下一章从首页进入。
  function goPrevChapter() {
    const pos = d.getPrevPos();
    if (pos < 0) return;
    if (d.getAutoOn()) c.auto.stop();
    c.chapters.openChapter(pos, { ratio: 0.999 });
  }

  function goNextChapter() {
    const pos = d.getNextPos();
    if (pos < 0) return;
    if (d.getAutoOn()) c.auto.stop();
    c.chapters.openChapter(pos, { ratio: 0 });
  }

  function noteChromeActivity() {
    c.chromeAuto.noteActivity();
  }

  // 控制栏是覆盖层：显隐只切换浮层，正文视口尺寸不变，因此这里不重新分页。
  async function setControlsVisible(visible) {
    if (d.getControlsVisible() === visible) return;
    d.setControlsVisible(visible);
    if (visible) noteChromeActivity();
  }

  async function toggleControls() {
    await setControlsVisible(!d.getControlsVisible());
  }

  function onChromePointer(e) {
    if (d.getControlsVisible()) {
      // 只在鼠标真正移到控制栏上时续时，翻页/滚动时走过的正文不算。
      // 否则滚轮阅读、键盘翻页会让控制栏一直盖在正文上。
      const target = e.target instanceof Element ? e.target : null;
      if (target && target.closest('.rd-bar, .rd-pager')) noteChromeActivity();
      return;
    }
    if (e.pointerType && e.pointerType !== 'mouse' && e.pointerType !== 'pen') return;
    if (e.clientY <= 64 || e.clientY >= window.innerHeight - 80) void setControlsVisible(true);
  }

  function close() {
    c.auto.stop();
    c.progress.flushSave();
    c.stats.flush(true);
    d.dispatch('close');
  }

  function openExport() {
    d.setShowExport(true);
  }

  return {
    toggleToc, togglePanel, toggleBookmarks, toggleBookSearch, openJump, openExport,
    changeMode, goPrevChapter, goNextChapter, noteChromeActivity, setControlsVisible,
    toggleControls, onChromePointer, showToast, close,
  };
}
