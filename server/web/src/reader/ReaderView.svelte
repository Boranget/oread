<script>
  import { createEventDispatcher } from 'svelte';
  import ReaderToolbar from './ReaderToolbar.svelte';
  import ReaderContent from './ReaderContent.svelte';
  import ReaderProbe from './ReaderProbe.svelte';

  // 阅读器外壳：负责 DOM 结构与主题 CSS 变量，不含任何阅读状态机。
  // scrollEl / probe 实例都通过 Svelte 双向绑定交给父组件，避免把 DOM 细节漏回 Reader。
  export let theme = 'light';
  export let session = {};
  export let view = {};
  export let toolbar = {};
  export let handlers = {};
  export let probeProps = {};
  export let pendingProbeProps = {};
  export let showPendingProbe = false;
  export let scrollEl = null;
  export let probeEl = null;
  export let pendingProbeEl = null;
  export let onChromePointer = () => {};
  export let onChromeWheel = () => {};

  const dispatch = createEventDispatcher();

  // 测量层实例由本组件通过 bind:this 持有，父组件用 bind:probeEl /
  // bind:pendingProbeEl 拿到同一个实例。
  //
  // 注意：不要改回「响应式语句 + 回调」上报（例如 `$: onProbeMount(probeEl)`）。
  // 父组件传入的内联箭头每次渲染都是新引用，而 Svelte 4 的 safe_not_equal 对
  // 对象/函数恒为 true，会形成「通知 → 父组件 setProbe → 父组件重渲染 → 新回调
  // → 再通知」的跨组件无限更新循环（分页模式下 probe 挂载后必现）。
  // bind: 通道在 $set 期间由 skip_bound 保护，不会把父→子的更新回声给父组件。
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
    tempLabel={toolbar.tempLabel}
    tempHint={toolbar.tempHint}
    collectLabel={toolbar.collectLabel}
    collectBusy={toolbar.collectBusy}
    on:back={handlers.back}
    on:toc={handlers.toc}
    on:bookmarks={handlers.bookmarks}
    on:export={handlers.export}
    on:settings={handlers.settings}
    on:prev-chapter={handlers.prevChapter}
    on:next-chapter={handlers.nextChapter}
    on:collect={handlers.collect}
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
    /* 纸张纹理由整个阅读区共享，避免单页居中时只在正文栏内出现一块纸色。 */
    --rd-paper-noise: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='140' height='140'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.85' numOctaves='2' stitchTiles='stitch'/%3E%3CfeColorMatrix type='saturate' values='0'/%3E%3C/filter%3E%3Crect width='140' height='140' filter='url(%23n)' opacity='0.075'/%3E%3C/svg%3E");
    --rd-paper-mottle: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='260' height='260'%3E%3Cfilter id='m'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.012' numOctaves='3' stitchTiles='stitch'/%3E%3CfeColorMatrix type='saturate' values='0'/%3E%3C/filter%3E%3Crect width='260' height='260' filter='url(%23m)' opacity='0.022'/%3E%3C/svg%3E");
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
    --rd-paper-noise: none;
    --rd-paper-mottle: none;
    --rd-bg: #ffffff;
    --rd-fg: #000000;
    --rd-muted: #333333;
    --rd-panel: #ffffff;
    --rd-border: #cccccc;
    --rd-accent: #000000;
  }
</style>
