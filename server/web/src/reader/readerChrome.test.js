import test from 'node:test';
import assert from 'node:assert/strict';
import { anyPanelOpen, closePanel, createChromeAutoHide, isPanel, togglePanel } from './readerChrome.js';

test('togglePanel 打开另一个面板时切换过去', () => {
  assert.equal(togglePanel('', 'toc'), 'toc');
  assert.equal(togglePanel('toc', 'search'), 'search');
});

test('togglePanel 点击当前面板会关闭', () => {
  assert.equal(togglePanel('toc', 'toc'), '');
});

test('togglePanel 忽略未知面板名', () => {
  assert.equal(togglePanel('toc', 'bogus'), 'toc');
  assert.equal(togglePanel('', ''), '');
});

test('closePanel 只关闭匹配的面板', () => {
  assert.equal(closePanel('toc', 'toc'), '');
  assert.equal(closePanel('toc', 'search'), 'toc');
});

test('isPanel / anyPanelOpen', () => {
  assert.equal(isPanel('jump', 'jump'), true);
  assert.equal(isPanel('jump', 'toc'), false);
  assert.equal(anyPanelOpen('bookmarks'), true);
  assert.equal(anyPanelOpen(''), false);
  assert.equal(anyPanelOpen('export'), false);
});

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
    run(id) {
      const t = timers[id - 1];
      if (t && !t.cancelled) t.fn();
    },
  };
}

test('自动隐藏默认留 2.8 秒操作时间', () => {
  const clock = fakeClock();
  const chrome = createChromeAutoHide({ schedule: clock.schedule, cancel: clock.cancel });
  chrome.schedule();
  assert.equal(clock.timers[0].ms, 2800);
});

test('自动隐藏：无操作后收起控制栏', () => {
  const clock = fakeClock();
  let visible = true;
  const chrome = createChromeAutoHide({
    isVisible: () => visible,
    setVisible: (v) => (visible = v),
    delay: 1000,
    schedule: clock.schedule,
    cancel: clock.cancel,
  });
  chrome.schedule();
  assert.equal(clock.timers[0].ms, 1000);
  clock.run(1);
  assert.equal(visible, false);
});

test('自动隐藏：面板打开/自动滚动/选中文字时保持可见', () => {
  const clock = fakeClock();
  let visible = true;
  let panel = true;
  let selected = false;
  const chrome = createChromeAutoHide({
    isPanelOpen: () => panel,
    isVisible: () => visible,
    setVisible: (v) => (visible = v),
    hasSelection: () => selected,
    delay: 10,
    schedule: clock.schedule,
    cancel: clock.cancel,
  });
  chrome.schedule();
  clock.run(1);
  assert.equal(visible, true, '面板打开时不能收起');

  panel = false;
  selected = true;
  chrome.schedule();
  clock.run(2);
  assert.equal(visible, true, '有选区时延后收起');
  assert.equal(clock.timers.length, 3, '应重新排一次计时器');

  selected = false;
  clock.run(3);
  assert.equal(visible, false);
});

test('noteActivity 只在可见且无面板时排计时器', () => {
  const clock = fakeClock();
  let visible = true;
  let panel = false;
  const chrome = createChromeAutoHide({
    isPanelOpen: () => panel,
    isVisible: () => visible,
    setVisible: (v) => (visible = v),
    schedule: clock.schedule,
    cancel: clock.cancel,
  });
  chrome.noteActivity();
  assert.equal(clock.timers.length, 1);
  panel = true;
  chrome.noteActivity();
  assert.equal(clock.timers.length, 1);
  panel = false;
  visible = false;
  chrome.noteActivity();
  assert.equal(clock.timers.length, 1);
});
