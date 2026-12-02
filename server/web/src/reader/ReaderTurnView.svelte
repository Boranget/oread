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
        style={`left:${pageW}px;width:${pageW}px;height:${viewH}px;`}
        on:animationend={onEnd}
        on:animationcancel={onEnd}
      >
        <div class="rd-turn-face front">
          <ReaderPage page={oldRight} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
        </div>
        <div class="rd-turn-face back">
          <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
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
        style={`left:0;width:${pageW}px;height:${viewH}px;`}
        on:animationend={onEnd}
        on:animationcancel={onEnd}
      >
        <div class="rd-turn-face front">
          <ReaderPage page={oldLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
        </div>
        <div class="rd-turn-face back">
          <ReaderPage page={newRight} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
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
        style={`left:0;width:${pageW}px;height:${viewH}px;`}
        on:animationend={onEnd}
        on:animationcancel={onEnd}
      >
        <div class="rd-turn-face front">
          <ReaderPage page={oldLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
        </div>
        <div class="rd-turn-face back">
          <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
        </div>
      </div>
    {:else}
      <div class="rd-turn-underlay">
        <ReaderPage page={oldLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
      </div>
      <div
        class="rd-turn-leaf in-single"
        class:run={turn.run}
        style={`left:0;width:${pageW}px;height:${viewH}px;`}
        on:animationend={onEnd}
        on:animationcancel={onEnd}
      >
        <div class="rd-turn-face front">
          <ReaderPage page={newLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
        </div>
        <div class="rd-turn-face back">
          <ReaderPage page={oldLeft} pageW={pageW} pageH={viewH} fixed {fontSize} {lineHeight} {fontStack} {imgState} {onImgError} {retryImage} />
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
  }
  .rd-turn-underlay,
  .rd-turn-static {
    position: absolute;
    top: 0;
    bottom: 0;
    overflow: hidden;
    background: var(--rd-bg);
  }
  .rd-turn-underlay { left: 0; right: 0; }
  .rd-turn-leaf {
    position: absolute;
    top: 0;
    background: var(--rd-bg);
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
    transform: rotateY(0deg);
  }
  .rd-turn-leaf.out.run { animation: rdTurnOut 620ms cubic-bezier(0.25, 0.55, 0.3, 1) forwards; }
  .rd-turn-leaf.in {
    transform-origin: right center;
    box-shadow: -6px 0 22px rgba(0, 0, 0, 0.18);
    transform: rotateY(0deg);
  }
  .rd-turn-leaf.in.run { animation: rdTurnIn 620ms cubic-bezier(0.25, 0.55, 0.3, 1) forwards; }
  .rd-turn-leaf.in-single {
    transform-origin: left center;
    box-shadow: 6px 0 22px rgba(0, 0, 0, 0.18);
    transform: rotateY(-180deg);
  }
  .rd-turn-leaf.in-single.run {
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
    .rd-turn-leaf.out.run,
    .rd-turn-leaf.in.run,
    .rd-turn-leaf.in-single.run { animation-duration: 1ms; }
  }
</style>
