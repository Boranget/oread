<script>
  import { createEventDispatcher, onDestroy } from 'svelte';
  import ReaderPage from './ReaderPage.svelte';
  import ReaderCoverView from './ReaderCoverView.svelte';
  import ReaderTurnView from './ReaderTurnView.svelte';
  import PageSurface from './PageSurface.svelte';
  import { faceFor } from './readerFaces.js';

  const dispatch = createEventDispatcher();

  // 会话（数据 + 加载动作）与视图（排版 + 交互动作）两组 prop，
  // 避免 49 个平铺字段继续膨胀；scrollEl 仍需双向绑定，单独保留。
  export let session = {};
  export let view = {};
  export let scrollEl = null;

  let tocLoading,
    tocError,
    current,
    currentPos,
    chapters,
    info,
    contentLoading,
    contentError,
    chapterEmpty,
    emptyTitle,
    emptyHint,
    nextPos,
    currentRatio,
    loadAll,
    retryChapter,
    openChapter,
    isPaged,
    isFade,
    pages,
    pageIndex,
    pageCount,
    viewW,
    viewH,
    pageW,
    pagesPerView,
    spread,
    fontSize,
    lineHeight,
    fontStack,
    turn,
    imgState,
    controlsVisible,
    dimOpacity,
    autoOn,
    autoSpeed,
    toast,
    onScroll,
    onReaderClick,
    onTouchStart,
    onTouchEnd,
    onTouchCancel,
    onWheel,
    retryImage,
    onImgError,
    toggleToc,
    stopAuto,
    prevPage,
    nextPage;

  $: ({
    tocLoading = true,
    tocError = '',
    current = null,
    currentPos = -1,
    chapters = [],
    info = null,
    contentLoading = false,
    contentError = '',
    chapterEmpty = false,
    emptyTitle = '',
    emptyHint = '',
    nextPos = -1,
    currentRatio = () => 0,
    loadAll = () => {},
    retryChapter = () => {},
    openChapter = () => {},
  } = session);
  $: ({
    isPaged = false,
    isFade = false,
    pages = [],
    pageIndex = 0,
    pageCount = 1,
    viewW = 0,
    viewH = 0,
    pageW = 0,
    pagesPerView = 1,
    spread = false,
    fontSize = 18,
    lineHeight = 1.75,
    fontStack = 'serif',
    turn = null,
    imgState = {},
    controlsVisible = true,
    dimOpacity = 0,
    autoOn = false,
    autoSpeed = 3,
    toast = '',
    onScroll = () => {},
    onReaderClick = () => {},
    onTouchStart = () => {},
    onTouchMove = () => {},
    onTouchEnd = () => {},
    onTouchCancel = () => {},
    onWheel = () => {},
    retryImage = () => {},
    onImgError = () => {},
    toggleToc = () => {},
    stopAuto = () => {},
    prevPage = () => {},
    nextPage = () => {},
  } = view);

  // 翻页动画一开始就把页码指向目标页：新页在动画中段已经可读，
  // 若等动画结束才跳页码，用户会觉得“明明翻过去了还显示旧页码”。
  $: pagerIndex =
    turn && turn.run && Number.isFinite(turn.newIndex) ? turn.newIndex : pageIndex;
  $: pagerCount =
    turn && turn.run && Array.isArray(turn.newPages)
      ? Math.max(1, Math.ceil(turn.newPages.length / Math.max(1, pagesPerView)))
      : pageCount;

  // 慢链路提示：加载超过 8s 仍未完成时明确告诉用户“还在等”。
  let slow = false;
  let slowTimer = null;
  $: loading = tocLoading || contentLoading;
  $: if (loading) {
    if (!slowTimer && typeof setTimeout !== 'undefined') {
      slowTimer = setTimeout(() => {
        slow = true;
      }, 8000);
    }
  } else {
    if (slowTimer) {
      clearTimeout(slowTimer);
      slowTimer = null;
    }
    slow = false;
  }
  onDestroy(() => {
    if (slowTimer) clearTimeout(slowTimer);
  });

  $: viewSlots = Array.from({ length: Math.max(1, pageCount) }, (_, i) => i);
  $: pageSlots = Array.from({ length: Math.max(1, pagesPerView) }, (_, i) => i);
  // 面只随 pages / 跨页模式变化，翻页时复用同一批对象，避免整条页带反复重建。
  $: faces = Array.isArray(pages)
    ? pages.map((_, index) => faceFor(pages, index, { spread: pagesPerView === 2 }))
    : [];
  // 仿真模式的常驻透印：每页背面以镜像、低透明度垫在正文下方。
  // 只画当前这一屏，避免整章页面都复制一遍拖慢渲染。
  $: ghostOn = isFade && isPaged;
  $: hasPages = Array.isArray(pages) && pages.length > 0;
  $: showInitialLoading = (tocLoading || (contentLoading && !hasPages)) && !tocError;
  $: showError = !!contentError && !hasPages;
</script>

<div class="rd-viewport">
  <div
    class="rd-scroll"
    class:mode-paged={isPaged}
    class:spread-mode={spread && isPaged}
    bind:this={scrollEl}
    on:scroll={onScroll}
    on:click={onReaderClick}
    on:touchstart={onTouchStart}
    on:touchmove={onTouchMove}
    on:touchend={onTouchEnd}
    on:touchcancel={onTouchCancel}
    on:wheel={onWheel}
  >
    {#if tocLoading}
      <div class="rd-state">
        <div class="spinner"></div>
        <p>正在打开书籍…</p>
        <p class="rd-muted">首次加载目录可能需要几秒</p>
        {#if slow}<p class="rd-muted">网络较慢，仍在等待书源响应…</p>{/if}
      </div>
    {:else if tocError}
      <div class="rd-state">
        <p class="rd-error">{tocError}</p>
        <button class="rd-btn solid" on:click={loadAll}>重试</button>
      </div>
    {:else if showInitialLoading}
      <div class="rd-state">
        <div class="spinner"></div>
        <p>{current ? '正在排版正文…' : '加载正文…'}</p>
        {#if slow}<p class="rd-muted">网络较慢，仍在等待书源响应…</p>{/if}
      </div>
    {:else if showError}
      <div class="rd-state">
        <p class="rd-error">{contentError}</p>
        <div class="err-actions">
          <button class="rd-btn solid" on:click={() => openChapter(currentPos, { ratio: currentRatio() })}>重试本章</button>
        </div>
      </div>
    {:else if !current}
      <div class="rd-state">
        <p>还没有可阅读的正文。</p>
        <button class="rd-btn" on:click={toggleToc}>打开目录</button>
      </div>
    {:else if chapterEmpty}
      <div class="rd-state rd-empty" role="status">
        <p class="rd-empty-title">{emptyTitle}</p>
        <p class="rd-muted">{emptyHint}</p>
        <div class="err-actions">
          <button class="rd-btn solid" on:click={retryChapter}>重试本章</button>
          {#if nextPos >= 0}
            <button class="rd-btn" on:click={() => openChapter(nextPos, { ratio: 0 })}>下一章</button>
          {/if}
          <button class="rd-btn" on:click={toggleToc}>目录</button>
        </div>
      </div>
    {:else if isPaged}
      <div class="rd-strip" style={`width:${Math.max(1, pageCount) * viewW}px;`}>
        {#each viewSlots as vi}
          <div class="rd-view" style={`width:${viewW}px;height:${viewH}px;`}>
            {#each pageSlots as slot}
              {@const face = faces[vi * pagesPerView + slot] || null}
              <PageSurface
                {face}
                pageW={pageW}
                pageH={viewH}
                showGhost={ghostOn && vi === pageIndex}
                {fontSize}
                {lineHeight}
                {fontStack}
                {imgState}
                {onImgError}
                {retryImage}
              />
            {/each}
          </div>
        {/each}
      </div>
    {:else}
      <div class="rd-flow">
        <ReaderPage
          page={pages[0]}
          pageW={pageW}
          pageH={0}
          fixed={false}
          {fontSize}
          {lineHeight}
          {fontStack}
          {imgState}
          {onImgError}
          {retryImage}
        />
      </div>
    {/if}
  </div>

  {#if spread && isPaged}
    <div class="rd-gutter" aria-hidden="true"></div>
  {/if}

  {#if turn && turn.mode === 'cover'}
    <ReaderCoverView
      {turn}
      {viewW}
      {viewH}
      {pageW}
      {fontSize}
      {lineHeight}
      {fontStack}
      {imgState}
      {onImgError}
      {retryImage}
      on:done={(e) => dispatch('turnend', e.detail)}
    />
  {:else if isFade && turn}
    <ReaderTurnView
      {turn}
      {viewW}
      {viewH}
      {pageW}
      {fontSize}
      {lineHeight}
      {fontStack}
      {imgState}
      {onImgError}
      {retryImage}
      on:done={(e) => dispatch('turnend', e.detail)}
    />
  {/if}
</div>

<div class="dim-layer" style={`opacity:${dimOpacity}`}></div>

{#if isPaged && hasPages && !contentLoading && !chapterEmpty}
  <div class="rd-pager" class:hidden={!controlsVisible}>
    <button class="rd-btn" on:click={prevPage}>‹ 上一页</button>
    <span class="pager-num">{pagerIndex + 1} / {pagerCount}</span>
    <button class="rd-btn" on:click={nextPage}>下一页 ›</button>
  </div>
{/if}

{#if autoOn}
  <button class="auto-pill" on:click={() => stopAuto()} aria-label="暂停自动滚动">
    自动滚动 {autoSpeed} 档 · 暂停
  </button>
{/if}

{#if toast}<div class="rd-toast">{toast}</div>{/if}

<style>
  .rd-btn {
    background: transparent;
    color: var(--rd-fg);
    border: 1px solid var(--rd-border);
    border-radius: 8px;
    padding: 7px 12px;
    font-size: 13px;
    min-height: 38px;
    white-space: nowrap;
  }
  .rd-btn:hover { background: var(--rd-border); }
  .rd-btn.solid { background: var(--rd-accent); color: #fff; border-color: var(--rd-accent); }
  .rd-btn:disabled { opacity: 0.4; }
  .rd-viewport {
    flex: 1;
    min-height: 0;
    position: relative;
    display: flex;
    /* 纸纹铺满整个阅读区，而不只是 780px 正文栏；单页居中时不会再出现
       一块带纹理的矩形浮在纯色背景上。翻页层的纸片另有不透明纸面。 */
    background-color: var(--rd-bg);
    background-image:
      var(--rd-paper-noise),
      var(--rd-paper-mottle),
      linear-gradient(
        180deg,
        rgba(255, 251, 240, 0.06),
        rgba(150, 110, 60, 0.018) 55%,
        rgba(120, 85, 45, 0.025)
      );
    background-size: 140px 140px, 260px 260px, 100% 100%;
  }
  :global(.theme-dark) .rd-viewport {
    background-image:
      var(--rd-paper-noise),
      var(--rd-paper-mottle),
      linear-gradient(180deg, rgba(255, 255, 255, 0.035), transparent 58%, rgba(0, 0, 0, 0.06));
  }
  :global(.theme-eink) .rd-viewport { background-image: none; }
  .rd-scroll {
    flex: 1;
    min-width: 0;
    overflow-y: auto;
    overflow-x: hidden;
    -webkit-overflow-scrolling: touch;
    overscroll-behavior: contain;
    position: relative;
    user-select: text;
    -webkit-user-select: text;
    -webkit-touch-callout: default;
  }
  .rd-scroll.mode-paged {
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-width: none;
  }
  .rd-scroll.mode-paged::-webkit-scrollbar { display: none; }
  /* 横向页带：每一屏是一个 view，跨页时 view 内并排两页。 */
  .rd-strip {
    display: flex;
    height: 100%;
  }
  .rd-view {
    flex: 0 0 auto;
    display: flex;
    overflow: hidden;
  }
  .rd-flow {
    display: flex;
    justify-content: center;
    min-height: 100%;
  }
  .rd-gutter {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 50%;
    width: 1px;
    background: var(--rd-border);
    opacity: 0.7;
    pointer-events: none;
    z-index: 3;
  }
  .rd-state {
    padding: 48px 24px;
    text-align: center;
    color: var(--rd-muted);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    font-size: 13px;
  }
  .rd-state.slim { padding: 20px; }
  .rd-empty { padding: 28px 8px; text-align: center; }
  .rd-empty-title { font-size: 15px; font-weight: 600; margin: 0; }
  .rd-error { color: #c0392b; font-size: 13px; margin: 0; }
  :global(.theme-dark) .rd-error { color: #e88; }
  .rd-muted { color: var(--rd-muted); }
  .spinner {
    width: 22px; height: 22px;
    border: 2px solid var(--rd-border);
    border-top-color: var(--rd-accent);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }

  .dim-layer {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    left: 0;
    background: #000;
    pointer-events: none;
    z-index: 21;
    transition: opacity 0.2s;
  }

  .rd-pager {
    position: absolute;
    right: 0;
    bottom: calc(6px + env(safe-area-inset-bottom));
    left: 0;
    z-index: 23;
    width: max-content;
    margin: 0 auto;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 5px 8px;
    background: var(--rd-panel);
    border: 1px solid var(--rd-border);
    border-radius: 999px;
    box-shadow: 0 2px 10px rgba(0,0,0,0.14);
    font-size: 12px;
    color: var(--rd-muted);
    /* 与顶栏保持一致：visibility 延后到淡出结束，收起不再硬切。 */
    transition: opacity 0.16s ease, visibility 0s linear 0s;
  }
  .rd-pager.hidden {
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    transition: opacity 0.13s ease, visibility 0s linear 0.13s;
  }
  .rd-pager .rd-btn { min-height: 32px; padding: 4px 10px; border: none; }
  .pager-num { min-width: 54px; text-align: center; font-variant-numeric: tabular-nums; }
  .auto-pill {
    position: fixed;
    right: 10px;
    bottom: calc(58px + env(safe-area-inset-bottom));
    z-index: 24;
    background: var(--rd-accent);
    color: #fff;
    border: none;
    border-radius: 999px;
    padding: 8px 14px;
    font-size: 12px;
    box-shadow: 0 2px 10px rgba(0,0,0,0.2);
  }
  .rd-toast {
    position: fixed;
    left: 50%;
    bottom: calc(110px + env(safe-area-inset-bottom));
    transform: translateX(-50%);
    z-index: 29;
    background: rgba(0,0,0,0.78);
    color: #fff;
    padding: 8px 14px;
    border-radius: 8px;
    font-size: 13px;
    max-width: 80vw;
    text-align: center;
  }

  .err-actions { display: flex; gap: 10px; justify-content: center; flex-wrap: wrap; margin-top: 10px; }
</style>
