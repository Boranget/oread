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

// 是否有任意面板打开（不含导出/编辑器等独立弹窗）。
export function anyPanelOpen(active) {
  return PANELS.includes(active);
}
