<script>
  import { createEventDispatcher } from 'svelte';
  import PageSurface from './PageSurface.svelte';
  import { buildTurnScene } from './readerFaces.js';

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

  // 翻页层只负责“哪些面在动”，面的内容和透印由 readerFaces 统一决定。
  // 这样动画开始/结束时的面与底层静态页带是同一套数据。
  $: scene = buildTurnScene(turn, { pageW, viewW });
  // 连翻时 Reader.svelte 会逐次缩短 duration；当前动画也能在中途被加速。
  $: duration = turn && turn.duration ? turn.duration : 480;

  function onEnd(e) {
    if (e.target !== e.currentTarget) return;
    dispatch('done', { id: turn && turn.id });
  }
</script>

<div class="rd-turn" style={`width:${viewW}px;height:${viewH}px;`}>
  {#if scene}
    {#each scene.panels as panel (panel.key)}
      <div class="rd-turn-panel" style={`left:${panel.left}px;width:${panel.width}px;`}>
        <PageSurface
          face={panel.face}
          opaque
          pageW={panel.width}
          pageH={viewH}
          {fontSize}
          {lineHeight}
          {fontStack}
          {imgState}
          {onImgError}
          {retryImage}
        />
      </div>
    {/each}
    <div
      class={`rd-turn-leaf ${scene.leaf.kind}`}
      class:run={turn.run}
      style={`left:${scene.leaf.left}px;width:${scene.leaf.width}px;height:${viewH}px;--turn-ms:${duration}ms;`}
      on:animationend={onEnd}
      on:animationcancel={onEnd}
    >
      <div class="rd-turn-face front">
        <PageSurface
          face={scene.leaf.front}
          opaque
          pageW={scene.leaf.width}
          pageH={viewH}
          {fontSize}
          {lineHeight}
          {fontStack}
          {imgState}
          {onImgError}
          {retryImage}
        />
      </div>
      <div class="rd-turn-face back">
        <PageSurface
          face={scene.leaf.back}
          opaque
          pageW={scene.leaf.width}
          pageH={viewH}
          {fontSize}
          {lineHeight}
          {fontStack}
          {imgState}
          {onImgError}
          {retryImage}
        />
      </div>
    </div>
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
  /* 翻页层内的次序显式声明：底板（新页）在下，翻动纸片在上。
     两层都用 z-index 自建层叠上下文，纸片内部的层级不会反过来盖住底板。 */
  .rd-turn-panel {
    position: absolute;
    top: 0;
    bottom: 0;
    z-index: 0;
    overflow: hidden;
    background-color: var(--rd-bg);
  }
  .rd-turn-leaf {
    position: absolute;
    top: 0;
    z-index: 1;
    background: var(--rd-bg);
    transform-style: preserve-3d;
    will-change: transform;
    /* 动画时长由 Reader.svelte 按连翻节奏注入；reduced-motion 在下方兜底。 */
    --turn-ms: 480ms;
  }
  .rd-turn-face {
    position: absolute;
    inset: 0;
    overflow: hidden;
    background-color: var(--rd-bg);
    backface-visibility: hidden;
    -webkit-backface-visibility: hidden;
  }
  .rd-turn-face.back { transform: rotateY(180deg); }
  /* 翻动时纸背透印随纸面转向淡出/淡入：起始和落地都保持静态页的
     透印强度，中间纸面接近侧对读者时淡掉，避免整段动画像一张透明纸。 */
  .rd-turn-leaf.out.run .rd-turn-face.front :global(.rd-page-ghost),
  .rd-turn-leaf.in.run .rd-turn-face.front :global(.rd-page-ghost) {
    animation: rdTurnGhostOut var(--turn-ms) linear forwards;
  }
  .rd-turn-leaf.out.run .rd-turn-face.back :global(.rd-page-ghost),
  .rd-turn-leaf.in.run .rd-turn-face.back :global(.rd-page-ghost) {
    animation: rdTurnGhostIn var(--turn-ms) linear forwards;
  }
  .rd-turn-leaf.in-single.run .rd-turn-face.back :global(.rd-page-ghost) {
    animation: rdTurnGhostOut var(--turn-ms) linear forwards;
  }
  .rd-turn-leaf.in-single.run .rd-turn-face.front :global(.rd-page-ghost) {
    animation: rdTurnGhostIn var(--turn-ms) linear forwards;
  }
  /* 纸页的立体感靠暖色暗部和极弱的高光表达；纯黑边和亮白色反光会让
     纸面像覆了一层塑料膜，因此这里只用低对比的暖灰。 */
  .rd-turn-face::after {
    content: '';
    position: absolute;
    inset: 0;
    background:
      linear-gradient(
        to right,
        rgba(70, 45, 20, 0.16),
        rgba(70, 45, 20, 0.03) 10%,
        rgba(255, 250, 238, 0.025) 45%,
        rgba(70, 45, 20, 0.02) 82%,
        rgba(70, 45, 20, 0.1)
      ),
      linear-gradient(to bottom, rgba(255, 250, 238, 0.025), transparent 42%, rgba(70, 45, 20, 0.02));
    pointer-events: none;
  }
  .rd-turn-leaf.out {
    transform-origin: left center;
    box-shadow:
      1px 0 2px rgba(64, 42, 18, 0.1),
      7px 0 16px rgba(64, 42, 18, 0.1),
      18px 0 36px rgba(64, 42, 18, 0.07);
    transform: rotateY(0deg);
  }
  .rd-turn-leaf.out.run { animation: rdTurnOut var(--turn-ms) cubic-bezier(0.25, 0.55, 0.3, 1) forwards; }
  .rd-turn-leaf.in {
    transform-origin: right center;
    box-shadow:
      -1px 0 2px rgba(64, 42, 18, 0.1),
      -7px 0 16px rgba(64, 42, 18, 0.1),
      -18px 0 36px rgba(64, 42, 18, 0.07);
    transform: rotateY(0deg);
  }
  .rd-turn-leaf.in.run { animation: rdTurnIn var(--turn-ms) cubic-bezier(0.25, 0.55, 0.3, 1) forwards; }
  .rd-turn-leaf.in-single {
    transform-origin: left center;
    box-shadow:
      1px 0 2px rgba(64, 42, 18, 0.1),
      7px 0 16px rgba(64, 42, 18, 0.1),
      18px 0 36px rgba(64, 42, 18, 0.07);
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
  /* 正/反向翻页约 20%~28% 时纸面已接近侧对读者；透印在此之前淡掉，
     背面透印等纸面快转回来时再淡入，最后一帧回到静态强度。 */
  @keyframes rdTurnGhostOut {
    0%, 8% { opacity: var(--rd-ghost-opacity); }
    20% { opacity: calc(var(--rd-ghost-opacity) * 0.45); }
    28%, 100% { opacity: 0; }
  }
  @keyframes rdTurnGhostIn {
    0%, 64% { opacity: 0; }
    78% { opacity: calc(var(--rd-ghost-opacity) * 0.5); }
    100% { opacity: var(--rd-ghost-opacity); }
  }
  @media (prefers-reduced-motion: reduce) {
    .rd-turn-leaf { --turn-ms: 1ms !important; }
  }
</style>
