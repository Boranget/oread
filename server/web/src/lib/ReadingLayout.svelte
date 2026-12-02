<script>
  import { createEventDispatcher } from 'svelte';
  import { FONT_OPTIONS, WIDTH_OPTIONS } from './readingPrefs.js';
  import { THEMES, THEME_LABELS } from './theme.js';

  // 阅读排版的公共控件：字号、行距、页宽、字体族、配色主题。
  // 「我的」用滑块并随表单保存，阅读器 Aa 面板用步进按钮即时生效；
  // 两边共享同一套选项与边界值，避免字号范围、字体列表各写一份后漂移。
  export let font = 18;
  export let line = 1.75;
  export let width = 'normal';
  export let fontFamily = 'serif';
  export let theme = 'light';
  export let variant = 'account'; // 'account' | 'reader'
  export let showWidth = true;
  export let showHints = false;
  export let busyField = '';
  export let disabled = false;

  const dispatch = createEventDispatcher();
  const MIN_FONT = 12;
  const MAX_FONT = 30;
  const MIN_LINE = 1.2;
  const MAX_LINE = 2.6;

  $: reader = variant === 'reader';
  $: fontValue = clamp(Number(font) || 18, MIN_FONT, MAX_FONT);
  $: lineValue = clamp(Number(line) || 1.75, MIN_LINE, MAX_LINE);

  function clamp(n, min, max) {
    return Math.min(max, Math.max(min, n));
  }

  function setFont(v) {
    dispatch('font', clamp(Number(v) || MIN_FONT, MIN_FONT, MAX_FONT));
  }

  function setLine(v) {
    const n = Math.round((Number(v) || MIN_LINE) * 10) / 10;
    dispatch('line', clamp(n, MIN_LINE, MAX_LINE));
  }
</script>

<div class="rl" class:reader>
  {#if reader}
    <div class="rl-row">
      <span class="rl-label">字号</span>
      <div class="stepper">
        <button
          class="rl-btn"
          on:click={() => dispatch('font-step', -1)}
          disabled={disabled || fontValue <= MIN_FONT}>A−</button>
        <span class="rl-val">{fontValue}</span>
        <button
          class="rl-btn"
          on:click={() => dispatch('font-step', 1)}
          disabled={disabled || fontValue >= MAX_FONT}>A+</button>
      </div>
    </div>

    <div class="rl-row">
      <span class="rl-label">行距</span>
      <div class="stepper">
        <button
          class="rl-btn"
          on:click={() => dispatch('line-step', -0.1)}
          disabled={disabled || lineValue <= MIN_LINE}>−</button>
        <span class="rl-val">{lineValue.toFixed(1)}</span>
        <button
          class="rl-btn"
          on:click={() => dispatch('line-step', 0.1)}
          disabled={disabled || lineValue >= MAX_LINE}>+</button>
      </div>
    </div>
  {:else}
    <div class="rl-field">
      <div class="rl-label">
        <span>字号</span>
        <span class="rl-val">{fontValue}px</span>
      </div>
      <input
        type="range"
        min={MIN_FONT}
        max={MAX_FONT}
        step="1"
        value={fontValue}
        disabled={disabled}
        on:input={(e) => setFont(e.currentTarget.value)}
      />
      <div class="rl-scale"><span>{MIN_FONT}</span><span>{MAX_FONT}</span></div>
    </div>

    <div class="rl-field">
      <div class="rl-label">
        <span>行距</span>
        <span class="rl-val">{lineValue.toFixed(1)}</span>
      </div>
      <input
        type="range"
        min={MIN_LINE}
        max={MAX_LINE}
        step="0.1"
        value={lineValue}
        disabled={disabled}
        on:input={(e) => setLine(e.currentTarget.value)}
      />
      <div class="rl-scale"><span>紧凑 {MIN_LINE}</span><span>宽松 {MAX_LINE}</span></div>
    </div>
  {/if}

  {#if showWidth}
    <div class:rl-field={!reader} class:rl-row={reader}>
      <div class="rl-label">
        <span>页宽</span>
        {#if busyField === '页宽'}<span class="rl-val">同步中…</span>{/if}
      </div>
      <div class="rl-seg">
        {#each WIDTH_OPTIONS as w}
          <button
            class:on={width === w.id}
            disabled={disabled}
            on:click={() => dispatch('width', w.id)}>{w.label}</button>
        {/each}
      </div>
      {#if showHints}
        <div class="rl-hint">
          保存到账号，换设备登录后同步；本机保留一份用于离线兜底。满屏按后端上限 2000px 保存。
        </div>
      {/if}
    </div>
  {/if}

  <div class:rl-field={!reader} class:rl-row={reader}>
    <div class="rl-label">
      <span>字体族</span>
      {#if busyField === '字体族'}<span class="rl-val">同步中…</span>{/if}
    </div>
    <div class="rl-seg">
      {#each FONT_OPTIONS as f}
        <button
          class:on={fontFamily === f.id}
          disabled={disabled}
          on:click={() => dispatch('font-family', f.id)}>{f.label}</button>
      {/each}
    </div>
    {#if showHints}
      <div class="rl-hint">保存到账号，换设备登录后同步；本机保留一份用于离线兜底。</div>
    {/if}
  </div>

  <div class:rl-field={!reader} class:rl-row={reader}>
    <div class="rl-label"><span>配色主题</span></div>
    <div class="rl-seg">
      {#each THEMES as t}
        <button class:on={theme === t} disabled={disabled} on:click={() => dispatch('theme', t)}>
          {THEME_LABELS[t]}
        </button>
      {/each}
    </div>
  </div>
</div>

<style>
  .rl {
    --rl-fg: var(--rd-fg, var(--fg, #1d1d1f));
    --rl-muted: var(--rd-muted, var(--muted, #8a8a8e));
    --rl-border: var(--rd-border, var(--border, #e3e3e6));
    --rl-panel: var(--rd-panel, var(--card, #fff));
    --rl-accent: var(--rd-accent, var(--accent, #b3392f));
    display: grid;
    gap: 14px;
  }
  .rl.reader { gap: 0; }

  .rl-field { display: grid; gap: 6px; }
  .rl.reader .rl-field { padding: 9px 0; }

  .rl-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 0;
  }
  .rl-row .rl-label { flex: 0 0 auto; }
  .rl-row .rl-seg { flex: 0 1 auto; min-width: 0; margin-left: auto; }

  .rl-label {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 13px;
    color: var(--rl-muted);
  }
  .rl.reader .rl-label { justify-content: flex-start; }
  .rl-val {
    color: var(--rl-fg);
    font-variant-numeric: tabular-nums;
    font-weight: 600;
  }

  .rl-field input[type='range'] {
    width: 100%;
    padding: 0;
    accent-color: var(--rl-accent);
  }
  .rl-scale {
    display: flex;
    justify-content: space-between;
    font-size: 11px;
    color: var(--rl-muted);
    margin-top: 2px;
  }
  .rl-hint {
    font-size: 11px;
    line-height: 1.5;
    color: var(--rl-muted);
    margin-top: 2px;
  }

  .rl-seg {
    display: flex;
    gap: 4px;
    flex-wrap: wrap;
    padding: 3px;
    border: 1px solid var(--rl-border);
    border-radius: 10px;
    background: var(--rl-panel);
  }
  .rl-seg button {
    flex: 1;
    min-height: 30px;
    padding: 4px 10px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--rl-muted);
    font-size: 12px;
    white-space: nowrap;
  }
  .rl-seg button:hover:not(.on):not(:disabled) { color: var(--rl-accent); }
  .rl-seg button.on {
    background: var(--rl-accent);
    color: var(--rd-bg, #fff);
    border-color: var(--rl-accent);
  }
  .rl-seg button:disabled { opacity: 0.5; }

  .stepper { display: flex; align-items: center; gap: 10px; }
  .stepper .rl-val { min-width: 40px; text-align: center; }
  .rl-btn {
    background: transparent;
    color: var(--rl-fg);
    border: 1px solid var(--rl-border);
    border-radius: 8px;
    padding: 7px 12px;
    font-size: 13px;
    min-height: 38px;
    white-space: nowrap;
  }
  .rl-btn:hover:not(:disabled) { background: var(--rl-border); }
  .rl-btn:disabled { opacity: 0.4; }

  @media (max-width: 680px) {
    .rl-seg button { padding: 6px 8px; }
  }
</style>
