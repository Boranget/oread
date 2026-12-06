import test from 'node:test';
import assert from 'node:assert/strict';
import { collectBook, loadLibraryTier } from './readerLibrary.js';

test('loadLibraryTier 返回馆藏层', async () => {
  const api = {
    libraryStatus: async () => ({ items: { 'https://a/1': { tier: 'temp' } } }),
  };
  assert.equal(await loadLibraryTier(api, 'https://a/1'), 'temp');
  assert.equal(await loadLibraryTier(api, ''), '');
});

test('loadLibraryTier 查询失败时返回空，不打断阅读', async () => {
  const api = {
    libraryStatus: async () => {
      throw new Error('offline');
    },
  };
  assert.equal(await loadLibraryTier(api, 'https://a/1'), '');
});

test('collectBook 带上书源与 seed 调 collect 接口', async () => {
  let called = null;
  const api = {
    libraryCollect: async (...args) => {
      called = args;
      return { ok: true };
    },
  };
  const ok = await collectBook(
    api,
    { bookUrl: 'https://a/1', sourceId: 'https://src', name: '书名', bookType: 'text' },
    { name: '种子书名', author: '作者', coverUrl: 'https://a/c.jpg' },
  );
  assert.equal(ok, true);
  assert.equal(called[0], 'https://a/1');
  assert.equal(called[1], 'https://src');
  assert.equal(called[2].name, '种子书名');
  assert.equal(called[2].author, '作者');
  assert.equal(called[2].coverUrl, 'https://a/c.jpg');
  assert.equal(called[2].bookSourceType, undefined);
});
