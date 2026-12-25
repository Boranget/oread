import test from 'node:test';
import assert from 'node:assert/strict';
import {
  anchorForPara,
  anchorForView,
  anchorFromFragment,
  fragmentForAnchor,
  fragmentIndexForAnchor,
  makeAnchor,
  pageIndexForAnchor,
  sanitizeAnchor,
} from './readerAnchor.js';

function f(block, item = 0, charStart = 0, paraIndex = block) {
  return { blockIndex: block, itemIndex: item, charStart, paraIndex };
}

function page(...frags) {
  return { fragments: frags };
}

test('makeAnchor 只接受非负整数，缺失块返回 null', () => {
  assert.deepEqual(makeAnchor(2, 1, 8), { block: 2, item: 1, offset: 8 });
  assert.equal(makeAnchor(-1), null);
  assert.equal(makeAnchor(undefined), null);
  assert.deepEqual(sanitizeAnchor({ block: '3', item: '-2', offset: 'x' }), {
    block: 3,
    item: 0,
    offset: 0,
  });
  assert.equal(sanitizeAnchor(null), null);
});

test('页眉/章节标题不产生锚点，anchorForView 找第一个正文片段', () => {
  assert.equal(anchorFromFragment(f(-1)), null);
  const pages = [
    page(f(-1), f(0, 0, 0)),
    page(f(1, 0, 20)),
  ];
  assert.deepEqual(anchorForView(pages, 0), { block: 0, item: 0, offset: 0 });
  assert.deepEqual(anchorForView(pages, 1), { block: 1, item: 0, offset: 20 });
});

test('同一块跨页时按 charStart 选最后一页，偏移不丢', () => {
  const pages = [
    page(f(5, 0, 0)),
    page(f(5, 0, 40)),
    page(f(5, 0, 80), f(6, 0, 0)),
  ];
  assert.equal(fragmentIndexForAnchor(pages, { block: 5, item: 0, offset: 10 }), 0);
  assert.equal(fragmentIndexForAnchor(pages, { block: 5, item: 0, offset: 40 }), 1);
  assert.equal(fragmentIndexForAnchor(pages, { block: 5, item: 0, offset: 95 }), 2);
  assert.equal(fragmentIndexForAnchor(pages, { block: 6, item: 0, offset: 0 }), 3);
  assert.equal(fragmentForAnchor(pages, { block: 6, item: 0 }).paraIndex, 6);
});

test('列表按条目区分，找不到的块返回 -1', () => {
  const pages = [page(f(2, 0), f(2, 1), f(2, 2))];
  assert.equal(fragmentIndexForAnchor(pages, { block: 2, item: 1 }), 1);
  assert.equal(fragmentIndexForAnchor(pages, { block: 2, item: 9 }), -1);
  assert.equal(fragmentIndexForAnchor(pages, { block: 9, item: 0 }), -1);
});

test('anchorForPara 只取该段第一次出现的位置', () => {
  const pages = [page(f(0, 0, 0, 0), f(0, 0, 30, 0)), page(f(1, 0, 0, 1))];
  assert.deepEqual(anchorForPara(pages, 1), { block: 1, item: 0, offset: 0 });
  assert.equal(anchorForPara(pages, 5), null);
});

test('pageIndexForAnchor 返回页对象下标，不随一页里的段落数膨胀', () => {
  // 第 1 页有 4 个片段，块 5 在第 2 页；旧实现把扁平片段序号当页号会落到末页。
  const pages = [
    page(f(0), f(1), f(2), f(3)),
    page(f(4), f(5, 0, 0)),
    page(f(5, 0, 60), f(6)),
  ];
  assert.equal(pageIndexForAnchor(pages, { block: 5, item: 0, offset: 0 }), 1);
  assert.equal(pageIndexForAnchor(pages, { block: 5, item: 0, offset: 80 }), 2);
  assert.equal(pageIndexForAnchor(pages, { block: 6, item: 0, offset: 0 }), 2);
  assert.equal(pageIndexForAnchor(pages, { block: 9, item: 0, offset: 0 }), -1);
});
