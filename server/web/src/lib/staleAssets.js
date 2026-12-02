// 部署新版本后，已经打开的旧页面仍在引用上一版带哈希的 chunk/CSS。
// `vite build` 会清空 dist，旧文件 404，动态 import 就会报
// “Unable to preload CSS …”或“Failed to fetch dynamically imported module …”。
// 这种情况下整页刷新一次即可拿到新 index.html；这里带 15 秒防抖，
// 避免真的是服务端缺文件时无限刷新。
const RELOAD_KEY = 'oread_stale_asset_reload_at';
const RELOAD_WINDOW_MS = 15000;

const STALE_RE =
  /Failed to fetch dynamically imported module|Importing a module script failed|Unable to preload CSS|error loading dynamically imported module/i;

let lastReloadAt = 0;

export function isStaleAssetError(err) {
  const text =
    typeof err === 'string' ? err : String((err && (err.message || err)) || '');
  return STALE_RE.test(text);
}

/// 返回 true 表示已经触发整页刷新；false 表示刚刚刷过，调用方应展示错误。
export function reloadForStaleAssets(now = Date.now()) {
  let last = lastReloadAt;
  try {
    last = Math.max(last, Number(sessionStorage.getItem(RELOAD_KEY)) || 0);
  } catch {
    /* sessionStorage 不可用时只靠模块内时间戳防抖 */
  }
  if (last && now - last < RELOAD_WINDOW_MS) return false;
  lastReloadAt = now;
  try {
    sessionStorage.setItem(RELOAD_KEY, String(now));
  } catch {
    /* ignore */
  }
  if (typeof location !== 'undefined' && typeof location.reload === 'function') {
    location.reload();
    return true;
  }
  return false;
}
