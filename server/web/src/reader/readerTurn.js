// 仿真翻页的连翻节奏。
//
// 单次翻页 480ms：620ms 在纸页落定前会有明显的等待感。用户连续按键时，如果还按固定时长排队播放，
// 动画会越积越多，手停了页面还在慢慢翻。这里做两件事：
//   1. 按最近的输入频率缩短后续动画；
//   2. 待翻页数较多时，一次动画跨多页，把积压快速消费掉。
// 返回值只描述“上限”，调用方仍需用 min(|backlog|, step) 保证不会翻过头。

const DURATIONS = [480, 380, 300, 240, 190, 150];

// 单页覆盖翻页比仿真轻，节奏也更接近网文阅读器：一次约 260ms。
// 连翻时同样逐步缩短，不把按键积压拖成一长串慢动画。
const COVER_DURATIONS = [260, 220, 180, 150, 130, 110];

function durationFor(ladder, backlog, burst, reducedMotion) {
  if (reducedMotion) return 1;
  const urgency = Math.min(6, Math.max(1, Math.abs(Number(backlog) || 0), Number(burst) || 0));
  return ladder[urgency - 1];
}

// backlog：相对已提交页的待翻页数，可为负；burst：最近一小段时间内的输入次数。
// reducedMotion 为真时直接返回 1ms，和 CSS 的 prefers-reduced-motion 保持一致。
export function turnDuration(backlog, burst = 0, reducedMotion = false) {
  return durationFor(DURATIONS, backlog, burst, reducedMotion);
}

// 单页覆盖滑动（paged 模式的默认翻页）时长。
export function coverDuration(backlog, burst = 0, reducedMotion = false) {
  return durationFor(COVER_DURATIONS, backlog, burst, reducedMotion);
}

// 一次动画最多跨几页。数字刻意保守：2 页时并成一翻，3~5 页时三页一翻，
// 更多时五页/七页一翻，既不会让用户觉得“按了没反应”，也不会跳过太多内容。
export function turnStep(backlog) {
  const n = Math.abs(Number(backlog) || 0);
  if (n >= 9) return 7;
  if (n >= 6) return 5;
  if (n >= 3) return 3;
  if (n >= 2) return 2;
  return 1;
}
