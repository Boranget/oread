import test from 'node:test';
import assert from 'node:assert/strict';
import { packPages, pageForPara } from './readerPaginate.js';

function lines(n, height = 20) {
  return Array.from({ length: n }, (_, i) => ({ start: i * 10, end: (i + 1) * 10, height }));
}

function text(text, lineCount = 1, extra = {}) {
  return {
    type: 'text',
    paraIndex: 0,
    text,
    height: lineCount * 20,
    marginTop: 0,
    marginBottom: 10,
    lines: lines(lineCount),
    ...extra,
  };
}

test('整块放得下时按 margin 折叠装页', () => {
  const pages = packPages({
    pageHeight: 100,
    metrics: [
      { ...text('a', 2), marginBottom: 10 },
      { ...text('b', 2), marginTop: 6, marginBottom: 10 },
    ],
  });
  assert.equal(pages.length, 1);
  assert.deepEqual(
    pages[0].fragments.map((f) => f.text),
    ['a', 'b']
  );
});

test('段落跨页时切成两段，续段不带首行缩进标记', () => {
  const pages = packPages({
    pageHeight: 60,
    metrics: [text('0123456789'.repeat(5), 5)],
  });
  assert.equal(pages.length, 2);
  const first = pages[0].fragments[0];
  const second = pages[1].fragments[0];
  assert.equal(first.first, true);
  assert.equal(first.last, false);
  assert.equal(second.first, false);
  assert.equal(second.last, true);
  assert.equal(first.text.length, 30);
  assert.equal(second.text.length, 20);
  assert.equal(first.text + second.text, '0123456789'.repeat(5));
});

test('单行都放不下时至少推进一行，避免死循环', () => {
  const pages = packPages({
    pageHeight: 15,
    metrics: [text('abcdefghij'.repeat(3), 3, { lines: lines(3, 20) })],
  });
  assert.ok(pages.length >= 3);
  const all = pages.flatMap((p) => p.fragments.map((f) => f.text)).join('');
  assert.equal(all, 'abcdefghij'.repeat(3));
});

test('标题 keepWithNext 放不下时整体移到下一页', () => {
  const pages = packPages({
    pageHeight: 50,
    metrics: [
      { ...text('前文', 2), marginBottom: 0 },
      {
        ...text('标题', 1),
        type: 'heading',
        marginTop: 0,
        marginBottom: 10,
        keepWithNext: true,
      },
      text('正文第一行', 1, { marginBottom: 0 }),
    ],
  });
  assert.equal(pages.length, 2);
  assert.equal(pages[0].fragments[0].text, '前文');
  assert.equal(pages[1].fragments[0].text, '标题');
  assert.equal(pages[1].fragments[1].text, '正文第一行');
});

test('表格跨页时重复表头且 caption 只在第一段', () => {
  const rows = Array.from({ length: 5 }, (_, i) => ({
    height: 20,
    row: { header: false, cells: [{ text: `r${i}` }] },
  }));
  const headerRows = [{ height: 20, row: { header: true, cells: [{ text: 'h' }] } }];
  const table = {
    type: 'table',
    paraIndex: 3,
    height: 20 + 5 * 20,
    marginTop: 0,
    marginBottom: 10,
    caption: '表一',
    captionHeight: 20,
    headerRows,
    bodyRows: rows,
  };
  const pages = packPages({ pageHeight: 100, metrics: [table] });
  assert.ok(pages.length >= 2);
  const first = pages[0].fragments[0];
  const second = pages[1].fragments[0];
  assert.equal(first.caption, '表一');
  assert.equal(first.headerCount, 1);
  assert.equal(first.rows[0].header, true);
  assert.equal(first.first, true);
  assert.equal(second.caption, '');
  assert.equal(second.headerCount, 1);
  assert.equal(second.rows[0].header, true);
  assert.equal(first.last, false);
  assert.equal(second.last, true);
});

test('页首 margin 超过整页时强制放下，不死循环', () => {
  const pages = packPages({
    pageHeight: 100,
    metrics: [{ ...text('x', 1), marginTop: 200 }],
  });
  assert.equal(pages.length, 1);
  assert.equal(pages[0].fragments[0].text, 'x');
});

test('表格续页即使整段放得下也不重复 caption', () => {
  const rows = Array.from({ length: 4 }, (_, i) => ({
    height: 20,
    row: { header: false, cells: [{ text: `r${i}` }] },
  }));
  const table = {
    type: 'table',
    paraIndex: 2,
    height: 20 + 20 + 4 * 20,
    marginTop: 0,
    marginBottom: 10,
    caption: '表二',
    captionHeight: 20,
    headerRows: [{ height: 20, row: { header: true, cells: [{ text: 'h' }] } }],
    bodyRows: rows,
  };
  const pages = packPages({ pageHeight: 100, metrics: [table] });
  assert.equal(pages.length, 2);
  assert.equal(pages[0].fragments[0].caption, '表二');
  assert.equal(pages[1].fragments[0].caption, '');
  assert.equal(pages[1].fragments[0].first, false);
  assert.equal(pages[1].fragments[0].last, true);
});

test('随机文本块分页不丢字且保持原顺序', () => {
  // 固定种子的伪随机：覆盖不同页高、不同段长和 margin 组合。
  let seed = 7;
  const rnd = () => {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff;
    return seed / 0x7fffffff;
  };
  for (let round = 0; round < 40; round += 1) {
    const pageHeight = 60 + Math.floor(rnd() * 140);
    const metrics = [];
    let expected = '';
    const count = 1 + Math.floor(rnd() * 10);
    for (let b = 0; b < count; b += 1) {
      const n = 1 + Math.floor(rnd() * 10);
      const chars = Array.from({ length: n }, () =>
        String.fromCharCode(97 + Math.floor(rnd() * 26))
      );
      const text = chars.join('');
      expected += text;
      metrics.push({
        type: 'text',
        paraIndex: b,
        text,
        height: n * 20,
        marginTop: b % 3 === 0 ? 0 : 6,
        marginBottom: 10,
        lines: chars.map((_, i) => ({ start: i, end: i + 1, height: 20 })),
      });
    }
    const pages = packPages({ pageHeight, metrics });
    const actual = pages.flatMap((p) => p.fragments.map((f) => f.text)).join('');
    assert.equal(actual, expected);
    assert.ok(pages.length >= 1);
  }
});

test('原子块整块放得下时保留自身字段（图片/元信息/公式）', () => {
  const image = {
    type: 'image',
    paraIndex: 4,
    src: 'https://example.com/a.png',
    alt: '插图',
    height: 120,
    marginTop: 0,
    marginBottom: 10,
  };
  const meta = {
    type: 'meta',
    paraIndex: -1,
    author: '作者',
    origin: '来源',
    chapter: 2,
    total: 9,
    stale: true,
    height: 20,
    marginTop: 0,
    marginBottom: 14,
  };
  const math = {
    type: 'math',
    paraIndex: 5,
    mathml: '<math><mi>x</mi></math>',
    text: 'x',
    height: 30,
    marginTop: 0,
    marginBottom: 10,
  };
  const pages = packPages({ pageHeight: 400, metrics: [meta, image, math] });
  assert.equal(pages.length, 1);
  const [m, img, formula] = pages[0].fragments;
  assert.equal(m.author, '作者');
  assert.equal(m.origin, '来源');
  assert.equal(m.chapter, 2);
  assert.equal(m.total, 9);
  assert.equal(m.stale, true);
  assert.equal(img.src, 'https://example.com/a.png');
  assert.equal(img.alt, '插图');
  assert.equal(formula.mathml, '<math><mi>x</mi></math>');
});

test('超高原子块独占一页且保留字段', () => {
  const image = {
    type: 'image',
    paraIndex: 1,
    src: 'https://example.com/tall.png',
    alt: '高图',
    height: 900,
    marginTop: 0,
    marginBottom: 10,
  };
  const pages = packPages({ pageHeight: 200, metrics: [image] });
  assert.equal(pages.length, 1);
  assert.equal(pages[0].fragments[0].src, 'https://example.com/tall.png');
  assert.equal(pages[0].fragments[0].alt, '高图');
});

test('pageForPara 找到包含指定段落的分页', () => {
  const pages = [
    { fragments: [{ paraIndex: 0 }, { paraIndex: 1 }] },
    { fragments: [{ paraIndex: 2 }] },
  ];
  assert.equal(pageForPara(pages, 0), 0);
  assert.equal(pageForPara(pages, 2), 1);
  assert.equal(pageForPara(pages, 9), -1);
  assert.equal(pageForPara(pages, -1), -1);
});
