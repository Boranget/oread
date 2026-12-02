<script>
  import { createEventDispatcher } from 'svelte';
  import ReaderPage from './ReaderPage.svelte';

  export let turn;
  export let viewW = 0;
  export let viewH = 0;
  export let pageW = 0;
  export let fontSize = 18;
  export let lineHeight = 1.75;
  export let fontStack = 'serif';
  export let imgState = {};
  export let onImgError = () => {};
  export let retryImage = () => {};

  const dispatch = createEventDispatcher();

  $: per = turn && turn.spread ? 2 : 1;
  $: oldStart = turn ? (turn.oldIndex || 0) * per : 0;
  $: newStart = turn ? (turn.newIndex || 0) * per : 0;
  $: oldLeft = turn && turn.oldPages ? turn.oldPages[oldStart] || null : null;
  $: oldRight = turn && turn.oldPages ? turn.oldPages[oldStart + 1] || null : null;
  $: newLeft = turn && turn.newPages ? turn.newPages[newStart] || null : null;
  $: newRight = turn && turn.newPages ? turn.newPages[newStart + 1] || null : null;
  // 连翻时 Reader.svelte 会逐次缩短 duration；当前动画也能在中途被加速。
  $: duration = turn && turn.duration ? turn.duration : 620;

  function onEnd(e) {
    if (e.target !== e.currentTarget) return;
    dispatch('done', { id: turn && turn.id });
  }
</script>

<div class="rd-turn" style={`width:${viewW}px;height:${viewH}px;`}>
  {#if turn && turn.spread}
    {#if turn.dir > 0}
      <div class="rd-turn-static" style={`left:0;width:${pageW}px;`}>
        <ReaderPage page={oldLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
      </div>
      <div class="rd-turn-underlay" style={`left:${pageW}px;width:${pageW}px;`}>
        <ReaderPage page={newRight} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
      </div>
      <div
        class="rd-turn-leaf out"
        class:run={turn.run}
        style={`left:${pageW}px;width:${pageW}px;height:${viewH}px;--turn-ms:${duration}ms;`}
        on:animationend={onEnd}
        on:animationcancel={onEnd}
      >
        <div class="rd-turn-face front">
          <!-- 纸背透印：当前页背面（下一页）的内容以镜像、低透明度透出来。 -->
          <div class="rd-turn-ghost" aria-hidden="true" inert>
            <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
          <div class="rd-turn-body">
            <ReaderPage page={oldRight} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
        </div>
        <div class="rd-turn-face back">
          <div class="rd-turn-body">
            <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
        </div>
      </div>
    {:else}
      <div class="rd-turn-underlay" style={`left:0;width:${pageW}px;`}>
        <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
      </div>
      <div class="rd-turn-static" style={`left:${pageW}px;width:${pageW}px;`}>
        <ReaderPage page={oldRight} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
      </div>
      <div
        class="rd-turn-leaf in"
        class:run={turn.run}
        style={`left:0;width:${pageW}px;height:${viewH}px;--turn-ms:${duration}ms;`}
        on:animationend={onEnd}
        on:animationcancel={onEnd}
      >
        <div class="rd-turn-face front">
          <div class="rd-turn-ghost" aria-hidden="true" inert>
            <ReaderPage page={newRight} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
          <div class="rd-turn-body">
            <ReaderPage page={oldLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
        </div>
        <div class="rd-turn-face back">
          <div class="rd-turn-body">
            <ReaderPage page={newRight} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
        </div>
      </div>
    {/if}
  {:else if turn}
    {#if turn.dir > 0}
      <div class="rd-turn-underlay">
        <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
      </div>
      <div
        class="rd-turn-leaf out"
        class:run={turn.run}
        style={`left:0;width:${pageW}px;height:${viewH}px;--turn-ms:${duration}ms;`}
        on:animationend={onEnd}
        on:animationcancel={onEnd}
      >
        <div class="rd-turn-face front">
          <div class="rd-turn-ghost" aria-hidden="true" inert>
            <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
          <div class="rd-turn-body">
            <ReaderPage page={oldLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
        </div>
        <div class="rd-turn-face back">
          <div class="rd-turn-body">
            <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
        </div>
      </div>
    {:else}
      <div class="rd-turn-underlay">
        <ReaderPage page={oldLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
      </div>
      <div
        class="rd-turn-leaf in-single"
        class:run={turn.run}
        style={`left:0;width:${pageW}px;height:${viewH}px;--turn-ms:${duration}ms;`}
        on:animationend={onEnd}
        on:animationcancel={onEnd}
      >
        <div class="rd-turn-face front">
          <div class="rd-turn-body">
            <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
        </div>
        <div class="rd-turn-face back">
          <!-- 上一页动画从背面开始，透印放在背面才看得见。 -->
          <div class="rd-turn-ghost" aria-hidden="true" inert>
            <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
          <div class="rd-turn-body">
            <ReaderPage page={oldLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
          </div>
        </div>
      </div>
    {/if}
  {/if}
</div>

<style>
  .rd-turn {
    position: absolute;
    top: 0;
    /* 与 .rd-scroll 的水平居中框对齐：桌面分页栏有 max-width，
       若贴视口左边会让翻页层整体左移，和底层页带并排出现重影。 */
    left: 50%;
    transform: translateX(-50%);
    z-index: 6;
    overflow: hidden;
    pointer-events: none;
    perspective: 2400px;
    perspective-origin: 50% 50%;
    /* 纸张纤维：低透明度噪点，只在仿真翻页层使用，不影响正文可读性。 */
    --rd-paper-noise: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='140' height='140'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.85' numOctaves='2' stitchTiles='stitch'/%3E%3CfeColorMatrix type='saturate' values='0'/%3E%3C/filter%3E%3Crect width='140' height='140' filter='url(%23n)' opacity='0.05'/%3E%3C/svg%3E");
  }
  .rd-turn-underlay,
  .rd-turn-static {
    position: absolute;
    top: 0;
    bottom: 0;
    overflow: hidden;
    background-color: var(--rd-bg);
    background-image:
      var(--rd-paper-noise),
      radial-gradient(120% 90% at 50% 0%, rgba(255, 255, 255, 0.2), transparent 62%),
      linear-gradient(90deg, rgba(0, 0, 0, 0.035), transparent 7%, transparent 93%, rgba(0, 0, 0, 0.045));
    background-size: 140px 140px, 100% 100%, 100% 100%;
  }
  .rd-turn-underlay { left: 0; right: 0; }
  .rd-turn-leaf {
    position: absolute;
    top: 0;
    background: var(--rd-bg);
    transform-style: preserve-3d;
    will-change: transform;
    /* 动画时长由 Reader.svelte 按连翻节奏注入；reduced-motion 在下方兜底。 */
    --turn-ms: 620ms;
  }
  .rd-turn-face {
    position: absolute;
    inset: 0;
    overflow: hidden;
    background-color: var(--rd-bg);
    background-image:
      var(--rd-paper-noise),
      radial-gradient(120% 90% at 50% 0%, rgba(255, 255, 255, 0.22), transparent 62%),
      linear-gradient(90deg, rgba(0, 0, 0, 0.03), transparent 7%, transparent 93%, rgba(0, 0, 0, 0.04));
    background-size: 140px 140px, 100% 100%, 100% 100%;
    backface-visibility: hidden;
    -webkit-backface-visibility: hidden;
  }
  .rd-turn-face.back { transform: rotateY(180deg); }
  .rd-turn-body {
    position: relative;
    z-index: 1;
    height: 100%;
  }
  /* 纸背透印：镜像 + 低透明度。放在正文下层，正面的字仍然压在上面。 */
  .rd-turn-ghost {
    position: absolute;
    inset: 0;
    z-index: 0;
    overflow: hidden;
    opacity: 0;
    transform: scaleX(-1);
    transform-origin: 50% 50%;
    pointer-events: none;
    user-select: none;
    -webkit-user-select: none;
  }
  .rd-turn-leaf.run .rd-turn-ghost {
    /* 用 linear：关键帧百分比对应真实时间，才能和翻页旋转同步。
       翻页曲线在约 21% 时转过 90°，纸面背对读者后透印自然消失。 */
    animation: rdGhost var(--turn-ms) linear forwards;
  }
  .rd-turn-face::after {
    content: '';
    position: absolute;
    inset: 0;
    background:
      linear-gradient(to right, rgba(0, 0, 0, 0.2), rgba(0, 0, 0, 0) 12%, rgba(0, 0, 0, 0) 86%, rgba(0, 0, 0, 0.11)),
      linear-gradient(112deg, rgba(255, 255, 255, 0.08), transparent 38%, transparent 62%, rgba(0, 0, 0, 0.045)),
      linear-gradient(to bottom, rgba(255, 255, 255, 0.06), rgba(0, 0, 0, 0.025));
    pointer-events: none;
  }
  .rd-turn-leaf.out {
    transform-origin: left center;
    box-shadow: 6px 0 22px rgba(0, 0, 0, 0.18);
    transform: rotateY(0deg);
  }
  .rd-turn-leaf.out.run { animation: rdTurnOut var(--turn-ms) cubic-bezier(0.25, 0.55, 0.3, 1) forwards; }
  .rd-turn-leaf.in {
    transform-origin: right center;
    box-shadow: -6px 0 22px rgba(0, 0, 0, 0.18);
    transform: rotateY(0deg);
  }
  .rd-turn-leaf.in.run { animation: rdTurnIn var(--turn-ms) cubic-bezier(0.25, 0.55, 0.3, 1) forwards; }
  .rd-turn-leaf.in-single {
    transform-origin: left center;
    box-shadow: 6px 0 22px rgba(0, 0, 0, 0.18);
    transform: rotateY(-180deg);
  }
  .rd-turn-leaf.in-single.run {
    animation: rdTurnInSingle var(--turn-ms) cubic-bezier(0.25, 0.55, 0.3, 1) forwards;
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
  /* 透印只在纸张正面朝前的前半程可见，翻到 90° 后自然淡出。
     纸面可见时间很短（约 130ms），峰值要够高才看得出来。 */
  @keyframes rdGhost {
    0% { opacity: 0; }
    5% { opacity: 0.34; }
    15% { opacity: 0.32; }
    21% { opacity: 0.22; }
    27% { opacity: 0; }
    100% { opacity: 0; }
  }
  @media (prefers-reduced-motion: reduce) {
    .rd-turn-leaf { --turn-ms: 1ms !important; }
  }
  /* 墨水屏：去掉噪点与透印，避免残影和灰底。 */
  :global(.theme-eink) .rd-turn-underlay,
  :global(.theme-eink) .rd-turn-static,
  :global(.theme-eink) .rd-turn-face {
    background-image: none;
  }
  :global(.theme-eink) .rd-turn-ghost { display: none; }
  /* 深色主题：噪点保留，纸面高光压低，避免发灰。 */
  :global(.theme-dark) .rd-turn-underlay,
  :global(.theme-dark) .rd-turn-static,
  :global(.theme-dark) .rd-turn-face {
    background-image:
      var(--rd-paper-noise),
      radial-gradient(120% 90% at 50% 0%, rgba(255, 255, 255, 0.05), transparent 62%),
      linear-gradient(90deg, rgba(0, 0, 0, 0.1), transparent 7%, transparent 93%, rgba(0, 0, 0, 0.12));
  }
</style>
