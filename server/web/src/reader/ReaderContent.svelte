<script>
  import { createEventDispatcher, onDestroy } from 'svelte';
  import ReaderPage from './ReaderPage.svelte';
  import ReaderTurnView from './ReaderTurnView.svelte';

  const dispatch = createEventDispatcher();

  export let tocLoading = true;
  export let tocError = '';
  export let current = null;
  export let currentPos = -1;
  export let chapters = [];
  export let info = null;
  export let isPaged = false;
  export let isFade = false;
  export let pages = [];
  export let pageIndex = 0;
  export let pageCount = 1;
  export let viewW = 0;
  export let viewH = 0;
  export let pageW = 0;
  export let pagesPerView = 1;
  export let spread = false;
  export let fontSize = 18;
  export let lineHeight = 1.75;
  export let fontStack = 'serif';
  export let turn = null;
  export let contentLoading = false;
  export let contentError = '';
  export let chapterEmpty = false;
  export let emptyTitle = '';
  export let emptyHint = '';
  export let imgState = {};
  export let nextPos = -1;
  export let controlsVisible = true;
  export let dimOpacity = 0;
  export let autoOn = false;
  export let autoSpeed = 3;
  export let toast = '';

  export let scrollEl = null;
  export let onScroll = () => {};
  export let onReaderClick = () => {};
  export let onTouchStart = () => {};
  export let onTouchEnd = () => {};
  export let onTouchCancel = () => {};
  export let onWheel = () => {};
  export let loadAll = () => {};
  export let retryChapter = () => {};
  export let openChapter = () => {};
  export let currentRatio = () => 0;
  export let retryImage = () => {};
  export let onImgError = () => {};
  export let toggleToc = () => {};
  export let stopAuto = () => {};
  export let prevPage = () => {};
  export let nextPage = () => {};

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
  // 仿真模式的常驻透印：每页背面以镜像、低透明度垫在正文下方。
  // 只画当前这一屏，避免整章页面都复制一遍拖慢渲染。
  $: ghostOn = isFade && isPaged;
  function ghostOf(vi, slot) {
    // 只给当前屏画透印：整章所有页面都复制会明显拖慢长章节。
    if (!ghostOn || vi !== pageIndex) return null;
    const base = vi * pagesPerView + slot;
    // 单页：背面是下一页；跨页：左页背面是上一页，右页背面是下一页。
    const idx = pagesPerView === 2 ? (slot === 0 ? base - 1 : base + 1) : base + 1;
    return idx >= 0 && idx < pages.length ? pages[idx] : null;
  }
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
              {@const ghost = ghostOf(vi, slot)}
              <div class="rd-page-wrap" style={`width:${pageW}px;height:${viewH}px;`}>
                {#if ghost}
                  <div class="rd-page-ghost" aria-hidden="true" inert>
                    <ReaderPage
                      page={ghost}
                      pageW={pageW}
                      pageH={viewH}
                      fixed
                      {fontSize}
                      {lineHeight}
                      {fontStack}
                      {imgState}
                      {onImgError}
                      {retryImage}
                    />
                  </div>
                {/if}
                <div class="rd-page-main">
                  <ReaderPage
                    page={pages[vi * pagesPerView + slot]}
                    pageW={pageW}
                    pageH={viewH}
                    fixed
                    {fontSize}
                    {lineHeight}
                    {fontStack}
                    {imgState}
                    {onImgError}
                    {retryImage}
                  />
                </div>
              </div>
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

  {#if isFade && turn}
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
    <span class="pager-num">{pageIndex + 1} / {pageCount}</span>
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
  }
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
  .rd-page-wrap {
    position: relative;
    flex: 0 0 auto;
  }
  .rd-page-main {
    position: relative;
    z-index: 1;
    height: 100%;
  }
  /* 常驻纸背透印：镜像 + 低透明度垫在正文下方，只做视觉，不参与点击和选择。 */
  .rd-page-ghost {
    position: absolute;
    inset: 0;
    z-index: 0;
    overflow: hidden;
    opacity: 0.08;
    /* 略糊一点，避免镜像文字和正文一样清晰、抢读。 */
    filter: blur(0.4px);
    transform: scaleX(-1);
    transform-origin: 50% 50%;
    pointer-events: none;
    user-select: none;
    -webkit-user-select: none;
  }
  :global(.theme-dark) .rd-page-ghost { opacity: 0.12; }
  /* 墨水屏：透印会产生残影和灰底，直接关掉。 */
  :global(.theme-eink) .rd-page-ghost { display: none; }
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
    transition: opacity 0.14s ease;
  }
  .rd-pager.hidden {
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    /* 与顶栏一致：收起更快。 */
    transition-duration: 0.07s;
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
