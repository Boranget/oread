import test from 'node:test';
import assert from 'node:assert/strict';
import { absImg, blocksPlainChars, blocksToParas, plainChars } from './readerHtml.js';

test('plainChars 去掉标签与空白后计数', () => {
  assert.equal(plainChars(''), 0);
  assert.equal(plainChars('<p>你好 世界</p>'), 4);
  assert.equal(plainChars(null), 0);
});

test('blocksPlainChars 只统计语义块的可见字符', () => {
  assert.equal(blocksPlainChars([]), 0);
  assert.equal(blocksPlainChars(null), 0);
  assert.equal(
    blocksPlainChars([
      { type: 'heading', level: 2, text: '章 名' },
      { type: 'paragraph', text: '你好 世界' },
      { type: 'divider' },
      { type: 'image', src: 'a.jpg', alt: '图注' },
    ]),
    6
  );
  assert.equal(
    blocksPlainChars([
      { type: 'list', items: [{ level: 0, text: '一' }, { level: 1, text: '甲' }] },
      { type: 'code', text: 'fn main() {\n  ok();\n}' },
      { type: 'table', caption: '表', rows: [{ cells: [{ text: '甲 乙' }] }] },
      { type: 'math', text: 'x^2' },
    ]),
    '一甲fnmain(){ok();}表甲乙x^2'.length
  );
});

test('absImg 只接受可解析的 http/https 地址', () => {
  assert.equal(absImg('pic.jpg', 'https://a.test/b/ch.html'), 'https://a.test/b/pic.jpg');
  assert.equal(absImg('//cdn.test/x.png', 'https://a.test/'), 'https://cdn.test/x.png');
  assert.equal(absImg('data:image/png;base64,AAA', 'https://a.test/'), '');
  assert.equal(absImg('javascript:void(0)', 'https://a.test/'), '');
  assert.equal(absImg('', 'https://a.test/'), '');
});

test('blocksToParas 展开列表并保留代码块', () => {
  const blocks = [
    {
      type: 'list',
      items: [
        { level: 0, ordered: false, text: '一' },
        { level: 1, ordered: true, text: '甲' },
        { level: 1, ordered: true, text: '乙' },
        { level: 0, ordered: false, text: '二' },
      ],
    },
    { type: 'code', text: 'fn main() {\n    ok();\n}\n' },
  ];
  assert.deepEqual(blocksToParas(blocks, 'https://a.test/'), [
    { type: 'li', level: 0, marker: '•', text: '一', blockIndex: 0, itemIndex: 0 },
    { type: 'li', level: 1, marker: '1.', text: '甲', blockIndex: 0, itemIndex: 1 },
    { type: 'li', level: 1, marker: '2.', text: '乙', blockIndex: 0, itemIndex: 2 },
    { type: 'li', level: 0, marker: '•', text: '二', blockIndex: 0, itemIndex: 3 },
    { type: 'code', text: 'fn main() {\n    ok();\n}', blockIndex: 1, itemIndex: 0 },
  ]);
});

test('blocksToParas 按语义块渲染标题、段落与图片', () => {
  const blocks = [
    { type: 'heading', level: 2, text: '小标题' },
    { type: 'paragraph', text: '正文' },
    { type: 'image', src: 'pic.jpg', alt: '图' },
    { type: 'image', src: 'data:x', alt: '' },
  ];
  assert.deepEqual(blocksToParas(blocks, 'https://a.test/ch/1.html'), [
    { type: 'heading', level: 2, text: '小标题', blockIndex: 0, itemIndex: 0 },
    { type: 'text', text: '正文', blockIndex: 1, itemIndex: 0 },
    { type: 'image', src: 'https://a.test/ch/pic.jpg', alt: '图', blockIndex: 2, itemIndex: 0 },
  ]);
  assert.deepEqual(blocksToParas(null, 'https://a.test/'), []);
});

test('blocksToParas 保留表格行列与公式', () => {
  const blocks = [
    {
      type: 'table',
      caption: '参数',
      rows: [
        { header: true, cells: [{ text: '名称', colspan: 1, rowspan: 1, header: true }] },
        {
          header: false,
          cells: [
            { text: 'A', colspan: 2, rowspan: 1, header: false },
            { text: '', colspan: 1, rowspan: 1, header: false },
          ],
        },
      ],
    },
    { type: 'math', mathml: '<math><mi>x</mi></math>', text: 'x' },
  ];
  assert.deepEqual(blocksToParas(blocks, 'https://a.test/'), [
    {
      type: 'table',
      caption: '参数',
      rows: [
        { header: true, cells: [{ text: '名称', colspan: 1, rowspan: 1, header: true }] },
        {
          header: false,
          cells: [
            { text: 'A', colspan: 2, rowspan: 1, header: false },
            { text: '', colspan: 1, rowspan: 1, header: false },
          ],
        },
      ],
      text: '参数\n名称\nA | ',
      blockIndex: 0,
      itemIndex: 0,
    },
    { type: 'math', mathml: '<math><mi>x</mi></math>', text: 'x', blockIndex: 1, itemIndex: 0 },
  ]);
});

test('blocksToParas 保留分隔线', () => {
  assert.deepEqual(blocksToParas([{ type: 'divider' }], 'https://a.test/'), [
    { type: 'divider', blockIndex: 0, itemIndex: 0 },
  ]);
});
