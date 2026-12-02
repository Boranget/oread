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
  style={`width:${Math.max(1, contentWidth)}px;font-size:${fontSize}px;line-height:${lineHeight};font-family:${fontStack};`}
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
