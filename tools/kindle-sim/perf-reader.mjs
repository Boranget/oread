// 长章节阅读性能基线：真实浏览器打开 3 万字 / 6 万字章节，
// 记录首屏可交互时间、分页后的页数与 DOM 规模，以及翻页期间的长任务。
// 仅用于本地测量，不进入正式构建。
import { chromium } from 'playwright-core';

const BASE = 'http://127.0.0.1:8090';
const BOOK = 'import:8e1c72340b144f15e13606e25059bc5a960bf92f535d5aa527443156da386dc5';
const TITLE = '翻页动画样书';

async function login() {
  const r = await fetch(`${BASE}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ username: 'admin', password: 'admin' }),
  });
  const j = await r.json();
  if (!j.token) throw new Error(`login failed: ${JSON.stringify(j)}`);
  return j.token;
}

async function setChapter(token, chapter) {
  const r = await fetch(`${BASE}/api/bookshelf/progress`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
    body: JSON.stringify({
      book_id: BOOK,
      chapter_index: chapter,
      position: 0,
      total_chapters: 5,
    }),
  });
  if (!r.ok) throw new Error(`set progress failed: ${r.status} ${await r.text()}`);
}

const token = await login();
const browser = await chromium.launch({ channel: 'msedge', headless: true });
const results = [];

for (const chapter of [2, 3]) {
  await setChapter(token, chapter);
  const ctx = await browser.newContext({ viewport: { width: 1200, height: 800 } });
  const page = await ctx.newPage();
  await page.addInitScript(
    ([t]) => {
      localStorage.setItem('legado_token', t);
      localStorage.setItem('legado_role', 'admin');
    },
    [token]
  );
  await page.addInitScript(() => {
    window.__longTasks = [];
    try {
      new PerformanceObserver((list) => {
        for (const e of list.getEntries()) window.__longTasks.push(e.duration);
      }).observe({ entryTypes: ['longtask'] });
    } catch {
      /* 浏览器不支持时忽略 */
    }
  });
  await page.goto(`${BASE}/#/shelf`, { waitUntil: 'networkidle' });
  await page.waitForTimeout(800);

  const clicked = await page.evaluate((title) => {
    const btns = [...document.querySelectorAll('button,a')];
    const btn = btns.find((b) => {
      if ((b.innerText || '').trim() !== '阅读') return false;
      for (let n = b; n; n = n.parentElement) {
        if ((n.innerText || '').includes(title)) return true;
      }
      return false;
    });
    if (!btn) return false;
    btn.click();
    return true;
  }, TITLE);
  if (!clicked) throw new Error('找不到样书的「阅读」按钮');

  const t0 = Date.now();
  await page.waitForFunction(
    () => {
      const strip = document.querySelector('.rd-strip');
      if (!strip) return false;
      return strip.querySelectorAll('[data-para]').length > 0;
    },
    { timeout: 120000, polling: 25 }
  );
  const readyMs = Date.now() - t0;
  await page.waitForTimeout(600);

  const info = await page.evaluate(() => {
    const strip = document.querySelector('.rd-strip');
    const view = document.querySelector('.rd-view');
    const w = view ? view.getBoundingClientRect().width : 1;
    const pageCount = strip ? Math.round(parseFloat(strip.style.width) / w) : 0;
    const paras = [...document.querySelectorAll('.rd-strip [data-para]')];
    const chars = paras.reduce((n, p) => n + (p.innerText || '').length, 0);
    const lt = window.__longTasks || [];
    return {
      pageCount,
      paraNodes: paras.length,
      chars,
      domNodes: strip ? strip.querySelectorAll('*').length : 0,
      longTasks: lt.length,
      longestTask: lt.length ? Math.max(...lt) : 0,
    };
  });

  // 连翻 10 页：统计翻页期间的长任务与总耗时（不含读屏等待）
  await page.evaluate(() => {
    window.__longTasks = [];
  });
  const turn0 = Date.now();
  for (let i = 0; i < 10; i += 1) {
    await page.keyboard.press('ArrowRight');
    await page.waitForTimeout(120);
  }
  const turnMs = Date.now() - turn0;
  const turnInfo = await page.evaluate(() => {
    const lt = window.__longTasks || [];
    return {
      longTasks: lt.length,
      longestTask: lt.length ? Math.max(...lt) : 0,
      totalLong: lt.reduce((a, b) => a + b, 0),
    };
  });

  results.push({ chapter, readyMs, ...info, turnMs, ...turnInfo });
  await ctx.close();
}

await browser.close();
console.log(JSON.stringify(results, null, 2));
