// 翻页方案：把「模式 / 单双页 / 动画开关 / 连翻节奏」收成一个纯函数。
//
// 控制器只关心结果：
//   - kind：cover（覆盖滑动）、flip（3D 仿真）、none（直接换页）
//   - duration：本次动画时长；none 为 0
//   - waitPaint：提交底层页带后是否等一帧再撤动画层
//
// 这样新增效果或增加「无动画」时，不再在 readerTurns.js 里散落一串
// getIsFade()/getSpread() 判断；动画细节仍由对应视图组件负责。

import { coverDuration, turnDuration } from './readerTurn.js';

export const TURN_NONE = 'none';
export const TURN_COVER = 'cover';
export const TURN_FLIP = 'flip';

export function turnKind({ paged = false, fade = false, spread = false } = {}) {
  if (!paged) return TURN_NONE;
  if (fade) return TURN_FLIP;
  if (!spread) return TURN_COVER;
  // 双页是一整屏两张纸，没有可对齐的“整页”可以滑，保持直接切换。
  return TURN_NONE;
}

export function turnDurationFor(kind, backlog = 0, burst = 0, reducedMotion = false) {
  if (kind === TURN_FLIP) return turnDuration(backlog, burst, reducedMotion);
  if (kind === TURN_COVER) return coverDuration(backlog, burst, reducedMotion);
  return 0;
}

export function turnPlan({
  paged = false,
  fade = false,
  spread = false,
  animate = true,
  reducedMotion = false,
  backlog = 0,
  burst = 0,
} = {}) {
  const kind = animate ? turnKind({ paged, fade, spread }) : TURN_NONE;
  return {
    kind,
    duration: turnDurationFor(kind, backlog, burst, reducedMotion),
    waitPaint: kind !== TURN_NONE,
  };
}
