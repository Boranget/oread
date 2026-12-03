// 阅读会话的通用部分：Toast、进度节流、目录/进度恢复、键盘映射。
//
// 文字阅读器（Reader.svelte）与漫画阅读器（ComicReader.svelte）共用这些
// 与渲染无关的逻辑；各自的页模型（文字分页 vs 图片页）仍由组件实现。
// 抽成纯函数/工厂便于 node --test 回归。

import { clampPos, sibling } from './readerMath.js';

// 目录按后端 index 排序；缺失 index 的条目按 0 处理，保持稳定顺序。
export function sortChapters(list) {
  if (!Array.isArray(list)) return [];
  return list
    .slice()
    .sort((a, b) => (Number(a && a.index) || 0) - (Number(b && b.index) || 0));
}

// 从目录 + 已保存进度算出「从哪一章、章内哪个比例」开始。
// position 约定为 0..1；来自其他客户端的字符偏移（>1）按章首处理。
export function resolveStartChapter(chapters, progress, { skipVolume = false } = {}) {
  const list = sortChapters(chapters);
  if (!list.length) return { chapters: list, start: -1, ratio: 0 };
  const raw = progress ? Number(progress.chapter_index) : 0;
  let start = clampPos(Number.isFinite(raw) ? raw : 0, list.length);
  if (skipVolume && list[start] && list[start].is_volume) {
    const next = sibling(start, 1, list);
    if (next >= 0) start = next;
  }
  const pos = progress ? Number(progress.position) : 0;
  const ratio = pos > 0 && pos <= 1 ? pos : 0;
  return { chapters: list, start, ratio };
}

// 键盘动作映射：两个阅读器共用同一套键位，避免行为分叉。
export function keyAction(key) {
  if (key === 'ArrowRight' || key === 'PageDown' || key === ' ') return 'next';
  if (key === 'ArrowLeft' || key === 'PageUp') return 'prev';
  if (key === 'Escape') return 'escape';
  return '';
}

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
