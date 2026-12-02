<script>
  import ReaderBlock from './ReaderBlock.svelte';
  import { measureBlocks } from './readerMeasure.js';

  export let blocks = [];
  export let contentWidth = 0;
  export let fontSize = 18;
  export let lineHeight = 1.75;
  export let fontStack = 'serif';
  export let imgState = {};
  export let onImgError = () => {};
  export let retryImage = () => {};
  export let onImgLoad = () => {};
  // 页面内容区高度：图片用它做 max-height，避免超高插图被 overflow:hidden 裁掉；
  // 未传（0）时不做限制。
  export let contentHeight = 0;

  let root = null;

  // 调用方负责先 await tick()，保证 blocks 已经渲染进测量层。
  export function measure() {
    return measureBlocks(root, blocks);
  }
</script>

<div
  class="rd-probe"
  bind:this={root}
  aria-hidden="true"
  style={`width:${Math.max(1, contentWidth)}px;${contentHeight > 0 ? `--rd-img-max-h:${Math.max(0, contentHeight - fontSize * 1.8)}px;` : ''}font-size:${fontSize}px;line-height:${lineHeight};font-family:${fontStack};`}
>
  {#each blocks as block, i}
    <ReaderBlock
      {block}
      probeIndex={i}
      {imgState}
      {onImgError}
      {retryImage}
      {onImgLoad}
    />
  {/each}
</div>

<style>
  .rd-probe {
    position: fixed;
    left: -100000px;
    top: 0;
    visibility: hidden;
    pointer-events: none;
    z-index: -1;
    contain: layout style;
  }
</style>
