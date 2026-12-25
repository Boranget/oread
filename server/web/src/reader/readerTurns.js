// 翻页状态机：仿真翻页动画、快速连翻合并、跨章预排版衔接、绝对页跳转。
// 从 Reader.svelte 原样下沉。队列自身状态（turn/turnSeq/turnResolve/turnFallback/
// navPending/navBurst/navBurstAt/navBurstTimer/turning/navGen/paginatePending）
// 留在控制器内部；页面状态一律通过 getter/setter 注入，不复制状态。
// tick / 计时器 / 减少动效判断均可注入，纯逻辑可在 node --test 下覆盖。

import { turnStep } from './readerTurn.js';
import { TURN_COVER, TURN_NONE, turnDurationFor, turnPlan } from './readerTurnPlan.js';
import { clamp } from './readerMath.js';

function defaultNow() {
  return typeof performance !== 'undefined' ? performance.now() : Date.now();
}

function defaultReducedMotion() {
  return (
    typeof window !== 'undefined' &&
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  );
}

export function createTurnController({
  tick,
  getScrollEl,
  getViewW,
  getPages,
  setPages,
  getPageIndex,
  setPageIndex,
  getPageCount,
  countForPages,
  getCurrent,
  getCurrentPos,
  setCurrentPos,
  setCurrent,
  getContentLoading,
  setContentLoading,
  setContentError,
  setRestored,
  getNextPos,
  getPrevPos,
  getAutoOn,
  setSuppress,
  getIsPaged,
  getIsFade,
  getSpread,
  getTurnAnimation = () => true,
  getPageW,
  loadChapterPages,
  schedulePaginate,
  applyPageScroll,
  progress,
  stats,
  showToast,
  blocksPlainChars,
  autoStop,
  openChapter,
  onTurnChange = () => {},
  now = defaultNow,
  setTimer = (fn, ms) => setTimeout(fn, ms),
  clearTimer = (h) => clearTimeout(h),
  prefersReducedMotion = defaultReducedMotion,
} = {}) {
  let turn = null;
  // 每次翻页递增，让翻页层重新触发 CSS animation。
  let turnSeq = 0;
  let turnResolve = null;
  let turnFallback = null;
  // 快速连翻：记录相对 committed 页的待翻页数，动画结束后继续消费。
  let navPending = 0;
  // 最近一小段时间内的翻页输入次数：用于缩短动画、合并多页。
  let navBurst = 0;
  let navBurstAt = 0;
  let navBurstTimer = null;
  let turning = false;
  // 每次取消翻页队列递增：网络加载跨章页期间用户跳章/重排时，
  // 旧的 pump 循环不能再用过期目标提交。
  let navGen = 0;
  // 翻页动画期间图片加载完成会请求重排，先记下来，动画提交后再排。
  let paginatePending = false;
  // 手指跟随（仅单页覆盖、章内相邻页）：拖动期间先不提交，
  // 松手后按阈值决定翻过去或弹回。dragState 只存本次拖动的目标。
  let dragging = false;
  let dragState = null;

  function setTurn(v) {
    turn = v;
    onTurnChange(v);
  }

  function planFor(backlog = 0, burst = 0) {
    return turnPlan({
      paged: getIsPaged(),
      fade: getIsFade(),
      spread: getSpread(),
      animate: getTurnAnimation(),
      reducedMotion: prefersReducedMotion(),
      backlog,
      burst,
    });
  }

  // 取消当前动画与排队中的翻页。重排、跳章、模式切换都走这里，
  // 保证不会留下半截动画或旧目标。
  function cancelTurnQueue() {
    navGen += 1;
    navPending = 0;
    navBurst = 0;
    dragging = false;
    dragState = null;
    clearTimer(navBurstTimer);
    navBurstTimer = null;
    paginatePending = false;
    clearTimer(turnFallback);
    turnFallback = null;
    if (turnResolve) {
      const resolve = turnResolve;
      turnResolve = null;
      resolve(false);
    }
    setTurn(null);
  }

  function onTurnEnd(e) {
    if (!turn || (e.detail && e.detail.id !== turn.id)) return;
    if (turnResolve) {
      const resolve = turnResolve;
      turnResolve = null;
      resolve(true);
    }
  }

  // 记录一次用户翻页输入。700ms 内没有新输入就回到单翻节奏。
  // 如果当前动画还在播，顺便把它也加速：CSS 动画改 duration 不会重播，
  // 只会按新时长重新计算进度，表现为“页面突然翻快了一点”，不会倒退。
  function noteNavInput() {
    if (planFor().kind === TURN_NONE) return;
    const t = now();
    if (t - navBurstAt > 520) navBurst = 0;
    navBurst = Math.min(12, navBurst + 1);
    navBurstAt = t;
    clearTimer(navBurstTimer);
    navBurstTimer = setTimer(() => {
      navBurst = 0;
      navBurstTimer = null;
    }, 700);
    if (turn && turn.run) {
      const next = turnDurationFor(turn.mode, navPending, navBurst, prefersReducedMotion());
      if (next < turn.duration) setTurn({ ...turn, duration: next });
    }
  }

  // 等两帧：第一帧让翻页层真正画到屏幕上，第二帧确认这一帧已经提交。
  // 可见页面只等真实 rAF；标签页不可见（rAF 被暂停）时直接放行。
  function nextPaint() {
    return new Promise((resolve) => {
      let done = false;
      const onVisibility = () => {
        if (typeof document !== 'undefined' && document.visibilityState === 'hidden') finish();
      };
      const cleanup = () => {
        if (typeof document !== 'undefined') {
          document.removeEventListener('visibilitychange', onVisibility);
        }
      };
      const finish = () => {
        if (done) return;
        done = true;
        cleanup();
        resolve();
      };
      if (typeof requestAnimationFrame !== 'function') {
        setTimeout(finish, 0);
        return;
      }
      if (typeof document !== 'undefined') {
        document.addEventListener('visibilitychange', onVisibility);
        if (document.visibilityState === 'hidden') {
          finish();
          return;
        }
      }
      requestAnimationFrame(() => requestAnimationFrame(finish));
    });
  }

  // 提交目标页：先把底层页带滚到目标页，确认绘制后再移除翻页层。
  // 动画期间底层一直停在 committed 页，所以即使翻页层晚一帧，也只会看到旧页。
  async function commitTurn(target, id) {
    const cross = target.chapterIndex !== getCurrentPos();
    if (cross) {
      setCurrentPos(target.chapterIndex);
      setCurrent(target.data);
      setContentLoading(false);
      setContentError('');
      setRestored(true);
      stats.addChapter(target.chapterIndex, blocksPlainChars(target.data && target.data.blocks));
    }
    setPages(target.pages);
    const count = countForPages(target.pages);
    setPageIndex(clamp(target.pageIndex, 0, Math.max(0, count - 1)));
    await tick();
    const scrollEl = getScrollEl();
    if (scrollEl) {
      setSuppress(true);
      scrollEl.scrollLeft = getPageIndex() * Math.max(1, getViewW());
    }
    // 动画层撤掉前要等底层页带真正画到新页，否则最后一帧可能闪回旧页。
    // waitPaint 由翻页方案决定，避免这里再判断具体模式。
    if (turn && turn.waitPaint) await nextPaint();
    if (!id || (turn && turn.id === id)) setTurn(null);
    setSuppress(false);
    const ratio = count > 1 ? getPageIndex() / (count - 1) : 0;
    progress.recordRatio(ratio);
    if (cross) progress.saveNow(ratio);
  }

  // 一轮翻页。具体用覆盖、3D 还是直接换页由 turnPlan 决定；
  // 这里只负责建动画层、等结束、提交，不再判断阅读模式。
  async function animateTurn(target, dir, duration) {
    const plan = planFor();
    if (plan.kind === TURN_NONE) {
      await commitTurn(target, 0);
      return true;
    }
    const ms = duration || plan.duration;
    const id = ++turnSeq;
    setTurn({
      id,
      run: false,
      mode: plan.kind,
      waitPaint: plan.waitPaint,
      dir,
      spread: getSpread(),
      oldIndex: getPageIndex(),
      oldPages: getPages(),
      newIndex: target.pageIndex,
      newPages: target.pages,
      pageW: getPageW(),
      duration: ms,
    });
    await tick();
    await nextPaint();
    if (!turn || turn.id !== id) return false;
    // 先把 resolve 挂好再启动动画：prefers-reduced-motion 下动画只有 1ms，
    // 可能在 tick 之前就结束；晚挂 resolve 会让这次翻页白等 2.5s 兜底。
    let settle = null;
    const ended = new Promise((resolve) => {
      settle = resolve;
      turnResolve = resolve;
    });
    setTurn({ ...turn, run: true });
    await tick();
    clearTimer(turnFallback);
    turnFallback = setTimer(() => settle(false), 2500);
    const done = await ended;
    clearTimer(turnFallback);
    turnFallback = null;
    turnResolve = null;
    if (!done && (!turn || turn.id !== id)) return false;
    await commitTurn(target, id);
    return true;
  }

  // 快速连翻：pending 是相对 committed 的页数，动画结束后继续消费。
  // 每一轮动画的旧页都来自 committed，不会拿“还没显示过的页”当动画起点。
  // 连按时一次动画可以跨多页（turnStep），把积压快速消费掉。
  async function pump() {
    if (turning || dragging || navPending === 0) return;
    turning = true;
    const gen = navGen;
    try {
      while (navPending !== 0) {
        if (gen !== navGen) break;
        if (!getCurrent() || getContentLoading() || !getIsPaged()) break;
        const backlog = navPending;
        const dir = Math.sign(backlog);
        // 本章内先合并连翻；到章边界后只跨一页，进入下一章再继续合并。
        const room = dir > 0 ? getPageCount() - 1 - getPageIndex() : getPageIndex();
        const want = Math.min(Math.abs(backlog), turnStep(backlog), Math.max(0, room));
        let target = null;
        let consumed = 0;
        if (want > 0) {
          target = {
            chapterIndex: getCurrentPos(),
            pageIndex: getPageIndex() + dir * want,
            pages: getPages(),
            data: getCurrent(),
          };
          consumed = dir * want;
        } else {
          const pos = dir > 0 ? getNextPos() : getPrevPos();
          if (pos < 0) {
            showToast(dir > 0 ? '已经是最后一页' : '已经是第一页');
            navPending = 0;
            break;
          }
          const loaded = await loadChapterPages(pos);
          // 等网络期间用户可能已跳章/重排：旧目标必须丢弃。
          if (gen !== navGen) break;
          // 等网络期间用户可能又按了反方向：让下一轮 pump 重新判断。
          if (!navPending || Math.sign(navPending) !== dir) break;
          if (!loaded) {
            navPending = 0;
            break;
          }
          target = {
            chapterIndex: pos,
            pageIndex: dir > 0 ? 0 : Math.max(0, countForPages(loaded.pages) - 1),
            pages: loaded.pages,
            data: loaded.data,
          };
          consumed = dir;
        }
        const plan = planFor(navPending, navBurst);
        const ok = await animateTurn(target, dir, plan.duration);
        if (gen !== navGen) break;
        if (!ok) {
          navPending = 0;
          break;
        }
        navPending -= consumed;
      }
    } finally {
      turning = false;
      if (paginatePending) {
        paginatePending = false;
        schedulePaginate();
      }
      if (navPending !== 0 && getCurrent() && !getContentLoading()) void pump();
    }
  }

  // ---- 手指跟随（单页覆盖、章内相邻页）----
  // 只接管“当前页 → 下一/上一页”这种确定目标；跨章、双页、仿真翻页都返回 false，
  // 继续走原有手势/原生滚动，避免拖动到一半才发现没有目标页。

  function beginDrag(dir) {
    if (dir !== 1 && dir !== -1) return false;
    if (!getIsPaged() || getIsFade() || getSpread()) return false;
    if (getTurnAnimation() === false) return false;
    if (turning || dragging || navPending !== 0) return false;
    if (!getCurrent() || getContentLoading() || !getScrollEl()) return false;
    if (planFor().kind !== TURN_COVER) return false;
    const idx = getPageIndex();
    if (dir > 0 ? idx >= getPageCount() - 1 : idx <= 0) return false;
    const target = {
      chapterIndex: getCurrentPos(),
      pageIndex: idx + dir,
      pages: getPages(),
      data: getCurrent(),
    };
    const id = ++turnSeq;
    dragging = true;
    dragState = { id, dir, target };
    // 拖动期间底层页带保持不动，也禁止滚动事件改写页码。
    // 起点前可能有几像素原生横向滚动，先拨回整页位置。
    setSuppress(true);
    const el = getScrollEl();
    if (el) el.scrollLeft = idx * Math.max(1, getViewW());
    setTurn({
      id,
      run: false,
      drag: true,
      dragRelease: false,
      dragProgress: 0,
      mode: TURN_COVER,
      waitPaint: false,
      dir,
      spread: false,
      oldIndex: idx,
      oldPages: getPages(),
      newIndex: target.pageIndex,
      newPages: target.pages,
      pageW: getPageW(),
      duration: 0,
    });
    return true;
  }

  // progress：0=还在起点，1=完全翻到目标页。手势层传入 0..1。
  function updateDrag(progress) {
    if (!dragging || !turn || !turn.drag) return;
    const p = clamp(Number(progress) || 0, 0, 1);
    if (turn.dragProgress === p) return;
    setTurn({ ...turn, dragProgress: p });
  }

  // 松手：达阈值就补完剩余距离并提交，否则弹回起点并丢弃这一翻。
  async function endDrag(commit) {
    const st = dragState;
    if (!dragging || !st || !turn || turn.id !== st.id) return false;
    dragging = false;
    dragState = null;
    const { id, dir, target } = st;
    const p = clamp(Number(turn.dragProgress) || 0, 0, 1);
    // next：叶面 x 从 (1-p)*W 走向 0；prev：从 p*W 走向 W。
    const finishAt = commit ? (dir > 0 ? 0 : 1) : dir > 0 ? 1 : 0;
    const distance = Math.abs(finishAt - p);
    if (distance < 0.01) {
      setTurn(null);
      if (commit) await commitTurn(target, 0);
      else setSuppress(false);
      if (navPending !== 0) void pump();
      return commit;
    }
    let settle = null;
    const ended = new Promise((resolve) => {
      settle = resolve;
      turnResolve = resolve;
    });
    const ms = Math.max(1, Math.round(planFor().duration * distance));
    setTurn({
      ...turn,
      run: true,
      dragRelease: true,
      dragProgress: finishAt,
      duration: ms,
      waitPaint: false,
    });
    await tick();
    clearTimer(turnFallback);
    turnFallback = setTimer(() => settle(false), ms + 400);
    await ended;
    clearTimer(turnFallback);
    turnFallback = null;
    turnResolve = null;
    if (!turn || turn.id !== id) return false;
    if (commit) {
      await commitTurn(target, id);
      if (navPending !== 0) void pump();
      return true;
    }
    setTurn(null);
    setSuppress(false);
    if (navPending !== 0) void pump();
    return false;
  }

  // 绝对页跳转（自动翻页、页码按钮）。相邻页在仿真模式下走动画，
  // 远距离跳转直接定位，避免一次播放多轮动画。
  async function setPage(idx, smooth = true) {
    if (!getIsPaged() || !getScrollEl() || getContentLoading()) return;
    const target = clamp(idx, 0, getPageCount() - 1);
    if (target === getPageIndex()) return;
    if (getIsFade()) {
      if (target === getPageIndex() + 1) {
        navPending += 1;
        void pump();
        return;
      }
      if (target === getPageIndex() - 1) {
        navPending -= 1;
        void pump();
        return;
      }
      cancelTurnQueue();
      setPageIndex(target);
      applyPageScroll();
      progress.recordRatio(getPageCount() > 1 ? target / (getPageCount() - 1) : 0);
      return;
    }
    setPageIndex(target);
    getScrollEl().scrollTo({
      left: target * Math.max(1, getViewW()),
      behavior: smooth ? 'smooth' : 'auto',
    });
    progress.recordRatio(getPageCount() > 1 ? target / (getPageCount() - 1) : 0);
    progress.cancelSnap();
  }

  function prevPage() {
    if (getAutoOn()) autoStop();
    if (!getScrollEl() || getContentLoading()) return;
    if (getIsPaged()) {
      if (getPageIndex() > 0 || getPrevPos() >= 0) {
        navPending -= 1;
        noteNavInput();
        void pump();
      } else {
        showToast('已经是第一页');
      }
      return;
    }
    const el = getScrollEl();
    if (el.scrollTop <= 2) {
      if (getPrevPos() >= 0) openChapter(getPrevPos(), { ratio: 0.999 });
      else showToast('已经是第一页');
      return;
    }
    el.scrollBy({ top: -Math.max(120, el.clientHeight * 0.9), behavior: 'smooth' });
  }

  function nextPage() {
    if (getAutoOn()) autoStop();
    if (!getScrollEl() || getContentLoading()) return;
    if (getIsPaged()) {
      if (getPageIndex() < getPageCount() - 1 || getNextPos() >= 0) {
        navPending += 1;
        noteNavInput();
        void pump();
      } else {
        showToast('已经是最后一页');
      }
      return;
    }
    const el = getScrollEl();
    const max = el.scrollHeight - el.clientHeight;
    if (el.scrollTop >= max - 2) {
      if (getNextPos() >= 0) openChapter(getNextPos(), { ratio: 0 });
      else showToast('已经是最后一页');
      return;
    }
    el.scrollBy({ top: Math.max(120, el.clientHeight * 0.9), behavior: 'smooth' });
  }

  return {
    cancelTurnQueue,
    onTurnEnd,
    noteNavInput,
    nextPaint,
    commitTurn,
    animateTurn,
    pump,
    setPage,
    prevPage,
    nextPage,
    beginDrag,
    updateDrag,
    endDrag,
    // 供编排层查询/传递的内部状态（不导出可变引用，避免绕过队列）
    getTurn: () => turn,
    isTurning: () => turning,
    markPaginatePending: () => {
      paginatePending = true;
    },
    getNavPending: () => navPending,
    getNavBurst: () => navBurst,
  };
}
