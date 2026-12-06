<script>
  import { createEventDispatcher } from 'svelte';

  export let visible = true;
  export let title = '';
  export let showToc = false;
  export let showBookmarks = false;
  export let prevPos = -1;
  export let nextPos = -1;
  // 试读标记（所有用户可见）与入馆按钮（仅管理员，由上层决定是否给文案）。
  export let tempLabel = '';
  export let tempHint = '';
  export let collectLabel = '';
  export let collectBusy = false;

  const dispatch = createEventDispatcher();
</script>

<!--
  控制栏始终留在 DOM 里，只用 hidden 类切换显隐：
  这样显示/隐藏不会改变正文视口高度，也就不会触发重新分页。
-->
<header class="rd-bar" class:hidden={!visible} aria-hidden={!visible}>
  <button class="rd-btn" on:click={() => dispatch('back')} aria-label="返回书架">‹ 返回</button>
  {#if tempLabel}
    <span class="rd-temp" title="临时缓存：读到哪章缓存哪章，可能被自动清理">{tempLabel}</span>
  {/if}
  {#if tempHint}
    <span class="rd-temp-hint">{tempHint}</span>
  {/if}
  <div class="rd-chapter-nav">
    <button
      class="rd-step"
      on:click={() => dispatch('prev-chapter')}
      disabled={prevPos < 0}
      aria-label="上一章"
      title="上一章">‹</button
    >
    <div class="rd-title">{title}</div>
    <button
      class="rd-step"
      on:click={() => dispatch('next-chapter')}
      disabled={nextPos < 0}
      aria-label="下一章"
      title="下一章">›</button
    >
  </div>
  {#if collectLabel}
    <button
      class="rd-btn rd-collect"
      on:click={() => dispatch('collect')}
      disabled={collectBusy}
      aria-label="加入馆藏"
      title="加入馆藏并下载整本"
    >{collectBusy ? '入馆中…' : collectLabel}</button>
  {/if}
  <button
    class="rd-btn"
    on:click={() => dispatch('toc')}
    aria-expanded={showToc}
    aria-label="打开目录">目录</button
  >
  <button
    class="rd-btn"
    on:click={() => dispatch('bookmarks')}
    aria-expanded={showBookmarks}
    aria-label="书签">书签</button
  >
  <button class="rd-btn" on:click={() => dispatch('export')} aria-label="导出 TXT">导出</button>
  <button class="rd-btn" on:click={() => dispatch('settings')} aria-label="阅读设置">Aa</button>
</header>

<style>
  /* 覆盖式控制栏：绝对定位浮在正文之上，不参与 .rd-root 的纵向布局。 */
  .rd-bar {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    z-index: 22;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: calc(env(safe-area-inset-top) + 6px) 8px 6px;
    background: var(--rd-panel);
    border-bottom: 1px solid var(--rd-border);
    box-shadow: 0 2px 10px rgba(0, 0, 0, 0.14);
    transition: opacity 0.14s ease;
  }
  .rd-bar.hidden {
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    /* 收起比展开更快，避免控制栏在正文上停留。 */
    transition-duration: 0.07s;
  }
  .rd-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
    font-size: 14px;
    text-align: center;
  }
  .rd-chapter-nav {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 2px;
  }
  .rd-step {
    flex: none;
    background: transparent;
    color: var(--rd-fg);
    border: 1px solid var(--rd-border);
    border-radius: 8px;
    padding: 0 7px;
    min-width: 32px;
    min-height: 38px;
    font-size: 18px;
    line-height: 1;
  }
  .rd-step:hover { background: var(--rd-border); }
  .rd-step:disabled { opacity: 0.35; }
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
  .rd-btn:disabled { opacity: 0.5; }
  .rd-temp {
    flex: none;
    padding: 2px 7px;
    border: 1px solid var(--rd-accent);
    border-radius: 999px;
    color: var(--rd-accent);
    font-size: 11px;
    line-height: 1.5;
    white-space: nowrap;
  }
  .rd-temp-hint {
    flex: none;
    color: var(--rd-muted, #888);
    font-size: 11px;
    white-space: nowrap;
  }
  .rd-collect {
    color: var(--rd-accent);
    border-color: var(--rd-accent);
    font-weight: 600;
  }
</style>
