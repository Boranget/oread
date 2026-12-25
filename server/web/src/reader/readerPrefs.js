// 阅读器本机偏好（不上传账号）：阅读模式、翻页动画、亮度、字形、自动速度、跨页。
//
// 键名、默认值与取值范围集中在这里，Reader 与设置页只通过这些函数读写，
// 避免同一个 key 在多个组件里各自 `localStorage.setItem` 导致默认值漂移。

export const READ_MODES = ['scroll', 'paged', 'fade'];
export const ZH_MODES = ['off', 's', 't'];
export const SPREAD_MODES = ['auto', 'on', 'off'];
// 翻页动画是否播放：设备偏好，不同设备可以不同，所以只存本机。
export const TURN_ANIMATION = ['on', 'off'];

const KEYS = {
  readMode: 'oread_read_mode',
  turnAnimation: 'oread_turn_animation',
  brightness: 'oread_brightness',
  zhMode: 'oread_zh_mode',
  autoSpeed: 'oread_auto_speed',
  spread: 'oread_spread',
};

function resolveStorage(storage) {
  if (storage) return storage;
  try {
    return typeof localStorage === 'undefined' ? null : localStorage;
  } catch {
    return null;
  }
}

function readRaw(storage, key) {
  try {
    return storage ? storage.getItem(key) : null;
  } catch {
    return null;
  }
}

function writeRaw(storage, key, value) {
  try {
    if (storage) storage.setItem(key, String(value));
  } catch {
    /* 隐私模式/配额不足时忽略，阅读继续用内存值 */
  }
}

function pick(raw, allowed, fallback) {
  return allowed.includes(raw) ? raw : fallback;
}

function clampNum(raw, fallback, min, max) {
  const n = Number(raw);
  if (raw === null || raw === '' || !Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, n));
}

// 一次性读出所有本机偏好；storage 可注入便于单测。
export function loadReaderPrefs(storage) {
  const s = resolveStorage(storage);
  return {
    readMode: pick(readRaw(s, KEYS.readMode), READ_MODES, 'scroll'),
    turnAnimation: pick(readRaw(s, KEYS.turnAnimation), TURN_ANIMATION, 'on'),
    brightness: clampNum(readRaw(s, KEYS.brightness), 100, 0, 100),
    zhMode: pick(readRaw(s, KEYS.zhMode), ZH_MODES, 'off'),
    autoSpeed: clampNum(readRaw(s, KEYS.autoSpeed), 3, 1, 10),
    spread: pick(readRaw(s, KEYS.spread), SPREAD_MODES, 'auto'),
  };
}

// 保存单个偏好；未知名字直接忽略，避免拼写错误写进无关 key。
export function saveReaderPref(name, value, storage) {
  const key = KEYS[name];
  if (!key) return;
  writeRaw(resolveStorage(storage), key, value);
}
