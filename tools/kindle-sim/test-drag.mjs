// 手指跟随翻页的浏览器验收：用真实触摸事件拖动纸页，确认过阈值提交、未过阈值弹回。
import { chromium } from 'playwright-core';

const BASE = 'http://127.0.0.1:8090';
const BOOK = 'import:8e1c72340b144f15e13606e25059bc5a960bf92f535d5aa527443156da386dc5';
const TITLE = '翻页动画样书';

const r = await fetch(`${BASE}/api/auth/login`, {
  method: 'POST',
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin' }),
});
const { token } = await r.json();
await fetch(`${BASE}/api/bookshelf/progress`, {
  method: 'POST',
  headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
  body: JSON.stringify({ book_id: BOOK, chapter_index: 2, position: 0, total_chapters: 5 }),
});

const browser = await chromium.launch({ channel: 'msedge', headless: true });
const ctx = await browser.newContext({
  viewport: { width: 390, height: 844 },
  hasTouch: true,
  isMobile: true,
  deviceScaleFactor: 2,
});
const page = await ctx.newPage();
page.on('pageerror', (e) => console.log('PAGEERR', e.message));
await page.addInitScript(
  ([t]) => {
    localStorage.setItem('legado_token', t);
    localStorage.setItem('legado_role', 'admin');
    localStorage.setItem('oread_read_mode', 'paged');
    localStorage.setItem('oread_spread', 'off');
    localStorage.setItem('oread_turn_animation', 'on');
  },
  [token]
);
await page.goto(`${BASE}/#/shelf`, { waitUntil: 'networkidle' });
await page.waitForTimeout(700);
const clicked = await page.evaluate((title) => {
  const btn = [...document.querySelectorAll('button,a')].find((b) => {
    if ((b.innerText || '').trim() !== '阅读') return false;
    for (let n = b; n; n = n.parentElement) if ((n.innerText || '').includes(title)) return true;
    return false;
  });
  if (!btn) return false;
  btn.click();
  return true;
}, TITLE);
if (!clicked) throw new Error('找不到阅读按钮');
await page.waitForFunction(
  () => document.querySelector('.rd-strip')?.querySelectorAll('[data-para]').length > 0,
  { timeout: 60000 }
);
await page.waitForTimeout(500);

const pager = () => page.evaluate(() => document.querySelector('.pager-num')?.textContent || '');
const cdp = await ctx.newCDPSession(page);
async function touch(type, x, y) {
  await cdp.send('Input.dispatchTouchEvent', {
    type,
    touchPoints: type === 'touchEnd' ? [] : [{ x, y, id: 1 }],
  });
}
async function drag(fromX, toX, y = 420, steps = 8, shot = '') {
  await touch('touchStart', fromX, y);
  for (let i = 1; i <= steps; i += 1) {
    const x = fromX + ((toX - fromX) * i) / steps;
    await touch('touchMove', x, y);
    await page.waitForTimeout(16);
  }
  if (shot) await page.screenshot({ path: shot });
  await touch('touchEnd', toX, y);
}

console.log('start', await pager());
await drag(320, 120, 420, 8, 'shots/drag-mid.png');
await page.waitForTimeout(100);
await drag(320, 40); // 向左拖过阈值：下一页
await page.waitForTimeout(700);
console.log('after full drag', await pager());

await drag(320, 290); // 只拖一点：应弹回，页码不变
await page.waitForTimeout(700);
console.log('after short drag', await pager());

// 快速轻扫（位移小但速度快）也应翻页
await drag(320, 280, 420, 2);
await page.waitForTimeout(700);
console.log('after flick', await pager());

// 反向拖回上一页
await drag(60, 340);
await page.waitForTimeout(700);
console.log('after backward drag', await pager());

await page.screenshot({ path: 'shots/drag-after.png' });
await browser.close();
