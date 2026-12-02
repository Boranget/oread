<script>
  import ReaderBlock from './ReaderBlock.svelte';

  export let page = null;
  export let pageW = 0;
  export let pageH = 0;
  export let fixed = true;
  export let fontSize = 18;
  export let lineHeight = 1.75;
  export let fontStack = 'serif';
  export let imgState = {};
  export let onImgError = () => {};
  export let retryImage = () => {};

  $: fragments = page && Array.isArray(page.fragments) ? page.fragments : [];
</script>

<div
  class="rd-page"
  class:fixed
  style={`width:${pageW}px;${fixed ? `height:${pageH}px;--rd-img-max-h:${Math.max(0, pageH - 36 - fontSize * 1.8)}px;` : ''}font-size:${fontSize}px;line-height:${lineHeight};font-family:${fontStack};`}
>
  {#each fragments as block}
    <ReaderBlock
      {block}
      {imgState}
      {onImgError}
      {retryImage}
    />
  {/each}
</div>

<style>
  .rd-page {
    box-sizing: border-box;
    padding: 18px 18px calc(18px + env(safe-area-inset-bottom));
    overflow: visible;
    color: var(--rd-fg);
  }
  .rd-page.fixed {
    overflow: hidden;
    padding-bottom: 18px;
  }
</style>
