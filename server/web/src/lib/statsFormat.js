// 阅读统计的展示格式与空态判定；Stats 页与「我的」内嵌卡片共用。

export function fmtDuration(sec) {
  const s = Math.max(0, Number(sec) || 0);
  if (s < 60) return s ? `${s} 秒` : '0';
  const min = Math.round(s / 60);
  if (min < 60) return `${min} 分钟`;
  const h = Math.floor(min / 60);
  const m = min % 60;
  return m ? `${h} 小时 ${m} 分` : `${h} 小时`;
}

export function fmtChars(n) {
  const v = Math.max(0, Number(n) || 0);
  if (v >= 10000) return (v / 10000).toFixed(1) + ' 万字';
  return v.toLocaleString('zh-CN') + ' 字';
}

export function hasReadingStats(overview) {
  if (!overview) return false;
  return (
    Number(overview.total_seconds) > 0 ||
    (Array.isArray(overview.daily) && overview.daily.length > 0) ||
    (Array.isArray(overview.books) && overview.books.length > 0)
  );
}
