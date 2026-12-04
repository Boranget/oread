import test from 'node:test';
import assert from 'node:assert/strict';
import { createComicImageCache } from './readerComicImages.js';

function makeCache(opts = {}) {
  const revoked = [];
  const cache = createComicImageCache({ revoke: (url) => revoked.push(url), ...opts });
  return { cache, revoked };
}

test('插入 7 张时淘汰最旧并 revoke', () => {
  const { cache, revoked } = makeCache();
  for (let i = 1; i <= 7; i++) cache.put(`u${i}`, { objectUrl: `blob:u${i}` });
  assert.equal(cache.size, 6);
  assert.equal(cache.has('u1'), false);
  assert.equal(cache.has('u7'), true);
  assert.deepEqual(revoked, ['blob:u1']);
});

test('重复插入同一 src 不重复计数', () => {
  const { cache, revoked } = makeCache();
  cache.put('u1', { objectUrl: 'blob:u1a' });
  cache.put('u1', { objectUrl: 'blob:u1b' });
  assert.equal(cache.size, 1);
  assert.equal(cache.get('u1').objectUrl, 'blob:u1b');
  assert.deepEqual(revoked, []);
});

test('delete 不回收 objectURL（与拆分前一致）', () => {
  const { cache, revoked } = makeCache();
  cache.put('u1', { objectUrl: 'blob:u1' });
  assert.equal(cache.delete('u1'), true);
  assert.equal(cache.has('u1'), false);
  assert.deepEqual(revoked, []);
});

test('clear 逐个 revoke', () => {
  const { cache, revoked } = makeCache();
  cache.put('u1', { objectUrl: 'blob:u1' });
  cache.put('u2', { objectUrl: 'blob:u2' });
  cache.clear();
  assert.equal(cache.size, 0);
  assert.deepEqual(revoked, ['blob:u1', 'blob:u2']);
});

test('revoke 抛异常不影响后续淘汰', () => {
  let n = 0;
  const cache = createComicImageCache({
    max: 2,
    revoke: () => {
      n += 1;
      throw new Error('revoke failed');
    },
  });
  cache.put('u1', { objectUrl: 'blob:u1' });
  cache.put('u2', { objectUrl: 'blob:u2' });
  cache.put('u3', { objectUrl: 'blob:u3' });
  assert.equal(cache.size, 2);
  assert.equal(cache.has('u1'), false);
  assert.equal(n, 1);
  cache.clear();
  assert.equal(cache.size, 0);
  assert.equal(n, 3);
});

test('最旧正好是刚插入的 src 时停止淘汰', () => {
  const { cache, revoked } = makeCache({ max: 1 });
  cache.put('u1', { objectUrl: 'blob:u1' });
  cache.put('u1', { objectUrl: 'blob:u1b' });
  assert.equal(cache.size, 1);
  assert.deepEqual(revoked, []);
});
