#!/usr/bin/env node
// 阅读器静态检查：禁止在 `$:` 响应式语句里直接调用父组件传入的回调 prop。
//
// 背景：分页模式曾因 `$: onProbeMount(probeEl)` + 父组件内联箭头回调形成跨组件
// 无限更新循环（Svelte 4 的 safe_not_equal 对对象/函数恒为 true，父子互推，
// dirty_components 撑爆数组后抛 RangeError）。这类写法的共同形状是：
//   子组件 `$:` 调用 `export let onXxx`，回调里又写回父组件状态 → 父组件重渲染
//   → 传入新的内联函数 → 子组件 `$:` 再执行。
// 正确做法是改用 bind:、事件（只在挂载/卸载派发）或 action。
//
// 规则：解析每个 .svelte 的实例脚本，收集 `export let onXxx`，再在 `$:` 语句体内
// 查找对这些标识符的调用。函数体内部的调用不算（它们不会随响应式语句立即执行）。
// 如确有受控的特例，可在调用所在行加 `// reactive-callback-ok` 豁免。
//
// 用法：node scripts/check-reader-reactive-callbacks.mjs

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const WEB_DIR = path.join(ROOT, 'server', 'web');
const SRC_DIR = path.join(WEB_DIR, 'src');

// svelte 装在 server/web/node_modules，脚本在仓库根目录，用 web 的 package.json 解析。
const requireFromWeb = createRequire(path.join(WEB_DIR, 'package.json'));
const { parse } = requireFromWeb('svelte/compiler');

function walk(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, out);
    else if (entry.name.endsWith('.svelte')) out.push(full);
  }
  return out.sort();
}

function lineOf(source, offset) {
  let line = 1;
  for (let i = 0; i < offset && i < source.length; i += 1) {
    if (source.charCodeAt(i) === 10) line += 1;
  }
  return line;
}

// 收集 `export let onXxx` 形式的回调 prop。
function collectCallbackProps(instance) {
  const props = new Set();
  for (const node of instance.content.body) {
    if (node.type !== 'ExportNamedDeclaration' || !node.declaration) continue;
    if (node.declaration.type !== 'VariableDeclaration') continue;
    for (const decl of node.declaration.declarations) {
      if (decl.id.type === 'Identifier' && /^on[A-Z]/.test(decl.id.name)) {
        props.add(decl.id.name);
      }
    }
  }
  return props;
}

// 遍历 AST；进入函数体后停止（延迟执行的调用不算响应式语句的直接调用）。
function findCalls(node, props, hits) {
  if (!node || typeof node !== 'object') return;
  if (Array.isArray(node)) {
    for (const item of node) findCalls(item, props, hits);
    return;
  }
  if (typeof node.type !== 'string') return;
  if (
    node.type === 'FunctionExpression' ||
    node.type === 'ArrowFunctionExpression' ||
    node.type === 'FunctionDeclaration'
  ) {
    return;
  }
  if (
    node.type === 'CallExpression' &&
    node.callee &&
    node.callee.type === 'Identifier' &&
    props.has(node.callee.name)
  ) {
    hits.push({ name: node.callee.name, offset: node.start });
  }
  for (const key of Object.keys(node)) {
    if (key === 'parent' || key === 'loc') continue;
    findCalls(node[key], props, hits);
  }
}

const files = walk(SRC_DIR);
const problems = [];
let callbackPropCount = 0;

for (const file of files) {
  const source = fs.readFileSync(file, 'utf8');
  const rel = path.relative(ROOT, file).replaceAll('\\', '/');
  let ast;
  try {
    ast = parse(source, { filename: file });
  } catch (e) {
    problems.push(`${rel}: 解析失败：${e.message}`);
    continue;
  }
  if (!ast.instance) continue;

  const props = collectCallbackProps(ast.instance);
  if (!props.size) continue;
  callbackPropCount += props.size;

  for (const node of ast.instance.content.body) {
    if (node.type !== 'LabeledStatement' || !node.label || node.label.name !== '$') continue;
    const hits = [];
    findCalls(node.body, props, hits);
    for (const hit of hits) {
      const line = lineOf(source, hit.offset);
      const lineText = source.split('\n')[line - 1] || '';
      if (lineText.includes('reactive-callback-ok')) continue;
      problems.push(
        `${rel}:${line}: $: 响应式语句调用了父组件回调 ${hit.name}()，` +
          '会形成父子互相触发的更新循环；请改用 bind:/事件/action，或加 // reactive-callback-ok 豁免'
      );
    }
  }
}

if (problems.length) {
  console.log('reader reactive callbacks: FAIL');
  for (const problem of problems) console.log(`  ${problem}`);
  process.exit(1);
}

console.log(
  `reader reactive callbacks: PASS (${files.length} files, ${callbackPropCount} callback props, no reactive calls)`
);
