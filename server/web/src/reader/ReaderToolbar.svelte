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
  <div class="rd-left">
    <button class="rd-btn" on:click={() => dispatch('back')} aria-label="返回书架">‹ 返回</button>
    {#if tempLabel}
      <span class="rd-temp" title="临时缓存：读到哪章缓存哪章，可能被自动清理">{tempLabel}</span>
    {/if}
    {#if tempHint}
      <span class="rd-temp-hint">{tempHint}</span>
    {/if}
  </div>
  <div class="rd-chapter-nav" role="group" aria-label="章节切换">
    <button
      class="rd-step"
      on:click={() => dispatch('prev-chapter')}
      disabled={prevPos < 0}
      aria-label="上一章"
      title="上一章">‹</button
    >
    <div class="rd-title" title={title}>{title}</div>
    <button
      class="rd-step"
      on:click={() => dispatch('next-chapter')}
      disabled={nextPos < 0}
      aria-label="下一章"
      title="下一章">›</button
    >
  </div>
  <div class="rd-right">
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
  </div>
</header>

<style>
  /* 覆盖式控制栏：绝对定位浮在正文之上，不参与 .rd-root 的纵向布局。 */
  .rd-bar {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    z-index: 22;
    display: grid;
    /* 两侧至少放得下自己的按钮；空间富余时等分，章节组才会真正居中。
       用 min-content 兜底，窗口很窄时也不会让两侧按钮压到书名上。 */
    grid-template-columns: minmax(min-content, 1fr) auto minmax(min-content, 1fr);
    align-items: center;
    gap: 6px;
    padding: calc(env(safe-area-inset-top) + 6px) 8px 6px;
    background: var(--rd-panel);
    border-bottom: 1px solid var(--rd-border);
    box-shadow: 0 2px 10px rgba(0, 0, 0, 0.14);
    /* visibility 延后到淡出结束再切换，否则收起会变成硬切。 */
    transition: opacity 0.16s ease, visibility 0s linear 0s;
  }
  .rd-bar.hidden {
    opacity: 0;
    visibility: hidden;
    pointer-events: none;
    /* 收起略快，但仍保留一段可感知的淡出。 */
    transition: opacity 0.13s ease, visibility 0s linear 0.13s;
  }
  .rd-left,
  .rd-right {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .rd-right { justify-content: flex-end; }
  .rd-title {
    flex: 0 1 auto;
    min-width: 0;
    padding: 0 6px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
    font-size: 14px;
    text-align: center;
  }
  /* 上一章 / 书名 / 下一章做成一个整体，箭头贴着书名走；
     空间足够时两侧等分，让这一组在整条顶栏里真正居中。 */
  .rd-chapter-nav {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 2px;
    min-width: 0;
    max-width: min(32vw, 480px);
    padding: 1px;
    border: 1px solid var(--rd-border);
    border-radius: 10px;
  }
  .rd-step {
    flex: none;
    width: 34px;
    min-height: 34px;
    padding: 0;
    background: transparent;
    color: var(--rd-fg);
    border: 0;
    border-radius: 7px;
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
  /* 手机宽度下没有空间让章节组独立居中：回到单行 flex，
     书名吃满剩余宽度，两个箭头仍然挨着书名。 */
  @media (max-width: 440px) {
    .rd-bar { display: flex; }
    .rd-left,
    .rd-right { flex: none; }
    .rd-chapter-nav {
      flex: 1 1 auto;
      max-width: none;
      padding: 0;
      border: 0;
      border-radius: 0;
    }
    .rd-step {
      width: auto;
      min-width: 32px;
      padding: 0 7px;
      border: 1px solid var(--rd-border);
      border-radius: 8px;
    }
    .rd-title {
      flex: 1 1 auto;
      padding: 0 4px;
    }
  }
</style>
