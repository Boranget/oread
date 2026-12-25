// 模拟家庭用户走一遍主流程：登录 → 书架 → 我的/统计 → 阅读器（翻页/拖动/设置/书签/滚动位置）
// → 返回书架再打开 → /k 登录 → 阅读 → 翻页 → 字体 → 回书架再打开。
// 仅用于本机验收：8090 测试副本，不写真实用户库。
import { chromium } from 'playwright-core';

const BASE = process.env.OREAD_BASE || 'http://127.0.0.1:8090';
const SHOTS = process.env.OREAD_SHOTS || 'shots';
const pageErrors = [];

function check(cond, msg) {
  if (!cond) throw new Error(msg);
}
function log(msg, value = '') {
  console.log(value === '' ? msg : `${msg} ${value}`);
}

async function pagerNum(page) {
  const text = await page.locator('.pager-num').first().innerText();
  const m = /(\d+)\s*\/\s*(\d+)/.exec(text);
  check(m, `页码格式不认识：${text}`);
  return { page: Number(m[1]), total: Number(m[2]) };
}

async function firstVisiblePara(page) {
  return page.evaluate(() => {
    const nodes = [...document.querySelectorAll('.rd-scroll [data-para]')];
    const hit = nodes.find((n) => {
      const r = n.getBoundingClientRect();
      return r.right > 20 && r.left < innerWidth - 20 && r.bottom > 20 && r.top < innerHeight - 20;
    });
    return (hit?.innerText || '').trim();
  });
}

async function openSettings(page) {
  await showChrome(page);
  await page.locator('button[aria-label="阅读设置"]').click({ force: true });
  const panel = page.locator('.panel').filter({ hasText: '阅读设置' }).first();
  await panel.waitFor({ timeout: 10000 });
  return panel;
}

async function showChrome(page) {
  await page.mouse.move(195, 18);
  await page.waitForTimeout(350);
}

const browser = await chromium.launch({ channel: 'msedge', headless: true });
try {
  // ---------- SPA ----------
  const ctx = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
    deviceScaleFactor: 2,
  });
  const page = await ctx.newPage();
  page.on('pageerror', (e) => pageErrors.push(`SPA: ${e.message}`));

  await page.goto(BASE, { waitUntil: 'networkidle' });
  await page.locator('input[placeholder="用户名"]').fill('admin');
  await page.locator('input[type="password"]').fill('admin');
  await page.getByRole('button', { name: '登录', exact: true }).click();
  await page.getByRole('button', { name: '阅读', exact: true }).first().waitFor({ timeout: 20000 });
  log('SPA 登录 + 书架 OK', await page.locator('body').innerText().then((t) => (t.includes('书架') ? '有书架入口' : '')));

  // 我的 / 统计口径
  await page.evaluate(() => { location.hash = '#/me'; });
  await page.getByText('不含墨水屏', { exact: false }).first().waitFor({ timeout: 15000 });
  log('我的页统计标注 OK');
  await page.evaluate(() => { location.hash = '#/stats'; });
  await page.getByText('墨水屏', { exact: false }).first().waitFor({ timeout: 15000 });
  log('统计页口径标注 OK');
  await page.evaluate(() => { location.hash = '#/shelf'; });
  await page.getByRole('button', { name: '阅读', exact: true }).first().waitFor({ timeout: 15000 });

  // 打开阅读器
  await page.getByRole('button', { name: '阅读', exact: true }).first().click();
  await page.waitForFunction(() => document.querySelector('.rd-scroll [data-para]'), null, { timeout: 60000 });
  await page.waitForTimeout(600);
  // 默认偏好可能是滚动；先用设置面板切到「翻页」，后面的翻页/书签/恢复都按分页模式验收。
  let settings = await openSettings(page);
  await settings.getByRole('button', { name: '翻页', exact: true }).click();
  await settings.getByRole('button', { name: '收起' }).click();
  await page.waitForTimeout(700);
  const start = await pagerNum(page);
  log('进入阅读器', `${start.page}/${start.total}`);

  // 键盘翻页
  await page.keyboard.press('ArrowRight');
  await page.waitForTimeout(500);
  const afterKey = await pagerNum(page);
  check(afterKey.page === start.page + 1 || afterKey.page === 1, `键盘翻页没有前进：${start.page} → ${afterKey.page}`);
  log('键盘翻页 OK', `${afterKey.page}/${afterKey.total}`);

  // 手指拖动翻页（CDP 真触摸）
  const cdp = await ctx.newCDPSession(page);
  const touch = (type, x, y) => cdp.send('Input.dispatchTouchEvent', {
    type,
    touchPoints: type === 'touchEnd' ? [] : [{ x, y, id: 1 }],
  });
  await touch('touchStart', 320, 420);
  for (let i = 1; i <= 8; i += 1) {
    await touch('touchMove', 320 - (240 * i) / 8, 420);
    await page.waitForTimeout(16);
  }
  await touch('touchEnd', 80, 420);
  await page.waitForTimeout(600);
  const afterDrag = await pagerNum(page);
  check(afterDrag.page === afterKey.page + 1 || afterDrag.page === 1, `拖动没有翻页：${afterKey.page} → ${afterDrag.page}`);
  log('手指拖动翻页 OK', `${afterDrag.page}/${afterDrag.total}`);

  // 关闭翻页动画
  settings = await openSettings(page);
  await settings.getByRole('button', { name: '关', exact: true }).click();
  const animOff = await page.evaluate(() => localStorage.getItem('oread_turn_animation'));
  check(animOff === 'off', `关闭动画没有保存：${animOff}`);
  await settings.getByRole('button', { name: '收起' }).click();
  await page.keyboard.press('ArrowRight');
  await page.waitForTimeout(350);
  const afterNoAnim = await pagerNum(page);
  check(afterNoAnim.page === afterDrag.page + 1 || afterNoAnim.page === 1, `关动画后翻页失败：${afterDrag.page} → ${afterNoAnim.page}`);
  log('关闭动画后翻页 OK', `${afterNoAnim.page}/${afterNoAnim.total}`);
  settings = await openSettings(page);
  await settings.getByRole('button', { name: '开', exact: true }).click();
  check(await page.evaluate(() => localStorage.getItem('oread_turn_animation')) === 'on', '恢复动画开关失败');
  await settings.getByRole('button', { name: '收起' }).click();
  await page.waitForTimeout(200);

  // 书签：加 → 翻走 → 回到书签 → 删除
  const bmPage = afterNoAnim.page;
  await showChrome(page);
  await page.locator('button[aria-label="书签"]').click({ force: true });
  const bmPanel = page.locator('.panel').filter({ hasText: '书签' }).first();
  await bmPanel.waitFor({ timeout: 10000 });
  await page.getByLabel('书签备注').fill('模拟用户验收');
  await bmPanel.getByRole('button', { name: '加当前页书签' }).click();
  await bmPanel.getByText('模拟用户验收').waitFor({ timeout: 10000 });
  await bmPanel.getByRole('button', { name: '关闭', exact: true }).click();
  await page.waitForTimeout(300);

  await page.keyboard.press('ArrowRight');
  await page.waitForTimeout(450);
  const moved = await pagerNum(page);
  check(moved.page !== bmPage, '加书签后翻页没有离开原页');
  await showChrome(page);
  await page.locator('button[aria-label="书签"]').click({ force: true });
  await bmPanel.waitFor({ timeout: 10000 });
  await bmPanel.locator('.bm-item').filter({ hasText: '模拟用户验收' }).locator('.bm-main').click();
  await page.waitForTimeout(700);
  const backAtBm = await pagerNum(page);
  check(backAtBm.page === bmPage, `书签跳转页码不对：期望 ${bmPage}，实际 ${backAtBm.page}`);
  log('书签新增 / 跳转 OK', `${backAtBm.page}/${backAtBm.total}`);

  await showChrome(page);
  await page.locator('button[aria-label="书签"]').click({ force: true });
  await bmPanel.waitFor({ timeout: 10000 });
  const bmItem = bmPanel.locator('.bm-item').filter({ hasText: '模拟用户验收' });
  await bmItem.getByRole('button', { name: '删除' }).click();
  await bmPanel.getByText('模拟用户验收').waitFor({ state: 'detached', timeout: 10000 });
  await bmPanel.getByRole('button', { name: '关闭', exact: true }).click();
  log('书签删除 OK');

  // 关掉再打开：应回到同一页、同一段
  const snippet = await firstVisiblePara(page);
  check(snippet.length > 0, '关闭前找不到可见段落');
  await showChrome(page);
  await page.locator('button[aria-label="返回书架"]').click({ force: true });
  await page.getByRole('button', { name: '阅读', exact: true }).first().waitFor({ timeout: 20000 });
  await page.waitForTimeout(300);
  await page.getByRole('button', { name: '阅读', exact: true }).first().click();
  await page.waitForFunction(() => document.querySelector('.rd-scroll [data-para]'), null, { timeout: 60000 });
  await page.waitForTimeout(700);
  const reopened = await pagerNum(page);
  const reopenedText = await firstVisiblePara(page);
  check(reopened.page === backAtBm.page, `重新打开没回到原页：期望 ${backAtBm.page}，实际 ${reopened.page}`);
  check(reopenedText.slice(0, 8) === snippet.slice(0, 8), `重新打开段落不一致：${snippet.slice(0, 12)} / ${reopenedText.slice(0, 12)}`);
  log('关闭再打开恢复位置 OK', `${reopened.page}/${reopened.total}`);

  // 滚动模式：滚一段 → 关闭 → 再打开，段落应一致
  settings = await openSettings(page);
  await settings.getByRole('button', { name: '滚动', exact: true }).click();
  await settings.getByRole('button', { name: '收起' }).click();
  await page.waitForTimeout(700);
  await page.mouse.move(195, 400);
  await page.mouse.wheel(0, 900);
  await page.waitForTimeout(900);
  const scrollSnippet = await firstVisiblePara(page);
  check(scrollSnippet.length > 0, '滚动后找不到可见段落');
  await page.locator('button[aria-label="返回书架"]').click({ force: true });
  await page.getByRole('button', { name: '阅读', exact: true }).first().waitFor({ timeout: 20000 });
  await page.getByRole('button', { name: '阅读', exact: true }).first().click();
  await page.waitForFunction(() => document.querySelector('.rd-scroll [data-para]'), null, { timeout: 60000 });
  await page.waitForTimeout(900);
  const scrollBack = await firstVisiblePara(page);
  check(scrollBack.slice(0, 8) === scrollSnippet.slice(0, 8), `滚动位置没恢复：${scrollSnippet.slice(0, 12)} / ${scrollBack.slice(0, 12)}`);
  log('滚动模式位置恢复 OK', scrollBack.slice(0, 16));
  await page.screenshot({ path: `${SHOTS}/user-spa-scroll.png` });

  // ---------- /k ----------
  const kctx = await browser.newContext({
    viewport: { width: 1072, height: 1268 },
    screen: { width: 1072, height: 1268 },
    isMobile: false,
    hasTouch: false,
    deviceScaleFactor: 1,
  });
  const kp = await kctx.newPage();
  kp.on('pageerror', (e) => pageErrors.push(`/k: ${e.message}`));
  await kp.goto(`${BASE}/k`, { waitUntil: 'networkidle' });
  check(kp.url().includes('/k/login'), `/k 没跳到登录页：${kp.url()}`);
  await kp.locator('input[name="username"]').fill('admin');
  await kp.locator('input[name="password"]').fill('admin');
  await Promise.all([kp.waitForURL(/\/k$/), kp.locator('input[type="submit"]').click()]);
  await kp.locator('#k-grid a').first().waitFor({ timeout: 20000 });
  const firstHref = await kp.locator('#k-grid a').first().getAttribute('href');
  const bookKey = new URL(firstHref, BASE).searchParams.get('book');
  check(bookKey, '/k 书架首本书没有 book 参数');
  log('/k 登录 + 书架 OK', bookKey.slice(0, 24));

  await kp.locator('#k-grid a').first().click();
  await kp.waitForURL(/\/k\/read/);
  await kp.locator('#k-stage').waitFor({ timeout: 30000 });
  const kPager = async () => (await kp.locator('#k-bar').innerText()).match(/(\d+)\s*\/\s*(\d+)/)?.slice(1).join('/') || '';
  const kFirst = await kPager();
  const kPos = () => new URL(kp.url()).searchParams;
  const kPageParam = () => `${kPos().get('ch')}:${kPos().get('p')}`;
  const p1 = kPageParam();
  const kText2 = (await kp.locator('#k-stage').innerText()).trim();
  log('/k 阅读页 OK', `页码 ${kFirst}`);

  await kp.getByText('下一页', { exact: true }).click();
  await kp.waitForURL(/\/k\/read/);
  await kp.locator('#k-stage').waitFor({ timeout: 30000 });
  await kp.waitForTimeout(200);
  const kSecond = await kPager();
  check(kPageParam() !== p1, `/k 下一页参数没有变化：${p1}`);
  check(kSecond !== kFirst, `/k 下一页页码没有变化：${kFirst}`);
  log('/k 翻页 OK', `${kFirst} → ${kSecond}`);

  // 换字号：应尽量停在同一段（锚点跨字号）
  const probe = kText2.slice(0, 10);
  const fsHref = await kp.locator('#k-bar a').filter({ hasText: '字体' }).getAttribute('href');
  check(fsHref.includes('ab='), `字体链接没带锚点：${fsHref}`);
  await kp.getByText('字体', { exact: true }).click();
  await kp.waitForURL(/\/k\/read/);
  await kp.locator('#k-stage').waitFor({ timeout: 30000 });
  await kp.waitForTimeout(200);
  const kText3 = (await kp.locator('#k-stage').innerText()).trim();
  check(kText3.includes(probe), `/k 换字号后丢了当前段：${probe}`);
  log('/k 换字号仍停在同一段 OK', await kPager());

  // 回书架再打开：应回到刚才的页
  const beforeShelf = await kPager();
  const beforeText = (await kp.locator('#k-stage').innerText()).trim().slice(0, 12);
  await kp.getByText('书架', { exact: true }).click();
  await kp.waitForURL(/\/k(\?|$)/);
  await kp.locator('#k-grid a').first().waitFor({ timeout: 20000 });
  const links = await kp.locator('#k-grid a').evaluateAll((as) => as.map((a) => a.getAttribute('href')));
  const target = links.find((h) => new URL(h, BASE).searchParams.get('book') === bookKey);
  check(target, '回书架后找不到刚才的书');
  await kp.locator(`#k-grid a[href="${target}"]`).click();
  await kp.waitForURL(/\/k\/read/);
  await kp.locator('#k-stage').waitFor({ timeout: 30000 });
  await kp.waitForTimeout(200);
  const afterShelfPage = await kPager();
  const afterShelfText = (await kp.locator('#k-stage').innerText()).trim();
  check(afterShelfPage === beforeShelf, `/k 回书架再打开页码变了：${beforeShelf} → ${afterShelfPage}`);
  check(afterShelfText.includes(beforeText), `/k 回书架再打开正文不一致：${beforeText}`);
  log('/k 回书架再打开位置 OK', `${afterShelfPage}`);
  await kp.screenshot({ path: `${SHOTS}/user-kindle-read.png` });

  check(pageErrors.length === 0, `页面脚本错误：\n${pageErrors.join('\n')}`);
  log('模拟用户测试全部通过');
} finally {
  await browser.close();
}
