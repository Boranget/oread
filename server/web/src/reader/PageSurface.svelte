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
  // 翻页层里的纸片必须不透明，才能盖住底下的旧页；静态页带则保持透明，
  // 让整个阅读区共享同一层纸纹，避免单页居中时出现一块矩形色差。
  export let opaque = false;

  $: page = face ? face.page : null;
  $: ghost = showGhost && face ? face.ghost : null;
</script>

<div class="rd-page-wrap" class:opaque style={`width:${pageW}px;height:${pageH}px;`}>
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
    /* 透印强度收在这里，静态页带和翻页层因此保持一致。 */
    --rd-ghost-opacity: 0.04;
    --rd-ghost-blur: 0.65px;
    position: relative;
    /* 一张纸就是一层独立的层叠上下文：纸内的 ghost/main 层级只在这张纸内部
       生效，不会外泄到父容器（静态页带、翻页底板、翻动纸片共用同一约束）。 */
    isolation: isolate;
    flex: 0 0 auto;
    overflow: hidden;
    background: transparent;
  }
  /* 翻页层专用的不透明纸面：和阅读区共享同一套纹理变量，只补纸色与竖向弱光。 */
  .rd-page-wrap.opaque {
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
  /* 深色主题：纸色变深，翻页纸片补一层很轻的顶光和底部压暗。 */
  :global(.theme-dark) .rd-page-wrap { --rd-ghost-opacity: 0.065; }
  :global(.theme-dark) .rd-page-wrap.opaque {
    background-image:
      var(--rd-paper-noise),
      var(--rd-paper-mottle),
      linear-gradient(180deg, rgba(255, 255, 255, 0.035), transparent 58%, rgba(0, 0, 0, 0.06));
    background-size: 140px 140px, 260px 260px, 100% 100%;
  }
  /* 墨水屏：去掉纹理与透印，避免残影和灰底。 */
  :global(.theme-eink) .rd-page-wrap.opaque { background-image: none; }
  :global(.theme-eink) .rd-page-ghost { display: none; }
</style>