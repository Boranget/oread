// 漫画阅读器的图片 objectURL 缓存：单页模式最多保留 6 张，超出按插入顺序回收。
// 纯模块（不碰 DOM 之外的东西），便于 node --test 直接覆盖；回收失败不影响淘汰流程。
export function createComicImageCache({
  max = 6,
  revoke = (url) => {
    try {
      URL.revokeObjectURL(url);
    } catch {
      /* ignore */
    }
  },
} = {}) {
  const cache = new Map();

  function drop(rec) {
    try {
      revoke(rec && rec.objectUrl);
    } catch {
      /* 回收抛错只丢这一张，不打断后续淘汰 */
    }
  }

  return {
    has: (src) => cache.has(src),
    get: (src) => cache.get(src),
    // 保留原有淘汰语义：超过上限时删最旧；若最旧恰好是刚插入的 src 则停止。
    put(src, rec) {
      cache.set(src, rec);
      while (cache.size > max) {
        const first = cache.keys().next().value;
        if (first === src) break;
        const old = cache.get(first);
        cache.delete(first);
        drop(old);
      }
    },
    // delete 不回收 objectURL（与拆分前行为一致）。
    delete: (src) => cache.delete(src),
    clear() {
      for (const rec of cache.values()) drop(rec);
      cache.clear();
    },
    values: () => cache.values(),
    keys: () => cache.keys(),
    get size() {
      return cache.size;
    },
  };
}
