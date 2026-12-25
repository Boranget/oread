// 跨端锚点验收：Web 阅读器翻几页 → 写入锚点 → /k 用同一锚点打开 →
// /k 回写自己的页首锚点 → 另开一个 Web 页面仍落在 /k 那一段。
import { chromium } from 'playwright-core';

const BASE = 'http://127.0.0.1:8090';
const BOOK = 'import:8e1c72340b144f15e13606e25059bc5a960bf92f535d5aa527443156da386dc5';
const TITLE = '翻页动画样书';

const { token } = await fetch(`${BASE}/api/auth/login`, {
  method: 'POST',
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin' }),
}).then((r) => r.json());
const auth = { Authorization: `Bearer ${token}` };

async function setProgress() {
  await fetch(`${BASE}/api/bookshelf/progress`, {
    method: 'POST',
    headers: { ...auth, 'Content-Type': 'application/json' },
    body: JSON.stringify({ book_id: BOOK, chapter_index: 0, position: 0, total_chapters: 5 }),
  });
}
async function getProgress() {
  const u = new URL(`${BASE}/api/bookshelf/progress`);
  u.searchParams.set('book_id', BOOK);
  return fetch(u, { headers: auth }).then((r) => r.json());
}

const browser = await chromium.launch({ channel: 'msedge', headless: true });
const ctx = await browser.newContext({
  viewport: { width: 390, height: 844 },
  hasTouch: true,
  isMobile: true,
  deviceScaleFactor: 2,
});
await ctx.addInitScript(
  ([t]) => {
    localStorage.setItem('legado_token', t);
    localStorage.setItem('legado_role', 'admin');
    localStorage.setItem('oread_read_mode', 'paged');
    localStorage.setItem('oread_spread', 'off');
    localStorage.setItem('oread_turn_animation', 'on');
    for (const k of Object.keys(localStorage)) {
      if (k.startsWith('oread_progress:')) localStorage.removeItem(k);
    }
  },
  [token]
);

async function openReader(page) {
  await page.goto(`${BASE}/?r=${Date.now()}#/shelf`, { waitUntil: 'networkidle' });
  await page.waitForTimeout(600);
  const ok = await page.evaluate((title) => {
    const btn = [...document.querySelectorAll('button,a')].find((b) => {
      if ((b.innerText || '').trim() !== '阅读') return false;
      for (let n = b; n; n = n.parentElement) if ((n.innerText || '').includes(title)) return true;
      return false;
    });
    if (!btn) return false;
    btn.click();
    return true;
  }, TITLE);
  if (!ok) throw new Error('找不到阅读按钮');
  await page.waitForFunction(
    () => document.querySelector('.rd-strip')?.querySelectorAll('[data-para]').length > 0,
    { timeout: 60000 }
  );
  await page.waitForTimeout(500);
}

async function visibleFirstPara(page) {
  return page.evaluate(() => {
    const nodes = [...document.querySelectorAll('.rd-strip [data-para]')];
    const hit = nodes.find((n) => {
      const r = n.getBoundingClientRect();
      return r.right > 20 && r.left < innerWidth - 20;
    });
    return {
      text: (hit?.innerText || '').trim(),
      pager: document.querySelector('.pager-num')?.textContent || '',
    };
  });
}

await setProgress();
let page = await ctx.newPage();
page.on('response', async (r) => { if (r.url().includes('/progress')) { try { console.log('REOPEN RESP', (await r.text()).slice(0,140)); } catch {} } });
await openReader(page);
for (let i = 0; i < 2; i += 1) {
  await page.keyboard.press('ArrowRight');
  await page.waitForTimeout(420);
}
const before = await visibleFirstPara(page);
await page.close();
const a = (await getProgress()).anchor;
console.log('SPA page', before.pager, 'anchor', a);
if (!a) throw new Error('SPA 没有写入锚点');

// /k 用 SPA 的锚点打开，页面必须包含该段文字。
const cookie = await fetch(`${BASE}/k/login`, {
  method: 'POST',
  headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
  body: 'username=admin&password=admin',
  redirect: 'manual',
}).then((r) => (r.headers.get('set-cookie') || '').split(';')[0]);
const kUrl = new URL(`${BASE}/k/read`);
kUrl.searchParams.set('book', BOOK);
kUrl.searchParams.set('source', '');
kUrl.searchParams.set('ch', '0');
kUrl.searchParams.set('p', '1');
kUrl.searchParams.set('ab', String(a.block));
kUrl.searchParams.set('ai', String(a.item));
kUrl.searchParams.set('ao', String(a.offset));
kUrl.searchParams.set('vw', '1072');
kUrl.searchParams.set('vh', '1268');
const html = await fetch(kUrl, { headers: { Cookie: cookie } }).then((r) => r.text());
const kPage = (html.match(/(\d+)\/(\d+)/) || [])[1];
console.log('/k page', kPage, 'contains SPA paragraph:', html.includes(before.text.slice(0, 12)));
if (!html.includes(before.text.slice(0, 12))) throw new Error('/k 没落在锚点段落');

const b = (await getProgress()).anchor;
console.log('/k wrote anchor', b);
if (!b || (b.block === a.block && b.offset === a.offset)) {
  throw new Error('/k 没有回写页首锚点');
}

// 新开 Web 页面（无旧文档卸载竞争）：应回到 /k 页首段落。
page = await ctx.newPage();
page.on('response', async (r) => { if (r.url().includes('/progress')) { try { console.log('REOPEN RESP', (await r.text()).slice(0,140)); } catch {} } });
await openReader(page);
const after = await visibleFirstPara(page);
console.log('back in SPA', after.pager, 'snippet', JSON.stringify(after.text.slice(0, 12)));
console.log('views', JSON.stringify(await page.evaluate(() => {
  const strip = document.querySelector('.rd-strip');
  return { scrollLeft: strip?.parentElement?.scrollLeft, views: [...strip.children].map((v) => ({ x: v.getBoundingClientRect().x, paras: [...v.querySelectorAll('[data-para]')].map((n) => n.dataset.para + ':' + (n.innerText||'').slice(0,12)) })) };
}), null, 1));
const probe = after.text.slice(b.offset, b.offset + 12);
if (!probe || !html.includes(probe)) throw new Error('Web 重新打开没回到 /k 的页首段落');
console.log('shared paragraph probe', JSON.stringify(probe));
await browser.close();
console.log('anchor roundtrip OK');
