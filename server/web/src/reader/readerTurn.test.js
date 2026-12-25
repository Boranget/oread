import test from 'node:test';
import assert from 'node:assert/strict';
import { coverDuration, turnDuration, turnStep } from './readerTurn.js';

test('单次翻页 480ms、只跨一页', () => {
  assert.equal(turnDuration(1, 1), 480);
  assert.equal(turnStep(1), 1);
  assert.equal(turnDuration(0, 0), 480);
});

test('连续按键逐步缩短动画', () => {
  assert.equal(turnDuration(2, 2), 380);
  assert.equal(turnDuration(3, 3), 300);
  assert.equal(turnDuration(4, 4), 240);
  assert.equal(turnDuration(5, 5), 190);
  assert.equal(turnDuration(6, 6), 150);
  // 再快也停在最短档，避免动画短到看不见
  assert.equal(turnDuration(20, 20), 150);
});

test('待翻页数优先于输入次数，取两者较大值', () => {
  assert.equal(turnDuration(4, 1), 240);
  assert.equal(turnDuration(1, 4), 240);
});

test('backlog 为负时按绝对值处理', () => {
  assert.equal(turnDuration(-4, -4), 240);
  assert.equal(turnStep(-4), 3);
});

test('连翻时一次动画合并多页，但不会超过待翻页数', () => {
  assert.equal(turnStep(2), 2);
  assert.equal(turnStep(3), 3);
  assert.equal(turnStep(4), 3);
  assert.equal(turnStep(5), 3);
  assert.equal(turnStep(6), 5);
  assert.equal(turnStep(8), 5);
  assert.equal(turnStep(9), 7);
  assert.equal(turnStep(30), 7);
  for (let n = 1; n <= 30; n += 1) {
    assert.ok(turnStep(n) <= n, `step(${n}) 不应超过待翻页数`);
  }
});

test('单页覆盖翻页默认 260ms，连翻逐步缩短', () => {
  assert.equal(coverDuration(1, 1), 260);
  assert.equal(coverDuration(2, 2), 220);
  assert.equal(coverDuration(20, 20), 110);
  assert.equal(coverDuration(undefined, undefined), 260);
  assert.equal(coverDuration(1, 1, true), 1);
});

test('reduced motion 直接使用 1ms', () => {
  assert.equal(turnDuration(1, 1, true), 1);
  assert.equal(turnDuration(20, 20, true), 1);
});

test('非法输入不会产生 NaN', () => {
  assert.equal(turnDuration(undefined, undefined), 480);
  assert.equal(turnStep(undefined), 1);
  assert.equal(turnStep('abc'), 1);
});
