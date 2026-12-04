import test from 'node:test';
import assert from 'node:assert/strict';
import { isEmptyChapter, isVolumeTitle } from './readerContent.js';

test('无可见文字的 blocks 判定为空章', () => {
  assert.equal(isEmptyChapter(null), false);
  assert.equal(isEmptyChapter({ blocks: [] }), true);
  assert.equal(isEmptyChapter({ blocks: undefined }), true);
  assert.equal(isEmptyChapter({ blocks: [{ type: 'paragraph', text: '   \n\t' }] }), true);
  assert.equal(isEmptyChapter({ blocks: [{ type: 'divider' }] }), true);
  assert.equal(isEmptyChapter({ blocks: [{ type: 'image', src: 'a.jpg', alt: '图' }] }), true);
  assert.equal(isEmptyChapter({ blocks: [{ type: 'paragraph', text: '正文' }] }), false);
  assert.equal(isEmptyChapter({ blocks: [{ type: 'heading', level: 1, text: '标题' }] }), false);
});

test('图片章节按图片数量判定', () => {
  assert.equal(isEmptyChapter({ content_type: 'image', images: [] }), true);
  assert.equal(isEmptyChapter({ content_type: 'image', images: undefined }), true);
  assert.equal(isEmptyChapter({ content_type: 'image', images: [{ url: 'a.jpg' }] }), false);
});

test('分卷标题识别（不误伤正文章节）', () => {
  for (const t of ['第2卷', '第一卷', '卷 12', 'Vol.3', 'Volume 2']) {
    assert.equal(isVolumeTitle(t), true, t);
  }
  for (const t of ['第一章', '第1话', '第二十章', '序章', '第一章 起始', '']) {
    assert.equal(isVolumeTitle(t), false, t);
  }
});
