// 章节正文 → 阅读器段落/块模型（纯函数）。
//
// 从 Reader.svelte 抽出：输入明确，便于单测，也避免分页、搜索、跳转各自
// 复制一份「繁简转换 + 标题兜底」的规则。

import { convertZh } from '../lib/zhconvert.js';
import { blocksToParas } from './readerHtml.js';

// 正文语义块 → 段落。blocks 是唯一来源：服务端已保证返回结构化正文，
// 不再从 HTML `content` 字段做 legacy 回退（两套模型对 table/math/list 结果不一致）。
export function parasFor(data, pos, mode, list) {
  if (!data) return [];
  const base = data.url || (list[pos] && list[pos].url) || '';
  const raw = Array.isArray(data.blocks) ? blocksToParas(data.blocks, base) : [];
  return raw.map((p) => {
    if (p.type === 'text' || p.type === 'heading' || p.type === 'li') {
      return { ...p, text: convertZh(p.text, mode) };
    }
    if (p.type === 'table') {
      return {
        ...p,
        caption: p.caption ? convertZh(p.caption, mode) : '',
        rows: p.rows.map((row) => ({
          ...row,
          cells: row.cells.map((cell) => ({ ...cell, text: convertZh(cell.text, mode) })),
        })),
      };
    }
    if (p.type === 'math') {
      return { ...p, text: convertZh(p.text || '', mode) };
    }
    return p;
  });
}

// 章节标题：正文标题 → 目录标题 → 书籍名 → 调用方兜底。
export function titleFor(data, pos, mode, meta, list, fallbackName = '') {
  return convertZh(
    (data && data.title) ||
      (list[pos] && list[pos].title) ||
      (meta && meta.name) ||
      fallbackName ||
      '',
    mode
  );
}

// 每章开头固定插入元信息与章节标题；它们也参与分页，但 paraIndex=-1，
// 不会被书签/搜索/跳转误认成正文段落。
export function buildBlocks(data, pos, paras, meta, mode, list, fallbackName = '') {
  if (!data) return [];
  const out = [
    {
      type: 'meta',
      paraIndex: -1,
      blockIndex: -1,
      itemIndex: -1,
      author: (meta && meta.author) || '',
      origin: (meta && meta.origin_name) || '',
      chapter: pos + 1,
      total: list.length,
      stale: !!data.stale,
    },
  ];
  const title = titleFor(data, pos, mode, meta, list, fallbackName);
  if (title) out.push({ type: 'title', paraIndex: -1, blockIndex: -1, itemIndex: -1, text: title });
  for (let i = 0; i < paras.length; i += 1) out.push({ ...paras[i], paraIndex: i });
  return out;
}
