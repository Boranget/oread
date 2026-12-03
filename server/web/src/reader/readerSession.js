// 阅读会话的通用部分：Toast 生命周期与进度节流。
//
// 文字阅读器（Reader.svelte）与漫画阅读器（ComicReader.svelte）共用这些
// 与渲染无关的逻辑；各自的页模型（文字分页 vs 图片页）仍由组件实现。
// 抽成纯函数/工厂便于 node --test 回归。

// Toast：统一「显示后自动消失」的计时器。组件只需把消息写回自己的响应式变量。
export function createToastTimer({
  set,
  duration = 1800,
  schedule = (fn, ms) => setTimeout(fn, ms),
  cancel = (id) => clearTimeout(id),
} = {}) {
  let timer = null;

  function clear() {
    if (timer !== null) cancel(timer);
    timer = null;
  }

  return {
    show(message) {
      set(message);
      clear();
      timer = schedule(() => {
        timer = null;
        set('');
      }, duration);
    },
    clear,
  };
}

// 进度节流：滚动/翻页时只更新内存，满 interval 才写一次后端。
// `force` 用于章节切换、关闭阅读器等必须立即落库的时机。
export function createProgressSaver({
  save,
  interval = 30000,
  now = () => Date.now(),
} = {}) {
  let lastSaveAt = null;

  return {
    // 返回是否真的提交了保存。
    save(payload, { force = false, keepalive = false } = {}) {
      const t = now();
      // 首次保存必须放行；之后才受 interval 约束。
      if (!force && lastSaveAt !== null && t - lastSaveAt < interval) return false;
      lastSaveAt = t;
      try {
        Promise.resolve(save(payload, keepalive)).catch(() => {});
      } catch {
        /* 同步抛错（例如网络层校验失败）同样不能影响阅读 */
      }
      return true;
    },
    get lastSaveAt() {
      return lastSaveAt ?? 0;
    },
  };
}
