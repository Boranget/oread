<script>
  import { createEventDispatcher } from 'svelte';
  import PageSurface from './PageSurface.svelte';
  import { faceFor } from './readerFaces.js';

  // 单页覆盖翻页：新页从右侧盖住旧页；向后翻时旧页向右滑走，露出上一页。
  // 双页模式没有“整页”可以滑动，仍走原来的直接切换。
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

  $: dir = turn && Number(turn.dir) > 0 ? 1 : -1;
  $: underFace = turn
    ? dir > 0
      ? faceFor(turn.oldPages, turn.oldIndex)
      : faceFor(turn.newPages, turn.newIndex)
    : null;
  $: slideFace = turn
    ? dir > 0
      ? faceFor(turn.newPages, turn.newIndex)
      : faceFor(turn.oldPages, turn.oldIndex)
    : null;
  $: duration = turn && turn.duration ? turn.duration : 260;
  // 手指跟随：拖动中直接按位移画叶面；松手后改用 CSS transition 补完剩余距离。
  $: drag = !!(turn && turn.drag);
  $: dragP = Math.max(0, Math.min(1, Number(turn && turn.dragProgress) || 0));
  $: dragX = dir > 0 ? (1 - dragP) * viewW : dragP * viewW;
  $: leafStyle = drag
    ? `transform:translateX(${dragX}px);${
        turn.dragRelease
          ? `transition:transform ${duration}ms cubic-bezier(0.22, 0.61, 0.36, 1);`
          : ''
      }`
    : `--cover-ms:${duration}ms;`;

  function onEnd(e) {
    if (e.target !== e.currentTarget) return;
    dispatch('done', { id: turn && turn.id });
  }
</script>

<div class="rd-cover" style={`width:${viewW}px;height:${viewH}px;`}>
  {#if turn}
    <div class="rd-cover-static">
      <PageSurface
        face={underFace}
        opaque
        pageW={pageW}
        pageH={viewH}
        {fontSize}
        {lineHeight}
        {fontStack}
        {imgState}
        {onImgError}
        {retryImage}
      />
    </div>
    <div
      class={`rd-cover-leaf ${dir > 0 ? 'in' : 'out'}`}
      class:drag
      class:run={turn.run && !drag}
      style={leafStyle}
      on:animationend={onEnd}
      on:animationcancel={onEnd}
      on:transitionend={onEnd}
    >
      <PageSurface
        face={slideFace}
        opaque
        pageW={pageW}
        pageH={viewH}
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

<style>
  .rd-cover {
    position: absolute;
    top: 0;
    left: 50%;
    transform: translateX(-50%);
    z-index: 6;
    overflow: hidden;
    pointer-events: none;
    background: var(--rd-bg);
  }
  .rd-cover-static,
  .rd-cover-leaf {
    position: absolute;
    top: 0;
    left: 0;
    width: 100%;
    height: 100%;
    background: var(--rd-bg);
  }
  .rd-cover-leaf.drag { animation: none !important; }
  .rd-cover-leaf {
    will-change: transform;
    box-shadow:
      -1px 0 2px rgba(64, 42, 18, 0.12),
      -10px 0 26px rgba(64, 42, 18, 0.14);
  }
  .rd-cover-leaf.in { transform: translateX(100%); }
  .rd-cover-leaf.in.run {
    animation: rdCoverIn var(--cover-ms) cubic-bezier(0.22, 0.61, 0.36, 1) forwards;
  }
  .rd-cover-leaf.out { transform: translateX(0); }
  .rd-cover-leaf.out.run {
    animation: rdCoverOut var(--cover-ms) cubic-bezier(0.22, 0.61, 0.36, 1) forwards;
  }
  @keyframes rdCoverIn {
    from { transform: translateX(100%); }
    to { transform: translateX(0); }
  }
  @keyframes rdCoverOut {
    from { transform: translateX(0); }
    to { transform: translateX(100%); }
  }
  @media (prefers-reduced-motion: reduce) {
    .rd-cover-leaf { --cover-ms: 1ms !important; }
  }
</style>
