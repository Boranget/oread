<script>
  import { onDestroy } from 'svelte';

  export let tocLoading = true;
  export let tocError = '';
  export let current = null;
  export let currentPos = -1;
  export let chapters = [];
  export let info = null;
  export let isPaged = false;
  export let pageIndex = 0;
  export let pageCount = 1;
  export let contentStyle = '';
  export let viewW = 0;
  export let viewH = 0;
  export let spread = false;
  export let turn = null;
  export let displayTitle = '';
  export let displayParas = [];
  export let contentLoading = false;
  export let contentError = '';
  export let chapterEmpty = false;
  export let emptyTitle = '';
  export let emptyHint = '';
  export let imgState = {};
  export let prevPos = -1;
  export let nextPos = -1;
  export let controlsVisible = true;
  export let dimOpacity = 0;
  export let autoOn = false;
  export let autoSpeed = 3;
  export let toast = '';

  // 滚动容器通过 Svelte 原生双向绑定交给父组件（bind:scrollEl）。
  // 不要改回函数 prop：函数 prop 在 Svelte 里每次 $set 都被判定为“已变化”，
  // 子组件在响应式语句里调用它就会和父组件形成更新回环。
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

  // 慢链路提示：加载超过 8s 仍未完成时明确告诉用户“还在等”，
  // 避免把域名/Funnel 抖动误认为阅读器卡死。计时器只用于文案，不参与请求控制。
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
    {:else}
      <div
        class="rd-content"
        class:paged={isPaged}
        class:spread
        style={contentStyle}
      >
        <div class="rd-meta">
          {#if info?.author}<span>{info.author}</span>{/if}
          {#if info?.origin_name}<span class="dot">·</span><span>{info.origin_name}</span>{/if}
          <span class="dot">·</span><span>第 {currentPos + 1} / {chapters.length} 章</span>
          {#if isPaged}<span class="dot">·</span><span>{pageIndex + 1} / {pageCount} 页</span>{/if}
        </div>

        {#if current && current.stale}
          <div class="stale-hint" role="note">书源暂不可用，显示已缓存内容</div>
        {/if}

        {#if contentLoading && !current}
          <div class="rd-state slim"><div class="spinner"></div><p>加载正文…</p></div>
        {:else if contentError}
          <div class="rd-state">
            <p class="rd-error">{contentError}</p>
            <div class="err-actions">
              <button class="rd-btn solid" on:click={() => openChapter(currentPos, { ratio: currentRatio() })}>重试本章</button>
            </div>
          </div>
        {:else if current}
          <h1 class="rd-chapter-title">{displayTitle}</h1>
          {#if contentLoading}
            <div class="rd-state">
              加载正文…
              {#if slow}<p class="rd-muted">网络较慢，仍在等待书源响应…</p>{/if}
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
          {:else}
            {#each displayParas as p, i}
              {#if p.type === 'image'}
                <div class="rd-img" data-para={i}>
                  {#if imgState[p.src]?.status === 'ok'}
                    <img
                      src={imgState[p.src].objectUrl}
                      alt={p.alt || '插图'}
                      on:error={() => onImgError(p.src)}
                    />
                  {:else if imgState[p.src]?.status === 'error'}
                    <div class="rd-img-ph">
                      <div>插图加载失败</div>
                      <div class="rd-img-err">{imgState[p.src].error}</div>
                      <button class="rd-btn" on:click={() => retryImage(p.src)}>重试</button>
                    </div>
                  {:else}
                    <div class="rd-img-ph">插图加载中…</div>
                  {/if}
                </div>
              {:else if p.type === 'heading'}
                <p class="rd-p rd-h" data-para={i}>{p.text}</p>
              {:else if p.type === 'li'}
                <p
                  class="rd-p rd-li"
                  style={`margin-left:${(p.level || 0) * 1.4}em`}
                  data-para={i}
                ><span class="rd-li-mark">{p.marker}</span>{p.text}</p>
              {:else if p.type === 'code'}
                <pre class="rd-code" data-para={i}>{p.text}</pre>
              {:else if p.type === 'divider'}
                <hr class="rd-divider" data-para={i}>
              {:else if p.type === 'table'}
                <div class="rd-table-wrap" data-para={i}>
                  <table class="rd-table">
                    {#if p.caption}<caption>{p.caption}</caption>{/if}
                    <tbody>
                      {#each p.rows as row}
                        <tr class:rd-thead={row.header}>
                          {#each row.cells as cell}
                            {#if cell.header || row.header}
                              <th colspan={cell.colspan} rowspan={cell.rowspan}>{cell.text}</th>
                            {:else}
                              <td colspan={cell.colspan} rowspan={cell.rowspan}>{cell.text}</td>
                            {/if}
                          {/each}
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                </div>
              {:else if p.type === 'math'}
                <div class="rd-math" data-para={i}>
                  {#if p.mathml}{@html p.mathml}{:else}{p.text}{/if}
                </div>
              {:else}
                <p class="rd-p" data-para={i}>{p.text}</p>
              {/if}
            {/each}
          {/if}
          <div class="rd-navrow">
            <button class="rd-btn" disabled={prevPos < 0} on:click={() => openChapter(prevPos, { ratio: 0.999 })}>上一章</button>
            <button class="rd-btn" on:click={toggleToc}>目录</button>
            <button class="rd-btn" disabled={nextPos < 0} on:click={() => openChapter(nextPos, { ratio: 0 })}>下一章</button>
          </div>
        {/if}
      </div>
    {/if}
  </div>

  {#if spread && isPaged}
    <div class="rd-gutter" aria-hidden="true"></div>
  {/if}

  {#if turn}
    <div class="rd-turn" aria-hidden="true">
      {#if turn.staticHtml}
        <div class="rd-turn-static" style={`left:${turn.staticLeft || 0}px;width:${turn.staticW}px;`}>
          <div
            class="rd-turn-inner"
            style={`width:${viewW}px;height:${viewH}px;transform:translateX(-${turn.staticOffset}px)`}
          >
            {@html turn.staticHtml}
          </div>
        </div>
      {/if}
      <div
        class="rd-turn-leaf {turn.mode}"
        style={`left:${turn.leafLeft || 0}px;width:${turn.pageW}px;height:${viewH}px;`}
      >
        <div class="rd-turn-face front">
          <div
            class="rd-turn-inner"
            style={`width:${viewW}px;height:${viewH}px;transform:translateX(-${turn.frontOffset}px)`}
          >
            {@html turn.html}
          </div>
        </div>
        <div class="rd-turn-face back">
          {#if turn.backHtml}
            <div
              class="rd-turn-inner"
              style={`width:${viewW}px;height:${viewH}px;transform:translateX(-${turn.backOffset}px)`}
            >
              {@html turn.backHtml}
            </div>
          {/if}
        </div>
      </div>
    </div>
  {/if}
  </div>

  <div class="dim-layer" style={`opacity:${dimOpacity}`}></div>

  {#if isPaged}
    <!-- 分页底栏同样是覆盖层：显隐不改变正文视口高度。 -->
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
  .rd-content {
    margin: 0 auto;
    padding: 18px 18px calc(24px + env(safe-area-inset-bottom));
    user-select: text;
    -webkit-user-select: text;
  }
  .rd-content.paged {
    will-change: transform, opacity;
    backface-visibility: hidden;
  }
  .rd-content.paged .rd-meta,
  .rd-content.paged .rd-chapter-title,
  .rd-content.paged .rd-p,
  .rd-content.paged .rd-code,
  .rd-content.paged .rd-navrow {
    padding-left: 18px;
    padding-right: 18px;
  }
  .rd-content.paged .rd-meta { padding-top: 18px; }
  .rd-content.paged .rd-navrow { margin-bottom: 18px; }
  /* 跨页中线：只画一条淡线，不改变列宽 */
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
  /* 仿真翻页层：固定在阅读视口上，内容由旧页 DOM 克隆而来 */
  .rd-turn {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 6;
    overflow: hidden;
    pointer-events: none;
    perspective: 2400px;
    perspective-origin: 50% 50%;
  }
  .rd-turn-static,
  .rd-turn-leaf {
    position: absolute;
    top: 0;
    background: var(--rd-bg);
  }
  .rd-turn-static { left: 0; overflow: hidden; }
  .rd-turn-inner {
    position: absolute;
    top: 0;
    left: 0;
    background: var(--rd-bg);
  }
  .rd-turn-leaf {
    transform-style: preserve-3d;
    will-change: transform;
  }
  .rd-turn-face {
    position: absolute;
    inset: 0;
    overflow: hidden;
    background: var(--rd-bg);
    backface-visibility: hidden;
    -webkit-backface-visibility: hidden;
  }
  .rd-turn-face.back { transform: rotateY(180deg); }
  .rd-turn-face::after {
    content: '';
    position: absolute;
    inset: 0;
    background: linear-gradient(to right, rgba(0, 0, 0, 0.22), rgba(0, 0, 0, 0) 14%, rgba(0, 0, 0, 0) 84%, rgba(0, 0, 0, 0.12));
    pointer-events: none;
  }
  .rd-turn-leaf.out {
    transform-origin: left center;
    box-shadow: 6px 0 22px rgba(0, 0, 0, 0.18);
    animation: rdTurnOut 620ms cubic-bezier(0.25, 0.55, 0.3, 1) forwards;
  }
  .rd-turn-leaf.in {
    transform-origin: right center;
    box-shadow: -6px 0 22px rgba(0, 0, 0, 0.18);
    animation: rdTurnIn 620ms cubic-bezier(0.25, 0.55, 0.3, 1) forwards;
  }
  .rd-turn-leaf.in-single {
    transform-origin: left center;
    box-shadow: 6px 0 22px rgba(0, 0, 0, 0.18);
    animation: rdTurnInSingle 620ms cubic-bezier(0.25, 0.55, 0.3, 1) forwards;
  }
  @keyframes rdTurnOut {
    0% { transform: rotateY(0deg); }
    100% { transform: rotateY(-180deg); }
  }
  @keyframes rdTurnIn {
    0% { transform: rotateY(0deg); }
    100% { transform: rotateY(180deg); }
  }
  @keyframes rdTurnInSingle {
    0% { transform: rotateY(-180deg); }
    100% { transform: rotateY(0deg); }
  }
  @media (prefers-reduced-motion: reduce) {
    .rd-turn-leaf.out,
    .rd-turn-leaf.in,
    .rd-turn-leaf.in-single { animation-duration: 1ms; }
  }
  .rd-meta {
    font-size: 12px;
    color: var(--rd-muted);
    margin-bottom: 14px;
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: center;
  }
  .dot { opacity: 0.6; }
  .stale-hint {
    font-size: 12px;
    color: var(--rd-muted);
    border: 1px solid var(--rd-border, #ccc);
    border-radius: 6px;
    padding: 4px 8px;
    margin: 0 0 14px;
  }
  .rd-chapter-title {
    font-size: 1.25em;
    line-height: 1.5;
    margin: 0 0 16px;
    font-weight: 600;
  }
  .rd-p {
    margin: 0 0 0.85em;
    text-indent: 2em;
    word-break: break-word;
  }
  .rd-h {
    margin: 1.2em 0 0.6em;
    text-indent: 0;
    font-weight: 600;
  }
  .rd-li {
    text-indent: 0;
  }
  .rd-li-mark {
    display: inline-block;
    min-width: 1.6em;
  }
  .rd-code {
    margin: 0 0 0.85em;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.88em;
    line-height: 1.5;
    white-space: pre-wrap;
    word-break: break-word;
    overflow-wrap: anywhere;
    tab-size: 4;
  }
  .rd-divider {
    border: none;
    border-top: 1px solid var(--rd-border, #bbb);
    margin: 1.4em 0;
  }
  .rd-table-wrap {
    margin: 0 0 1em;
    max-width: 100%;
    overflow-x: auto;
    -webkit-overflow-scrolling: touch;
  }
  .rd-content.paged .rd-table-wrap,
  .rd-content.paged .rd-math {
    padding-left: 18px;
    padding-right: 18px;
  }
  .rd-table {
    border-collapse: collapse;
    min-width: 100%;
    font-size: 0.92em;
    line-height: 1.45;
  }
  .rd-table caption {
    caption-side: top;
    text-align: left;
    font-weight: 600;
    padding: 0 0 0.45em;
  }
  .rd-table th,
  .rd-table td {
    border: 1px solid var(--rd-border, #bbb);
    padding: 0.35em 0.55em;
    text-align: left;
    vertical-align: top;
    white-space: pre-wrap;
    word-break: break-word;
    overflow-wrap: anywhere;
  }
  .rd-table th,
  .rd-table tr.rd-thead td {
    font-weight: 600;
    background: rgba(127, 127, 127, 0.12);
  }
  .rd-math {
    margin: 0.9em 0;
    overflow-x: auto;
    text-align: center;
  }
  .rd-math math {
    font-size: 1.05em;
  }
  /* 内嵌图片：桌面居中 + max-width；手机满宽（颜色交给服务端灰度转码） */
  .rd-img {
    display: block;
    margin: 0.8em 0;
    text-align: center;
    break-inside: avoid;
    page-break-inside: avoid;
  }
  .rd-img img {
    display: block;
    margin: 0 auto;
    max-width: 100%;
    height: auto;
    border-radius: 4px;
  }
  .rd-content.paged .rd-img {
    padding-left: 18px;
    padding-right: 18px;
  }
  .rd-img-ph {
    display: block;
    padding: 18px 12px;
    border: 1px dashed var(--rd-border);
    color: var(--rd-muted);
    font-size: 13px;
    text-align: center;
  }
  .rd-img-err {
    margin-top: 4px;
    font-size: 12px;
    word-break: break-all;
  }
  .rd-img-ph .rd-btn {
    margin-top: 10px;
  }
  :global(html[data-vp='sm']) .rd-img img {
    width: 100%;
  }
  .rd-navrow {
    display: flex;
    gap: 8px;
    margin-top: 28px;
    padding-top: 16px;
    border-top: 1px solid var(--rd-border);
  }
  .rd-navrow .rd-btn { flex: 1; }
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
  /* 长章节滚动：仅滚动模式启用渲染跳过，避免影响分页列宽测量 */
  .rd-scroll:not(.mode-paged) .rd-p {
    content-visibility: auto;
    contain-intrinsic-size: auto 1.9em;
  }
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

  /* 亮度遮罩：只调暗阅读区，不改系统亮度 */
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

  /* 分页底栏 / 自动滚动 / 提示 */
  /* 覆盖在正文底部，不再作为 flex 子项占位；显隐不影响分页。 */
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
    transition: opacity 0.16s ease;
  }
  .rd-pager.hidden {
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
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
