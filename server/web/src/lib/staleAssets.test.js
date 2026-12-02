import test from 'node:test';
import assert from 'node:assert/strict';

import { isStaleAssetError } from './staleAssets.js';

test('识别部署后失效的 chunk / CSS 预加载错误', () => {
  assert.equal(
    isStaleAssetError(new Error('Unable to preload CSS for http://x/assets/Reader-a.css')),
    true
  );
  assert.equal(
    isStaleAssetError(
      new TypeError('Failed to fetch dynamically imported module: http://x/assets/Reader-a.js')
    ),
    true
  );
  assert.equal(isStaleAssetError('Importing a module script failed.'), true);
});

test('普通业务错误不触发自动刷新', () => {
  assert.equal(isStaleAssetError(new Error('网络请求失败')), false);
  assert.equal(isStaleAssetError(null), false);
  assert.equal(isStaleAssetError(''), false);
});
