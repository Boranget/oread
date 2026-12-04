import test from 'node:test';
import assert from 'node:assert/strict';
import { createLayoutController } from './readerLayout.js';

function makeLayout(overrides = {}) {
  const st = {
    font: 18,
    lineHeight: 1.75,
    width: 'normal',
    fontFamily: 'serif',
    theme: 'light',
    spread: 'auto',
    zh: false,
    brightness: 80,
    autoSpeed: 3,
    readMode: 'paged',
    paged: true,
    autoOn: false,
    scrollEl: { id: 'scroll' },
    winW: 0,
    layoutWrites: [],
    prefs: [],
    settings: [],
    cancelTurns: 0,
    scheduleAuto: 0,
    reflows: 0,
    themeApplied: [],
    themePersisted: [],
  };
  const ctl = createLayoutController({
    clamp: (v, lo, hi) => Math.min(Math.max(v, lo), hi),
    reflowKeepingPlace: async (mutate) => {
      st.reflows += 1;
      mutate();
    },
    saveSettings: async (payload) => st.settings.push(payload),
    widthPxFromId: (id) => (id === 'wide' ? 1200 : 780),
    fontServerValue: (f) => `srv-${f}`,
    writeLocalLayout: (w, f) => st.layoutWrites.push([w, f]),
    widthOptions: [{ id: 'normal' }, { id: 'wide' }],
    fontStacks: { serif: 'Georgia', sans: 'Inter' },
    applyTheme: (t) => {
      st.themeApplied.push(t);
      return t;
    },
    persistTheme: async (t) => st.themePersisted.push(t),
    savePref: (k, v) => st.prefs.push([k, v]),
    cancelTurns: () => (st.cancelTurns += 1),
    scheduleAuto: () => (st.scheduleAuto += 1),
    getFont: () => st.font,
    setFont: (v) => (st.font = v),
    getLineHeight: () => st.lineHeight,
    setLineHeight: (v) => (st.lineHeight = v),
    getWidth: () => st.width,
    setWidth: (v) => (st.width = v),
    getFontFamily: () => st.fontFamily,
    setFontFamily: (v) => (st.fontFamily = v),
    setTheme: (v) => (st.theme = v),
    setSpreadMode: (v) => (st.spread = v),
    setZhMode: (v) => (st.zh = v),
    setBrightness: (v) => (st.brightness = v),
    setAutoSpeed: (v) => (st.autoSpeed = v),
    getReadMode: () => st.readMode,
    getIsPaged: () => st.paged,
    getAutoOn: () => st.autoOn,
    getScrollEl: () => st.scrollEl,
    setWinW: (v) => (st.winW = v),
    getWindowWidth: () => 1440,
    saveDelay: 5,
    resizeDelay: 5,
    ...overrides,
  });
  return { st, ctl };
}

test('stepFont 只改字号并在 12..30 之间钳位', async () => {
  const { st, ctl } = makeLayout();
  await ctl.stepFont(1);
  assert.equal(st.font, 19);
  st.font = 30;
  await ctl.stepFont(5);
  assert.equal(st.font, 30);
  st.font = 12;
  await ctl.stepFont(-3);
  assert.equal(st.font, 12);
  assert.equal(st.reflows, 3);
});

test('stepLine 按 0.1 取整并在 1.2..2.6 之间钳位', async () => {
  const { st, ctl } = makeLayout();
  await ctl.stepLine(0.1);
  assert.equal(st.lineHeight, 1.9);
  st.lineHeight = 2.55;
  await ctl.stepLine(0.1);
  assert.equal(st.lineHeight, 2.6);
  st.lineHeight = 1.2;
  await ctl.stepLine(-0.5);
  assert.equal(st.lineHeight, 1.2);
});

test('setWidth 非法值直接返回，合法值先写本机再重排', async () => {
  const { st, ctl } = makeLayout();
  await ctl.setWidth('huge');
  assert.deepEqual(st.layoutWrites, []);
  assert.equal(st.reflows, 0);
  assert.equal(st.width, 'normal');
  await ctl.setWidth('wide');
  assert.deepEqual(st.layoutWrites, [['wide', 'serif']]);
  assert.equal(st.width, 'wide');
});

test('setFontFamily 未注册字体忽略', async () => {
  const { st, ctl } = makeLayout();
  await ctl.setFontFamily('comic');
  assert.equal(st.fontFamily, 'serif');
  await ctl.setFontFamily('sans');
  assert.deepEqual(st.layoutWrites, [['normal', 'sans']]);
  assert.equal(st.fontFamily, 'sans');
});

test('setSpread 先取消翻页队列再重排并持久化', async () => {
  const { st, ctl } = makeLayout();
  await ctl.setSpread('off');
  assert.equal(st.cancelTurns, 1);
  assert.equal(st.spread, 'off');
  assert.deepEqual(st.prefs, [['spread', 'off']]);
  await ctl.setSpread('invalid');
  assert.equal(st.spread, 'off');
});

test('亮度与自动速度钳位后写入本机偏好', async () => {
  const { st, ctl } = makeLayout();
  ctl.setBrightness(150);
  assert.equal(st.brightness, 100);
  ctl.setBrightness(-20);
  assert.equal(st.brightness, 0);
  ctl.setAutoSpeed(99);
  assert.equal(st.autoSpeed, 10);
  assert.deepEqual(st.prefs, [
    ['brightness', 100],
    ['brightness', 0],
    ['autoSpeed', 10],
  ]);
  assert.equal(st.scheduleAuto, 0);
});

test('自动速度在自动翻页开启且分页模式下重新排期', async () => {
  const { st, ctl } = makeLayout();
  st.autoOn = true;
  ctl.setAutoSpeed(5);
  assert.equal(st.scheduleAuto, 1);
  st.paged = false;
  ctl.setAutoSpeed(6);
  assert.equal(st.scheduleAuto, 1);
});

test('queueSettingsSave 防抖成一次并带上服务端字段', async () => {
  const { st, ctl } = makeLayout();
  ctl.queueSettingsSave();
  ctl.queueSettingsSave();
  await new Promise((r) => setTimeout(r, 30));
  assert.equal(st.settings.length, 1);
  assert.deepEqual(st.settings[0], {
    font_size: 18,
    line_height: 1.75,
    read_mode: 'paged',
    page_width: 780,
    font_family: 'srv-serif',
  });
});

test('onResize 无滚动容器时不重排，有则按窗口宽重排', async () => {
  const { st, ctl } = makeLayout();
  st.scrollEl = null;
  ctl.onResize();
  await new Promise((r) => setTimeout(r, 25));
  assert.equal(st.reflows, 0);
  st.scrollEl = { id: 'scroll' };
  ctl.onResize();
  await new Promise((r) => setTimeout(r, 25));
  assert.equal(st.reflows, 1);
  assert.equal(st.winW, 1440);
});

test('dispose 后定时器不再触发', async () => {
  const { st, ctl } = makeLayout();
  ctl.queueSettingsSave();
  ctl.onResize();
  ctl.dispose();
  await new Promise((r) => setTimeout(r, 30));
  assert.equal(st.settings.length, 0);
  assert.equal(st.reflows, 0);
});
