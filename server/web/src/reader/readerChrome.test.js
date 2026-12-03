import test from 'node:test';
import assert from 'node:assert/strict';
import { anyPanelOpen, closePanel, isPanel, togglePanel } from './readerChrome.js';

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
