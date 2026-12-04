<script>
  import { createEventDispatcher } from 'svelte';
  import ReaderToolbar from './ReaderToolbar.svelte';
  import ReaderContent from './ReaderContent.svelte';
  import ReaderProbe from './ReaderProbe.svelte';

  // 阅读器外壳：负责 DOM 结构与主题 CSS 变量，不含任何阅读状态机。
  // scrollEl / probe 实例靠双向绑定与回调上传，避免把 DOM 细节漏回 Reader。
  export let theme = 'light';
  export let session = {};
  export let view = {};
  export let toolbar = {};
  export let handlers = {};
  export let probeProps = {};
  export let pendingProbeProps = {};
  export let showPendingProbe = false;
  export let scrollEl = null;
  export let onChromePointer = () => {};
  export let onChromeWheel = () => {};
  export let onProbeMount = () => {};
  export let onPendingProbeMount = () => {};

  const dispatch = createEventDispatcher();

  let probeEl = null;
  let pendingProbeEl = null;

  // 测量层实例由本组件持有，父组件通过回调拿到同一个实例。
  // 契约：这两行响应式语句在本组件内唯一负责把 probe 实例上传给 Reader，
  // 语义是「probeEl / pendingProbeEl 变了就通知一次」（含首次 null → 实例）。
  // 不要在父组件或 Reader.svelte 里另外写 onProbeMount 调用，否则会重复 setProbe。
  $: onProbeMount(probeEl);
  $: onPendingProbeMount(pendingProbeEl);
</script>

<div
  class="rd-root theme-{theme}"
  on:pointermove={onChromePointer}
  on:wheel={onChromeWheel}
>
  <ReaderToolbar
    visible={toolbar.visible}
    title={toolbar.title}
    showToc={toolbar.showToc}
    showBookmarks={toolbar.showBookmarks}
    prevPos={toolbar.prevPos}
    nextPos={toolbar.nextPos}
    on:back={handlers.back}
    on:toc={handlers.toc}
    on:bookmarks={handlers.bookmarks}
    on:export={handlers.export}
    on:settings={handlers.settings}
    on:prev-chapter={handlers.prevChapter}
    on:next-chapter={handlers.nextChapter}
  />

  <ReaderContent
    {session}
    {view}
    bind:scrollEl
    on:turnend={(e) => dispatch('turnend', e.detail)}
  />

  {#if view.isPaged}
    <ReaderProbe
      blocks={probeProps.blocks}
      contentWidth={probeProps.contentWidth}
      contentHeight={probeProps.contentHeight}
      fontSize={probeProps.fontSize}
      lineHeight={probeProps.lineHeight}
      fontStack={probeProps.fontStack}
      imgState={probeProps.imgState}
      onImgError={probeProps.onImgError}
      retryImage={probeProps.retryImage}
      onImgLoad={probeProps.onImgLoad}
      bind:this={probeEl}
    />
    {#if showPendingProbe}
      <ReaderProbe
        blocks={pendingProbeProps.blocks}
        contentWidth={probeProps.contentWidth}
        contentHeight={probeProps.contentHeight}
        fontSize={probeProps.fontSize}
        lineHeight={probeProps.lineHeight}
        fontStack={probeProps.fontStack}
        imgState={probeProps.imgState}
        onImgError={probeProps.onImgError}
        retryImage={probeProps.retryImage}
        onImgLoad={probeProps.onImgLoad}
        bind:this={pendingProbeEl}
      />
    {/if}
  {/if}

  <slot />
</div>

<style>
  .rd-root {
    --rd-bg: #faf9f6;
    --rd-fg: #202124;
    --rd-muted: #7c7c80;
    --rd-panel: #ffffff;
    --rd-border: #e6e3dc;
    --rd-accent: #b3392f;
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 20;
    display: flex;
    flex-direction: column;
    background: var(--rd-bg);
    color: var(--rd-fg);
    font-family: system-ui, -apple-system, 'PingFang SC', 'Microsoft YaHei', serif;
  }
  .theme-dark {
    --rd-bg: #15171b;
    --rd-fg: #c9ccd1;
    --rd-muted: #8b9096;
    --rd-panel: #1e2127;
    --rd-border: #2c313a;
    --rd-accent: #d8756b;
  }
  .theme-sepia {
    --rd-bg: #f5ecd9;
    --rd-fg: #2f2a22;
    --rd-muted: #6b6357;
    --rd-panel: #fbf6ea;
    --rd-border: #d8ccb6;
    --rd-accent: #8a5a2b;
  }
  .theme-eink {
    --rd-bg: #ffffff;
    --rd-fg: #000000;
    --rd-muted: #333333;
    --rd-panel: #ffffff;
    --rd-border: #cccccc;
    --rd-accent: #000000;
  }
</style>
