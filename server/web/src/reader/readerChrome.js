// 阅读器侧栏/弹层：同一时间只允许一个。
//
// 之前用 showToc/showPanel/showBookmarks/showSearch/showJump 五个布尔，
// 每打开一个都要手动把其余四个置 false，漏一处就会叠层。这里收敛为单个
// active 名称，组件只保留一个 `panel` 变量，其余 showXxx 由它派生。

export const PANELS = ['toc', 'panel', 'bookmarks', 'search', 'jump'];

export function isPanel(active, name) {
  return active === name;
}

// 点击同一个入口关闭，点另一个入口切换过去。
export function togglePanel(active, name) {
  if (!PANELS.includes(name)) return active;
  return active === name ? '' : name;
}

// 关闭指定面板；关的不是当前面板时保持原状。
export function closePanel(active, name) {
  return active === name ? '' : active;
}

// 是否有任意面板打开（不含导出等独立弹窗）。
export function anyPanelOpen(active) {
  return PANELS.includes(active);
}

// 控制栏自动隐藏：面板打开、自动滚动或仍有文本选区时保持可见。
// 计时器由模块持有，组件只提供当前状态与「设可见」回调。
export function createChromeAutoHide({
  isPanelOpen = () => false,
  isAutoOn = () => false,
  isVisible = () => true,
  setVisible = () => {},
  hasSelection = () => false,
  // 留出从页面中间移到大按钮的时间；太短会让手机上的控制栏还没点到就收起。
  delay = 2800,
  schedule = (fn, ms) => setTimeout(fn, ms),
  cancel = (id) => clearTimeout(id),
} = {}) {
  let timer = null;

  function clear() {
    if (timer !== null) cancel(timer);
    timer = null;
  }

  function scheduleHide() {
    clear();
    timer = schedule(() => {
      timer = null;
      if (!isVisible() || isPanelOpen() || isAutoOn()) return;
      // 用户正在选中文字时不要收起控制栏，稍后再试。
      if (hasSelection()) {
        scheduleHide();
        return;
      }
      setVisible(false);
    }, delay);
  }

  function noteActivity() {
    if (isVisible() && !isPanelOpen() && !isAutoOn()) scheduleHide();
  }

  return { schedule: scheduleHide, clear, noteActivity };
}

