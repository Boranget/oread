<script>
  import { onMount, tick } from 'svelte';
  import { dialogState, settleDialog } from './dialog.js';

  let current = null;
  let confirmBtn = null;

  onMount(() => dialogState.subscribe((v) => (current = v)));

  $: if (current && confirmBtn) {
    tick().then(() => confirmBtn && confirmBtn.focus());
  }

  function onKeydown(e) {
    if (!current) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      // 捕获阶段截断：避免页面自己的 Esc / Enter 快捷键在对话框关闭后又被触发一次。
      e.stopImmediatePropagation();
      settleDialog(current.id, false);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      e.stopImmediatePropagation();
      settleDialog(current.id, true);
    }
  }
</script>

<svelte:window on:keydown|capture={onKeydown} />

{#if current}
  <div
    class="modal-mask"
    role="presentation"
    on:click|self={() => settleDialog(current.id, false)}
  >
    <div class="modal dl-modal" role="dialog" aria-modal="true" aria-labelledby="dl-title">
      <h3 id="dl-title">{current.title || (current.kind === 'alert' ? '提示' : '请确认')}</h3>
      {#if current.message}
        <p class="dl-msg">{current.message}</p>
      {/if}
      {#if current.details.length}
        <ul class="dl-list">
          {#each current.details as item}
            <li>
              <b>{item.label}</b>
              {#if item.meta}<span class="muted">{item.meta}</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}
      <div class="dl-actions">
        {#if current.kind !== 'alert'}
          <button class="ghost" on:click={() => settleDialog(current.id, false)}>
            {current.cancelText}
          </button>
        {/if}
        <button
          bind:this={confirmBtn}
          class:danger={current.danger}
          on:click={() => settleDialog(current.id, true)}
        >
          {current.confirmText}
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .dl-modal { max-width: 440px; }
  .dl-modal h3 { margin: 0 0 10px; font-size: 16px; }
  .dl-msg {
    margin: 0;
    white-space: pre-wrap;
    line-height: 1.7;
    color: var(--fg);
    overflow-wrap: anywhere;
  }
  .dl-list {
    margin: 12px 0 0;
    padding: 10px 12px 10px 28px;
    max-height: 220px;
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 8px;
    line-height: 1.6;
  }
  .dl-list li { overflow-wrap: anywhere; }
  .dl-list .muted { margin-left: 6px; }
  .dl-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 18px;
  }
  .dl-actions button { min-width: 76px; }
</style>
