import test from 'node:test';
import assert from 'node:assert/strict';
import { buildBlocks, parasFor, titleFor } from './readerContentModel.js';

const list = [
  { url: 'https://a.test/1.html', title: '目录标题' },
  { url: 'https://a.test/2.html', title: '第二章' },
];

test('parasFor 优先 blocks，并做繁简转换', () => {
  const data = {
    url: 'https://a.test/1.html',
    blocks: [{ type: 'paragraph', text: '汉字' }],
    content: '<p>ignored</p>',
  };
  const out = parasFor(data, 0, 't', list);
  assert.equal(out.length, 1);
  assert.equal(out[0].type, 'text');
  assert.equal(out[0].text, '漢字');
});

test('parasFor 没有 blocks 时回退 HTML', () => {
  const out = parasFor({ content: '<p>回退</p>' }, 0, 'off', list);
  assert.deepEqual(out, [{ type: 'text', text: '回退' }]);
});

test('parasFor 空数据返回空数组', () => {
  assert.deepEqual(parasFor(null, 0, 'off', list), []);
});

test('titleFor 按正文/目录/书籍名顺序兜底', () => {
  assert.equal(titleFor({ title: '正文标题' }, 0, 'off', { name: '书' }, list, '兜底'), '正文标题');
  assert.equal(titleFor({}, 0, 'off', { name: '书' }, list, '兜底'), '目录标题');
  assert.equal(titleFor({}, 5, 'off', { name: '书' }, list, '兜底'), '书');
  assert.equal(titleFor({}, 5, 'off', null, list, '兜底'), '兜底');
});

test('buildBlocks 插入元信息与标题，正文 paraIndex 从 0 开始', () => {
  const paras = [{ type: 'text', text: 'a' }, { type: 'image', src: 'x' }];
  const out = buildBlocks({ title: '章' }, 1, paras, { author: '作者', origin_name: '源' }, 'off', list);
  assert.equal(out[0].type, 'meta');
  assert.equal(out[0].chapter, 2);
  assert.equal(out[0].total, 2);
  assert.equal(out[0].paraIndex, -1);
  assert.equal(out[1].type, 'title');
  assert.equal(out[2].paraIndex, 0);
  assert.equal(out[3].paraIndex, 1);
  assert.deepEqual(buildBlocks(null, 0, paras, null, 'off', list), []);
});
