import test from 'node:test';
import assert from 'node:assert/strict';
import {
  TURN_COVER,
  TURN_FLIP,
  TURN_NONE,
  turnDurationFor,
  turnKind,
  turnPlan,
} from './readerTurnPlan.js';

test('turnKind：滚动直接换页，单页 paged 覆盖，仿真 3D，双页直接换页', () => {
  assert.equal(turnKind({ paged: false }), TURN_NONE);
  assert.equal(turnKind({ paged: true, spread: false }), TURN_COVER);
  assert.equal(turnKind({ paged: true, fade: true, spread: false }), TURN_FLIP);
  assert.equal(turnKind({ paged: true, fade: true, spread: true }), TURN_FLIP);
  assert.equal(turnKind({ paged: true, spread: true }), TURN_NONE);
});

test('turnPlan：关闭动画后一律直接换页，不等待绘制', () => {
  for (const opts of [
    { paged: true, spread: false },
    { paged: true, fade: true },
    { paged: true, spread: true },
  ]) {
    const plan = turnPlan({ ...opts, animate: false });
    assert.equal(plan.kind, TURN_NONE);
    assert.equal(plan.duration, 0);
    assert.equal(plan.waitPaint, false);
  }
});

test('turnPlan：覆盖默认 260ms，连翻缩短，减少动效 1ms', () => {
  const one = turnPlan({ paged: true, spread: false, backlog: 1, burst: 1 });
  assert.equal(one.kind, TURN_COVER);
  assert.equal(one.duration, 260);
  assert.equal(one.waitPaint, true);

  const many = turnPlan({ paged: true, spread: false, backlog: 6, burst: 6 });
  assert.equal(many.duration, 110);

  const reduced = turnPlan({ paged: true, spread: false, reducedMotion: true });
  assert.equal(reduced.duration, 1);
});

test('turnPlan：仿真沿用 480ms 阶梯，滚动模式没有动画层', () => {
  assert.equal(turnPlan({ paged: true, fade: true, backlog: 1, burst: 1 }).duration, 480);
  assert.equal(turnPlan({ paged: true, fade: true, backlog: 6, burst: 6 }).duration, 150);
  const scroll = turnPlan({ paged: false, backlog: 3, burst: 3 });
  assert.equal(scroll.kind, TURN_NONE);
  assert.equal(scroll.duration, 0);
  assert.equal(scroll.waitPaint, false);
});

test('turnDurationFor：未知 kind 返回 0', () => {
  assert.equal(turnDurationFor(TURN_NONE, 3, 3), 0);
  assert.equal(turnDurationFor('bogus', 3, 3), 0);
});
