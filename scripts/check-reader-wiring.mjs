#!/usr/bin/env node
// 阅读器装配门禁：`Reader.svelte` 的 d 状态转发器必须覆盖装配层的所有 getter/setter 引用。
//
// 为什么要有这条规则：控制器不持有阅读状态，全靠 d 里的 getter/setter 读写。
// 装配层写了 `d.getPageW()` 而 d 里漏了 `getPageW` 时，静态检查与单元测试都发现不了
// ——单元测试直接给控制器注入 getPageW，svelte-check 也不会跨文件推断。结果就是
// fade 翻页在真机上抛 `d.getPageW is not a function`。这条门禁把这类「注入了但没接线」
// 的问题挡在 CI 阶段。
//
// 只查「引用了但没声明」这一个方向：反向（声明了暂时没人用）只提示不失败，避免噪音。
//
// 用法：node scripts/check-reader-wiring.mjs

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const READER_DIR = path.join(ROOT, 'server', 'web', 'src', 'reader');
const READER_SVELTE = path.join(READER_DIR, 'Reader.svelte');

// 装配层：拿 d 读写状态的这几个文件
const WIRING_FILES = [
  'readerEngine.js',
  'readerBootWiring.js',
  'readerCommands.js',
  'readerProps.js',
];

const KEY_RE = /(?:^|[\s,{])((?:get|set)[A-Za-z0-9]+)\s*:/g;
const REF_RE = /\bd\.((?:get|set)[A-Za-z0-9]+)\b/g;

function rel(file) {
  return path.relative(ROOT, file).replaceAll('\\', '/');
}

// 失败信息走 stdout：失败清单常被 Windows 下的 stderr 包装遮住，直出原文方便定位（退出码仍为 1）。
function fail(lines) {
  for (const line of lines) console.log(line);
  process.exit(1);
}

// 取出 `const d = { ... };` 的对象块原文。找不到就报错退出，绝不静默 PASS。
function readDeclaredBlock() {
  if (!fs.existsSync(READER_SVELTE)) {
    fail([`reader wiring: FAIL`, `  ${rel(READER_SVELTE)} 不存在`]);
  }
  const text = fs.readFileSync(READER_SVELTE, 'utf8');
  const decl = /const\s+d\s*=\s*\{/.exec(text);
  if (!decl) {
    fail([
      'reader wiring: FAIL',
      `  未在 ${rel(READER_SVELTE)} 中找到 \`const d = { ... }\` 状态转发器块`,
    ]);
  }
  const start = decl.index + decl[0].length - 1; // 指向 '{'
  let depth = 0;
  for (let i = start; i < text.length; i += 1) {
    const ch = text[i];
    if (ch === '{') depth += 1;
    else if (ch === '}') {
      depth -= 1;
      if (depth === 0) return text.slice(start + 1, i);
    }
  }
  fail(['reader wiring: FAIL', `  ${rel(READER_SVELTE)} 的 \`const d = {\` 块没有闭合`]);
  return '';
}

const block = readDeclaredBlock();
const declared = new Set();
for (const match of block.matchAll(KEY_RE)) declared.add(match[1]);

if (!declared.size) {
  fail([
    'reader wiring: FAIL',
    `  ${rel(READER_SVELTE)} 的 d 块里没有识别到任何 getXxx/setXxx 键（检查解析规则是否失效）`,
  ]);
}

const referenced = new Map(); // key -> Set(相对路径)
for (const name of WIRING_FILES) {
  const file = path.join(READER_DIR, name);
  if (!fs.existsSync(file)) {
    fail(['reader wiring: FAIL', `  ${rel(file)} 不存在`]);
  }
  const text = fs.readFileSync(file, 'utf8');
  for (const match of text.matchAll(REF_RE)) {
    if (!referenced.has(match[1])) referenced.set(match[1], new Set());
    referenced.get(match[1]).add(name);
  }
}

const missing = [...referenced.keys()].filter((key) => !declared.has(key)).sort();
if (missing.length) {
  const lines = ['reader wiring: FAIL'];
  for (const key of missing) {
    for (const file of [...referenced.get(key)].sort()) {
      lines.push(`  ${file}: d.${key} 未在 Reader.svelte 的 d 中声明`);
    }
  }
  fail(lines);
}

for (const key of [...declared].sort()) {
  if (!referenced.has(key)) console.log(`reader wiring: note: d.${key} 已声明但装配层未引用`);
}

console.log(`reader wiring: PASS (${declared.size} declared, ${referenced.size} referenced)`);
