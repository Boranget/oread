<script>
  export let block;
  export let imgState = {};
  export let onImgError = () => {};
  export let retryImage = () => {};
  // 图片解码后回报自然宽高；只有测量层需要，页面渲染时默认 no-op。
  export let onImgLoad = () => {};
  // 只有隐藏测量层需要 data-probe；页面渲染时传 -1，避免污染查询。
  export let probeIndex = -1;

  $: paraAttr = block.paraIndex >= 0 ? block.paraIndex : undefined;
  $: probeAttr = probeIndex >= 0 ? probeIndex : undefined;
  $: mid = block.last === false;
  $: cont = block.first === false;
</script>

{#if block.type === 'meta'}
  <div class="rd-meta-wrap" data-probe={probeAttr}>
    <div class="rd-meta">
      {#if block.author}<span>{block.author}</span>{/if}
      {#if block.origin}<span class="dot">·</span><span>{block.origin}</span>{/if}
      {#if block.chapter}<span class="dot">·</span><span>第 {block.chapter} / {block.total} 章</span>{/if}
    </div>
    {#if block.stale}<div class="stale-hint" role="note">书源暂不可用，显示已缓存内容</div>{/if}
  </div>
{:else if block.type === 'title'}
  <h1 class="rd-chapter-title" data-probe={probeAttr}><span data-text>{block.text}</span></h1>
{:else if block.type === 'image'}
  <div class="rd-img" data-probe={probeAttr} data-para={paraAttr}>
    {#if imgState[block.src]?.status === 'ok'}
      <img
        src={imgState[block.src].objectUrl}
        alt={block.alt || '插图'}
        width={imgState[block.src].width || undefined}
        height={imgState[block.src].height || undefined}
        on:load={(e) =>
          onImgLoad(block.src, e.currentTarget.naturalWidth, e.currentTarget.naturalHeight)}
        on:error={() => onImgError(block.src)}
      />
    {:else if imgState[block.src]?.status === 'error'}
      <div class="rd-img-ph">
        <div>插图加载失败</div>
        <div class="rd-img-err">{imgState[block.src].error}</div>
        <button class="rd-btn" on:click={() => retryImage(block.src)}>重试</button>
      </div>
    {:else}
      <div class="rd-img-ph">插图加载中…</div>
    {/if}
  </div>
{:else if block.type === 'heading'}
  <p
    class="rd-p rd-h"
    class:rd-frag-mid={mid}
    class:rd-frag-cont={cont}
    data-probe={probeAttr}
    data-para={paraAttr}
  ><span data-text>{block.text}</span></p>
{:else if block.type === 'li'}
  <p
    class="rd-p rd-li"
    class:rd-frag-mid={mid}
    class:rd-frag-cont={cont}
    style={`margin-left:${(block.level || 0) * 1.4}em`}
    data-probe={probeAttr}
    data-para={paraAttr}
  >{#if block.marker}<span class="rd-li-mark">{block.marker}</span>{/if}<span data-text>{block.text}</span></p>
{:else if block.type === 'code'}
  <pre
    class="rd-code"
    class:rd-frag-mid={mid}
    data-probe={probeAttr}
    data-para={paraAttr}
  ><span data-text>{block.text}</span></pre>
{:else if block.type === 'divider'}
  <hr class="rd-divider" data-probe={probeAttr} data-para={paraAttr}>
{:else if block.type === 'table'}
  <div class="rd-table-wrap" class:rd-frag-mid={mid} data-probe={probeAttr} data-para={paraAttr}>
    <table class="rd-table">
      {#if block.caption}<caption>{block.caption}</caption>{/if}
      <tbody>
        {#each block.rows as row, ri}
          <tr
            class:rd-thead={row.header}
            data-row={ri}
            data-header={row.header || (row.cells && row.cells.length && row.cells.every((c) => c.header)) ? '1' : undefined}
          >
            {#each row.cells as cell}
              {#if cell.header || row.header}
                <th colspan={cell.colspan} rowspan={cell.rowspan}>{cell.text}</th>
              {:else}
                <td colspan={cell.colspan} rowspan={cell.rowspan}>{cell.text}</td>
              {/if}
            {/each}
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{:else if block.type === 'math'}
  <div class="rd-math" data-probe={probeAttr} data-para={paraAttr}>
    {#if block.mathml}{@html block.mathml}{:else}{block.text}{/if}
  </div>
{:else}
  <p
    class="rd-p"
    class:rd-frag-mid={mid}
    class:rd-frag-cont={cont}
    data-probe={probeAttr}
    data-para={paraAttr}
  ><span data-text>{block.text}</span></p>
{/if}

<style>
  .rd-meta {
    font-size: 12px;
    color: var(--rd-muted);
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: center;
  }
  .rd-meta-wrap { margin-bottom: 14px; }
  .dot { opacity: 0.6; }
  .stale-hint {
    font-size: 12px;
    color: var(--rd-muted);
    border: 1px solid var(--rd-border, #ccc);
    border-radius: 6px;
    padding: 4px 8px;
    margin: 8px 0 0;
  }
  .rd-chapter-title {
    font-size: 1.25em;
    line-height: 1.5;
    margin: 0 0 16px;
    font-weight: 600;
  }
  .rd-p {
    margin: 0 0 0.85em;
    text-indent: 2em;
    word-break: break-word;
  }
  /* 跨页续段：不缩进、页尾半段不留 margin，视觉上仍是同一段。 */
  .rd-frag-cont { text-indent: 0; }
  .rd-frag-mid { margin-bottom: 0; }
  .rd-h {
    margin: 1.2em 0 0.6em;
    text-indent: 0;
    font-weight: 600;
  }
  .rd-li {
    text-indent: 0;
  }
  .rd-li-mark {
    display: inline-block;
    min-width: 1.6em;
  }
  .rd-code {
    margin: 0 0 0.85em;
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.88em;
    line-height: 1.5;
    white-space: pre-wrap;
    word-break: break-word;
    overflow-wrap: anywhere;
    tab-size: 4;
  }
  .rd-divider {
    border: none;
    border-top: 1px solid var(--rd-border, #bbb);
    margin: 1.4em 0;
  }
  .rd-table-wrap {
    margin: 0 0 1em;
    max-width: 100%;
    overflow-x: auto;
    -webkit-overflow-scrolling: touch;
  }
  .rd-table {
    border-collapse: collapse;
    min-width: 100%;
    font-size: 0.92em;
    line-height: 1.45;
  }
  .rd-table caption {
    caption-side: top;
    text-align: left;
    font-weight: 600;
    padding: 0 0 0.45em;
  }
  .rd-table th,
  .rd-table td {
    border: 1px solid var(--rd-border, #bbb);
    padding: 0.35em 0.55em;
    text-align: left;
    vertical-align: top;
    white-space: pre-wrap;
    word-break: break-word;
    overflow-wrap: anywhere;
  }
  .rd-table th,
  .rd-table tr.rd-thead td {
    font-weight: 600;
    background: rgba(127, 127, 127, 0.12);
  }
  .rd-math {
    margin: 0.9em 0;
    overflow-x: auto;
    text-align: center;
  }
  .rd-math math {
    font-size: 1.05em;
  }
  .rd-img {
    display: block;
    margin: 0.8em 0;
    text-align: center;
    break-inside: avoid;
    page-break-inside: avoid;
  }
  .rd-img img {
    display: block;
    margin: 0 auto;
    max-width: 100%;
    max-height: var(--rd-img-max-h, none);
    height: auto;
    object-fit: contain;
    border-radius: 4px;
  }
  .rd-img-ph {
    display: block;
    padding: 18px 12px;
    border: 1px dashed var(--rd-border);
    color: var(--rd-muted);
    font-size: 13px;
    text-align: center;
  }
  .rd-img-err {
    margin-top: 4px;
    font-size: 12px;
    word-break: break-all;
  }
  .rd-img-ph .rd-btn {
    margin-top: 10px;
  }
  .rd-btn {
    background: transparent;
    color: var(--rd-fg);
    border: 1px solid var(--rd-border);
    border-radius: 8px;
    padding: 7px 12px;
    font-size: 13px;
    min-height: 38px;
    white-space: nowrap;
  }
  .rd-btn:hover { background: var(--rd-border); }
  :global(html[data-vp='sm']) .rd-img img {
    width: 100%;
  }
</style>
