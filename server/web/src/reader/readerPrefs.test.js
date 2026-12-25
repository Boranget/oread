import test from 'node:test';
import assert from 'node:assert/strict';
import { loadReaderPrefs, saveReaderPref } from './readerPrefs.js';

function memoryStorage(initial = {}) {
  const map = new Map(Object.entries(initial));
  return {
    map,
    getItem(k) {
      return map.has(k) ? map.get(k) : null;
    },
    setItem(k, v) {
      map.set(k, String(v));
    },
  };
}

test('空存储返回默认值', () => {
  assert.deepEqual(loadReaderPrefs(memoryStorage()), {
    readMode: 'scroll',
    turnAnimation: 'on',
    brightness: 100,
    zhMode: 'off',
    autoSpeed: 3,
    spread: 'auto',
  });
});

test('非法枚举回退，数值被夹到范围内', () => {
  const s = memoryStorage({
    oread_read_mode: 'bogus',
    oread_brightness: '250',
    oread_zh_mode: 'x',
    oread_auto_speed: '0',
    oread_spread: 'both',
  });
  assert.deepEqual(loadReaderPrefs(s), {
    readMode: 'scroll',
    turnAnimation: 'on',
    brightness: 100,
    zhMode: 'off',
    autoSpeed: 1,
    spread: 'auto',
  });
});

test('合法值原样读出', () => {
  const s = memoryStorage({
    oread_read_mode: 'paged',
    oread_turn_animation: 'off',
    oread_brightness: '42',
    oread_zh_mode: 't',
    oread_auto_speed: '7',
    oread_spread: 'on',
  });
  assert.deepEqual(loadReaderPrefs(s), {
    readMode: 'paged',
    turnAnimation: 'off',
    brightness: 42,
    zhMode: 't',
    autoSpeed: 7,
    spread: 'on',
  });
});

test('saveReaderPref 写标准 key，未知名字忽略', () => {
  const s = memoryStorage();
  saveReaderPref('readMode', 'fade', s);
  saveReaderPref('brightness', 30, s);
  saveReaderPref('nope', 'x', s);
  assert.equal(s.getItem('oread_read_mode'), 'fade');
  assert.equal(s.getItem('oread_brightness'), '30');
  assert.equal(s.map.size, 2);
});

test('storage 抛错时不抛出', () => {
  const broken = {
    getItem() {
      throw new Error('denied');
    },
    setItem() {
      throw new Error('denied');
    },
  };
  assert.doesNotThrow(() => loadReaderPrefs(broken));
  assert.doesNotThrow(() => saveReaderPref('readMode', 'paged', broken));
  assert.equal(loadReaderPrefs(broken).readMode, 'scroll');
});
