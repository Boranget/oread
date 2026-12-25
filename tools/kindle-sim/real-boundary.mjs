// 真实书库的锚点边界检查：用导出到临时目录的数据（默认端口 8091）走长篇文字书，
// 重点验证「页从段落中间开始」「换端回写」「章节交界」是否还能落回同一段；
// 最后对漫画做一次打开/翻页冒烟。不连接 8080，也不改真实用户库。
//
// 前置：把 8080 的整站导出解压到临时目录，用 BORANLIB_PORT=8091 启动测试服务。
import { chromium } from 'playwright-core';

const BASE = process.env.OREAD_BASE || 'http://127.0.0.1:8091';
const TITLE = process.env.OREAD_TITLE || '诡秘之主';
const COMIC_TITLE = process.env.OREAD_COMIC || 'Science Comics 001 - Ace Magazines';
const SHOTS = process.env.OREAD_SHOTS || 'shots';

const { token } = await fetch(`${BASE}/api/auth/login`, {
  method: 'POST',
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({ username: 'admin', password: 'admin' }),
}).then((r) => r.json());
const auth = { Authorization: `Bearer ${token}` };
const shelf = await fetch(`${BASE}/api/bookshelf`, { headers: auth }).then((r) => r.json());
const book = shelf.find((x) => (x.title || '').includes(TITLE));
const comic = shelf.find((x) => (x.title || '').includes(COMIC_TITLE));
if (!book) throw new Error(`书架上没有「${TITLE}」`);
const BOOK = book.book_id;

function check(cond, msg) {
  if (!cond) throw new Error(msg);
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const flat = (s) => String(s || '').replace(/\s+/g, '');

async function progress() {
  const u = new URL(`${BASE}/api/bookshelf/progress`);
  u.searchParams.set('book_id', BOOK);
  return fetch(u, { headers: auth }).then((r) => r.json());
}
async function pagerNum(page) {
  await page.locator('.pager-num').first().waitFor({ state: 'attached', timeout: 30000 });
  const text = (await page.locator('.pager-num').first().textContent()) || '';
  const m = /(\d+)\s*\/\s*(\d+)/.exec(text);
  check(m, `页码格式不认识：${text}`);
  return { page: Number(m[1]), total: Number(m[2]) };
}
async function firstVisible(page) {
  return page.evaluate(() => {
    const nodes = [...document.querySelectorAll('.rd-scroll [data-para]')];
    const hit = nodes.find((n) => {
      const r = n.getBoundingClientRect();
      return r.right > 20 && r.left < innerWidth - 20 && r.bottom > 20 && r.top < innerHeight - 20;
    });
    return (hit?.innerText || '').trim();
  });
}
async function visibleText(page) {
  return page.evaluate(() => {
    const nodes = [...document.querySelectorAll('.rd-scroll [data-para]')];
    return nodes
      .filter((n) => {
        const r = n.getBoundingClientRect();
        return r.right > 10 && r.left < innerWidth - 10 && r.bottom > 10 && r.top < innerHeight - 10;
      })
      .map((n) => (n.innerText || '').trim())
      .join('\n');
  });
}
async function showChrome(page) {
  await page.mouse.move(195, 18);
  await sleep(350);
}
async function openSettings(page) {
  await showChrome(page);
  await page.locator('button[aria-label="阅读设置"]').click({ force: true });
  const panel = page.locator('.panel').filter({ hasText: '阅读设置' }).first();
  await panel.waitFor({ timeout: 10000 });
  return panel;
}
async function openBook(page, title, waitComic = false) {
  await page.goto(BASE, { waitUntil: 'networkidle' });
  await page.evaluate(() => { location.hash = '#/shelf'; });
  const card = page.locator('.book-card').filter({ hasText: title }).first();
  await card.waitFor({ timeout: 20000 });
  await card.getByRole('button', { name: '阅读', exact: true }).click();
  if (waitComic) {
    await page.waitForSelector('.cm-img', { timeout: 90000 });
    await sleep(600);
    return;
  }
  await page.waitForFunction(
    () => document.querySelector('.rd-scroll [data-para]') || document.querySelector('.rd-state .rd-error'),
    null,
    { timeout: 90000 }
  );
  await sleep(800);
  if (await page.locator('.rd-state .rd-error').count()) {
    throw new Error(`正文加载失败：${await page.locator('.rd-state .rd-error').first().innerText()}`);
  }
}
async function ensurePaged(page) {
  const panel = await openSettings(page);
  const cls = String((await panel.getByRole('button', { name: '翻页', exact: true }).getAttribute('class')) || '');
  if (!cls.includes('on')) {
    await panel.getByRole('button', { name: '翻页', exact: true }).click();
  }
  await panel.getByRole('button', { name: '收起' }).click();
  await sleep(800);
}

// 用「加当前页书签」拿到浏览器端此刻的真实锚点（进度上报有 30 秒节流，不能直接读 API）。
async function captureAnchor(page) {
  const note = `boundary-${Date.now()}`;
  await showChrome(page);
  await page.locator('button[aria-label="书签"]').click({ force: true });
  const panel = page.locator('.panel').filter({ hasText: '书签' }).first();
  await panel.waitFor({ timeout: 10000 });
  await page.getByLabel('书签备注').fill(note);
  await panel.getByRole('button', { name: '加当前页书签' }).click();
  await panel.getByText(note).waitFor({ timeout: 10000 });
  await panel.getByRole('button', { name: '关闭', exact: true }).click();
  await sleep(250);
  const list = await fetch(`${BASE}/api/bookmarks?book_id=${encodeURIComponent(BOOK)}`, { headers: auth }).then((r) => r.json());
  const bm = list.find((x) => x.note === note);
  check(bm && bm.anchor, `书签没有保存锚点：${JSON.stringify(bm)}`);
  await fetch(`${BASE}/api/bookmarks/delete?id=${bm.id}`, { method: 'DELETE', headers: auth });
  return { anchor: bm.anchor, chapter_index: bm.chapter_index };
}

const browser = await chromium.launch({ channel: 'msedge', headless: true });
try {
  // ---------- 文字书：翻页 / 关闭重开 ----------
  const ctx = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
    deviceScaleFactor: 2,
  });
  await ctx.addInitScript(([t]) => {
    localStorage.setItem('legado_token', t);
    localStorage.setItem('legado_role', 'admin');
    localStorage.setItem('oread_spread', 'off');
    localStorage.setItem('oread_turn_animation', 'on');
  }, [token]);
  const page = await ctx.newPage();
  page.on('pageerror', (e) => console.log('PAGEERR', e.message));

  await openBook(page, TITLE);
  await ensurePaged(page);
  let pos = await pagerNum(page);
  let text = await firstVisible(page);
  console.log('SPA 打开', `${pos.page}/${pos.total}`, JSON.stringify(text.slice(0, 18)));

  for (let i = 0; i < 3; i += 1) {
    await page.keyboard.press('ArrowRight');
    await sleep(450);
    const p = await pagerNum(page);
    const t = await firstVisible(page);
    console.log(`翻页 ${p.page}/${p.total}`, JSON.stringify(t.slice(0, 14)));
    check(p.page === pos.page + 1 || p.page === 1, `翻页没有前进：${pos.page} → ${p.page}`);
    pos = p;
    text = t;
  }
  const bm = await captureAnchor(page);
  const beforeClose = await pagerNum(page);
  const beforeText = await firstVisible(page);
  console.log('关闭前', `${beforeClose.page}/${beforeClose.total}`, 'anchor', JSON.stringify(bm.anchor), 'ch', bm.chapter_index);

  await showChrome(page);
  await page.locator('button[aria-label="返回书架"]').click({ force: true });
  await sleep(500);
  await openBook(page, TITLE);
  await ensurePaged(page);
  const reopened = await pagerNum(page);
  const reopenedText = await firstVisible(page);
  console.log('重新打开', `${reopened.page}/${reopened.total}`, JSON.stringify(reopenedText.slice(0, 18)));
  check(reopened.page === beforeClose.page, `重新打开页码变了 ${beforeClose.page} → ${reopened.page}`);
  check(reopenedText.slice(0, 8) === beforeText.slice(0, 8), `重新打开段落不一致 ${beforeText.slice(0, 12)} / ${reopenedText.slice(0, 12)}`);

  // 先关掉 SPA：页面卸载会保存一次进度，若留着它，会把 /k 刚写回的锚点覆盖掉。
  await page.close();

  // ---------- /k 按 SPA 锚点打开 ----------
  const kctx = await browser.newContext({
    viewport: { width: 1072, height: 1268 },
    screen: { width: 1072, height: 1268 },
    isMobile: false,
    hasTouch: false,
    deviceScaleFactor: 1,
  });
  const cookie = await fetch(`${BASE}/k/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
    body: 'username=admin&password=admin',
    redirect: 'manual',
  }).then((r) => (r.headers.get('set-cookie') || '').split(';')[0]);
  check(cookie, '/k 登录失败');
  const [cname, cvalue] = cookie.split('=');
  await kctx.addCookies([{ name: cname, value: cvalue, url: BASE }]);
  const kp = await kctx.newPage();
  kp.on('pageerror', (e) => console.log('K PAGEERR', e.message));
  const kUrl = new URL(`${BASE}/k/read`);
  kUrl.searchParams.set('book', BOOK);
  kUrl.searchParams.set('source', book.source_id || '');
  kUrl.searchParams.set('vw', '1072');
  kUrl.searchParams.set('vh', '1268');
  const kPager = async () => (await kp.locator('#k-bar').innerText()).match(/(\d+)\s*\/\s*(\d+)/)?.slice(1).join('/') || '';
  async function openKAt(ch, anchor) {
    const u = new URL(kUrl.toString());
    u.searchParams.set('ch', String(ch));
    u.searchParams.set('p', '1');
    u.searchParams.set('ab', String(anchor.block));
    u.searchParams.set('ai', String(anchor.item));
    u.searchParams.set('ao', String(anchor.offset));
    await kp.goto(u.toString(), { waitUntil: 'load' });
    await kp.locator('#k-stage').waitFor({ timeout: 30000 });
    await sleep(200);
    return { page: await kPager(), text: (await kp.locator('#k-stage').innerText()).trim() };
  }
  let k = await openKAt(bm.chapter_index, bm.anchor);
  const probe = beforeText.slice(0, 12);
  console.log('/k 按 SPA 锚点打开', k.page, 'probe', JSON.stringify(probe), 'contains', k.text.includes(probe));
  check(k.text.includes(probe), '/k 没落在 SPA 当前页的文字');

  // ---------- 找页首落在段落中间的 /k 页 ----------
  let mid = null;
  for (let i = 0; i < 20; i += 1) {
    const pa = await progress();
    console.log('  /k 页', await kPager(), 'anchor', JSON.stringify(pa.anchor));
    if (pa.anchor && pa.anchor.offset > 0) {
      mid = { page: await kPager(), anchor: pa.anchor, text: (await kp.locator('#k-stage').innerText()).trim() };
      break;
    }
    await kp.getByText('下一页', { exact: true }).click();
    await kp.waitForURL(/\/k\/read/);
    await kp.locator('#k-stage').waitFor({ timeout: 30000 });
    await sleep(250);
  }

  if (!mid) {
    console.log('没有找到页首落在段落中间的 /k 页（这一段没出现）');
  } else {
    console.log('/k 页首在段落中间', mid.page, 'anchor', JSON.stringify(mid.anchor), JSON.stringify(mid.text.slice(0, 18)));
    const midProbe = flat(mid.text).slice(0, 12);
    const page2 = await ctx.newPage();
    page2.on('pageerror', (e) => console.log('PAGEERR2', e.message));
    page2.on('response', async (r) => {
      if (!r.url().includes('/progress')) return;
      try {
        console.log('PROGRESS', r.request().method(), (await r.text()).slice(0, 180));
      } catch {}
    });
    // 清掉上一次 SPA 在本地留下的进度，强制从 /k 刚写回的锚点启动。
    await page2.addInitScript(() => {
      for (const k of Object.keys(localStorage)) if (k.startsWith('oread_progress:')) localStorage.removeItem(k);
    });
    await openBook(page2, TITLE);
    await ensurePaged(page2);
    const spaPos = await pagerNum(page2);
    const spaText = await firstVisible(page2);
    const spaPageText = await visibleText(page2);
    console.log('SPA 按 /k 中间锚点打开', `${spaPos.page}/${spaPos.total}`, JSON.stringify(spaText.slice(0, 18)), 'anchored-paragraph-visible', flat(spaPageText).includes(midProbe));
    check(flat(spaPageText).includes(midProbe), 'SPA 没落在 /k 锚点所在段');
    const spaBm = await captureAnchor(page2);
    console.log('SPA 回写锚点', JSON.stringify(spaBm.anchor), 'ch', spaBm.chapter_index);

    // ---------- 章节交界：连翻到下一章（页码回到 1），再关闭重开 ----------
    const startChapter = spaBm.chapter_index;
    const startPage = await pagerNum(page2);
    let crossed = false;
    for (let i = 0; i < 40; i += 1) {
      await page2.keyboard.press('ArrowRight');
      await sleep(450);
      const p = await pagerNum(page2);
      if (startPage.page > 1 && p.page === 1) {
        crossed = true;
        break;
      }
    }
    check(crossed, '连翻 30 页没有跨到下一章');
    const chapterPos = await pagerNum(page2);
    const chapterBm = await captureAnchor(page2);
    const chapterText = await firstVisible(page2);
    console.log('章节交界', `${chapterPos.page}/${chapterPos.total}`, 'chapter', startChapter, '→', chapterBm.chapter_index, 'anchor', JSON.stringify(chapterBm.anchor));
    check(chapterBm.chapter_index > startChapter, `章节下标没有前进：${startChapter} → ${chapterBm.chapter_index}`);
    await showChrome(page2);
    await page2.locator('button[aria-label="返回书架"]').click({ force: true });
    await sleep(500);
    await openBook(page2, TITLE);
    await ensurePaged(page2);
    const chapterBack = await pagerNum(page2);
    const chapterBackText = await firstVisible(page2);
    const chapterBackBm = await captureAnchor(page2);
    console.log('章节交界重新打开', `${chapterBack.page}/${chapterBack.total}`, 'chapter', chapterBackBm.chapter_index, 'anchor', JSON.stringify(chapterBackBm.anchor));
    check(chapterBack.page === chapterPos.page, `章节交界恢复页码不对：${chapterPos.page} → ${chapterBack.page}`);
    check(chapterBackBm.chapter_index === chapterBm.chapter_index, `章节交界恢复章节不对：${chapterBm.chapter_index} → ${chapterBackBm.chapter_index}`);
    check(chapterBackText.slice(0, 8) === chapterText.slice(0, 8), '章节交界恢复段落不一致');
    await page2.screenshot({ path: `${SHOTS}/real-boundary-chapter.png` });
    await page2.close();

    // 再回 /k：按 SPA 回写的「页首」锚点打开，检查 SPA 页首文字是否可见。
    // 两边每页容纳的字数不同，页码通常不会和 /k 上一次相同，只要求锚点文字在页内。
    const spaTopProbe = flat(spaText).slice(0, 6);
    const kBack = await openKAt(spaBm.chapter_index, spaBm.anchor);
    console.log('/k 再打开', kBack.page, '原来', mid.page, 'top-text-visible', flat(kBack.text).includes(spaTopProbe));
    check(flat(kBack.text).includes(spaTopProbe), '/k 再打开后找不到 SPA 页首段落');
  }

  // ---------- 漫画冒烟 ----------
  if (!comic) {
    console.log('书架上没有漫画样例，跳过漫画冒烟');
  } else {
    const cpage = await ctx.newPage();
    cpage.on('pageerror', (e) => console.log('COMIC PAGEERR', e.message));
    await openBook(cpage, comic.title, true);
    const cmCount = async () => (await cpage.locator('.cm-count').innerText().catch(() => '')).trim();
    const c1 = await cmCount();
    const imgOk = await cpage.evaluate(() => {
      const img = document.querySelector('.cm-img');
      return !!img && img.complete && img.naturalWidth > 0;
    });
    check(imgOk, '漫画图片没有加载出来');
    await cpage.locator('[aria-label="下一张"]').click();
    await sleep(600);
    const c2 = await cmCount();
    console.log('漫画 SPA', c1, '→', c2, 'img', imgOk);
    check(c1 !== c2, '漫画下一张没有变化');
    await cpage.close();

    const cu = new URL(`${BASE}/k/read`);
    cu.searchParams.set('book', comic.book_id);
    cu.searchParams.set('source', comic.source_id || '');
    cu.searchParams.set('ch', String(comic.chapter_index || 0));
    cu.searchParams.set('p', '1');
    cu.searchParams.set('vw', '1072');
    cu.searchParams.set('vh', '1268');
    const res = await fetch(cu, { headers: { Cookie: cookie } });
    const html = await res.text();
    console.log('/k 漫画', res.status, 'stage', html.includes('id="k-stage"'), 'img', html.includes('<img'));
    check(res.status === 200 && html.includes('id="k-stage"') && html.includes('<img'), '/k 漫画页没有正常渲染');
  }

  console.log('真实书库边界检查完成');
} finally {
  await browser.close().catch(() => {});
}
