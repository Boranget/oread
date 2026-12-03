import { writable } from 'svelte/store';

// 全局确认/提示框。组件只负责展示，调用方 await 拿到布尔结果，
// 避免使用浏览器原生 confirm/alert（样式不可控、会阻塞渲染线程）。
const current = writable(null);

export const dialogState = { subscribe: current.subscribe };

let seq = 0;

function open(options) {
  return new Promise((resolve) => {
    const id = ++seq;
    // 同一时间只保留一个对话框：后来的请求让前一个按「取消」结束。
    let previous = null;
    current.update((v) => {
      previous = v;
      return {
        id,
        kind: options.kind === 'alert' ? 'alert' : 'confirm',
        title: options.title || '',
        message: options.message || '',
        confirmText: options.confirmText || (options.kind === 'alert' ? '知道了' : '确定'),
        cancelText: options.cancelText || '取消',
        danger: !!options.danger,
        details: Array.isArray(options.details) ? options.details : [],
        resolve,
      };
    });
    if (previous) previous.resolve(false);
  });
}

/** 确认框：返回 true / false。可传字符串作为正文。 */
export function confirmDialog(options) {
  const opts = typeof options === 'string' ? { message: options } : options || {};
  return open(opts);
}

/** 提示框：只有一个按钮，始终返回 true。 */
export function alertDialog(options) {
  const opts = typeof options === 'string' ? { message: options } : options || {};
  return open({ ...opts, kind: 'alert' }).then(() => true);
}

/** 由 DialogHost 调用：关闭指定对话框并返回结果。 */
export function settleDialog(id, ok) {
  let pending = null;
  current.update((v) => {
    if (!v || v.id !== id) return v;
    pending = v;
    return null;
  });
  if (pending) pending.resolve(!!ok);
}
