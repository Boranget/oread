<script>
  import ReaderPage from './ReaderPage.svelte';

  // 一面纸：正文 + 同一张纸另一面的透印。底层页带和翻页层共用这个组件，
  // 透印只由 face.ghost 决定，不再由翻页阶段决定。
  export let face = null;
  export let pageW = 0;
  export let pageH = 0;
  export let fontSize = 18;
  export let lineHeight = 1.75;
  export let fontStack = 'serif';
  export let imgState = {};
  export let onImgError = () => {};
  export let retryImage = () => {};
  // 底层页带只为当前屏画透印，避免整章复制一遍拖慢渲染。
  export let showGhost = true;

  $: page = face ? face.page : null;
  $: ghost = showGhost && face ? face.ghost : null;
</script>

<div class="rd-page-wrap" style={`width:${pageW}px;height:${pageH}px;`}>
  {#if ghost}
    <div class="rd-page-ghost" aria-hidden="true" inert>
      <ReaderPage
        page={ghost}
        {pageW}
        pageH={pageH}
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
      page={page}
      {pageW}
      pageH={pageH}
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

<style>
  .rd-page-wrap {
    /* 纸底、透印强度都收在这里，静态页带和翻页层因此保持一致。 */
    --rd-ghost-opacity: 0.055;
    --rd-ghost-blur: 0.55px;
    --rd-paper-noise: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='140' height='140'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.85' numOctaves='2' stitchTiles='stitch'/%3E%3CfeColorMatrix type='saturate' values='0'/%3E%3C/filter%3E%3Crect width='140' height='140' filter='url(%23n)' opacity='0.075'/%3E%3C/svg%3E");
    --rd-paper-mottle: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='260' height='260'%3E%3Cfilter id='m'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.012' numOctaves='3' stitchTiles='stitch'/%3E%3CfeColorMatrix type='saturate' values='0'/%3E%3C/filter%3E%3Crect width='260' height='260' filter='url(%23m)' opacity='0.022'/%3E%3C/svg%3E");
    position: relative;
    /* 一张纸就是一层独立的层叠上下文：纸内的 ghost/main 层级只在这张纸内部
       生效，不会外泄到父容器（静态页带、翻页底板、翻动纸片共用同一约束）。 */
    isolation: isolate;
    flex: 0 0 auto;
    overflow: hidden;
    background-color: var(--rd-bg);
    /* 纸面用暖色弱光代替高光：顶部不再有塑料感的白色反光，
       只在靠边处留一点纸纤维的暗边，再加一层很轻的内阴影。 */
    background-image:
      var(--rd-paper-noise),
      var(--rd-paper-mottle),
      linear-gradient(
        180deg,
        rgba(255, 251, 240, 0.06),
        rgba(150, 110, 60, 0.018) 55%,
        rgba(120, 85, 45, 0.025)
      ),
      linear-gradient(
        90deg,
        rgba(76, 50, 24, 0.05),
        transparent 9%,
        transparent 91%,
        rgba(76, 50, 24, 0.06)
      );
    background-size: 140px 140px, 260px 260px, 100% 100%, 100% 100%;
    box-shadow: inset 0 0 22px rgba(96, 64, 30, 0.035);
  }
  /* 纸内层级只表达“正文在透印之上”，作用范围由 .rd-page-wrap 的层叠上下文封闭。 */
  .rd-page-main {
    position: relative;
    z-index: 1;
    height: 100%;
  }
  /* 透印：镜像 + 低透明度垫在正文下方，只做视觉，不参与点击和选择。 */
  .rd-page-ghost {
    position: absolute;
    inset: 0;
    z-index: 0;
    overflow: hidden;
    opacity: var(--rd-ghost-opacity);
    filter: blur(var(--rd-ghost-blur));
    transform: scaleX(-1);
    transform-origin: 50% 50%;
    pointer-events: none;
    user-select: none;
    -webkit-user-select: none;
  }
  /* 深色主题：噪点保留，纸面高光压低，透印稍微提亮。 */
  :global(.theme-dark) .rd-page-wrap {
    --rd-ghost-opacity: 0.09;
    background-image:
      var(--rd-paper-noise),
      var(--rd-paper-mottle),
      linear-gradient(180deg, rgba(255, 255, 255, 0.035), transparent 58%, rgba(0, 0, 0, 0.06)),
      linear-gradient(90deg, rgba(0, 0, 0, 0.12), transparent 9%, transparent 91%, rgba(0, 0, 0, 0.14));
    background-size: 140px 140px, 260px 260px, 100% 100%, 100% 100%;
    box-shadow: inset 0 0 22px rgba(0, 0, 0, 0.14);
  }
  /* 墨水屏：去掉噪点、透印和内阴影，避免残影和灰底。 */
  :global(.theme-eink) .rd-page-wrap {
    background-image: none;
    box-shadow: none;
  }
  :global(.theme-eink) .rd-page-ghost { display: none; }
</style>
