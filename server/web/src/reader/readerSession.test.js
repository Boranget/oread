import test from 'node:test';
import assert from 'node:assert/strict';
import { createToastTimer, createProgressSaver, keyAction, resolveStartChapter } from './readerSession.js';

function fakeClock() {
  const timers = [];
  return {
    timers,
    schedule(fn, ms) {
      timers.push({ fn, ms, cancelled: false });
      return timers.length;
    },
    cancel(id) {
      if (timers[id - 1]) timers[id - 1].cancelled = true;
    },
    runAll() {
      for (const t of timers) if (!t.cancelled) t.fn();
    },
  };
}

test('Toast 显示后按 duration 自动清空', () => {
  let msg = '';
  const clock = fakeClock();
  const toast = createToastTimer({
    set: (m) => (msg = m),
    duration: 1200,
    schedule: clock.schedule,
    cancel: clock.cancel,
  });
  toast.show('已到最后一页');
  assert.equal(msg, '已到最后一页');
  assert.equal(clock.timers[0].ms, 1200);
  clock.runAll();
  assert.equal(msg, '');
});

test('Toast 连续显示会取消上一个计时器', () => {
  let msg = '';
  const clock = fakeClock();
  const toast = createToastTimer({
    set: (m) => (msg = m),
    duration: 1000,
    schedule: clock.schedule,
    cancel: clock.cancel,
  });
  toast.show('a');
  toast.show('b');
  assert.equal(msg, 'b');
  assert.equal(clock.timers[0].cancelled, true);
  clock.runAll();
  assert.equal(msg, '');
});

test('Toast clear 立即清空且不再自动回调', () => {
  let msg = 'x';
  const clock = fakeClock();
  const toast = createToastTimer({
    set: (m) => (msg = m),
    schedule: clock.schedule,
    cancel: clock.cancel,
  });
  toast.show('y');
  toast.clear();
  assert.equal(msg, 'y');
  assert.equal(clock.timers[0].cancelled, true);
  clock.runAll();
  assert.equal(msg, 'y');
});

test('进度节流：interval 内不重复提交，force 立即提交', () => {
  const calls = [];
  let now = 1000;
  const saver = createProgressSaver({
    save: (payload, keepalive) => calls.push({ payload, keepalive }),
    interval: 30000,
    now: () => now,
  });
  assert.equal(saver.save({ p: 1 }), true);
  assert.equal(saver.save({ p: 2 }), false);
  now += 29999;
  assert.equal(saver.save({ p: 3 }), false);
  now += 1;
  assert.equal(saver.save({ p: 4 }), true);
  assert.equal(saver.save({ p: 5 }, { force: true, keepalive: true }), true);
  assert.deepEqual(
    calls.map((c) => c.payload.p),
    [1, 4, 5]
  );
  assert.equal(calls[2].keepalive, true);
});

test('进度保存失败被吞掉，不抛给调用方', async () => {
  const saver = createProgressSaver({
    save: () => {
      throw new Error('network');
    },
    now: () => 0,
  });
  assert.doesNotThrow(() => saver.save({}, { force: true }));
  await new Promise((r) => setImmediate(r));
});

test('目录按 index 排序，进度还原章节与比例', () => {
  const toc = [
    { index: 2, url: 'c' },
    { index: 0, url: 'a' },
    { index: 1, url: 'b' },
  ];
  const out = resolveStartChapter(toc, { chapter_index: 2, position: 0.4 });
  assert.deepEqual(
    out.chapters.map((c) => c.url),
    ['a', 'b', 'c']
  );
  assert.equal(out.start, 2);
  assert.equal(out.ratio, 0.4);
});

test('进度缺失/越界时回到第一章，字符偏移按章首', () => {
  const toc = [{ index: 0 }, { index: 1 }];
  assert.equal(resolveStartChapter(toc, null).start, 0);
  assert.equal(resolveStartChapter(toc, { chapter_index: 99, position: 0 }).start, 1);
  assert.equal(resolveStartChapter(toc, { chapter_index: 0, position: 128 }).ratio, 0);
  assert.equal(resolveStartChapter([], null).start, -1);
});

test('skipVolume 从卷标题跳到下一可读章', () => {
  const toc = [
    { index: 0, is_volume: true },
    { index: 1 },
    { index: 2 },
  ];
  const out = resolveStartChapter(toc, { chapter_index: 0, position: 0 }, { skipVolume: true });
  assert.equal(out.start, 1);
});

test('键盘映射两端一致', () => {
  assert.equal(keyAction('ArrowRight'), 'next');
  assert.equal(keyAction('PageDown'), 'next');
  assert.equal(keyAction(' '), 'next');
  assert.equal(keyAction('ArrowLeft'), 'prev');
  assert.equal(keyAction('PageUp'), 'prev');
  assert.equal(keyAction('Escape'), 'escape');
  assert.equal(keyAction('a'), '');
});
