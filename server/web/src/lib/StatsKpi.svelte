<script>
  import { fmtChars, fmtDuration } from './statsFormat.js';

  export let overview = null;
  export let days = 7;
  export let compact = false;
</script>

{#if overview}
  <div class="kpi-grid" class:compact>
    <div class="card kpi">
      <div class="kpi-label">阅读时长</div>
      <div class="kpi-num">{fmtDuration(overview.total_seconds)}</div>
      <div class="muted tiny-note">最近 {days} 天</div>
    </div>
    <div class="card kpi">
      <div class="kpi-label">阅读字数</div>
      <div class="kpi-num">{fmtChars(overview.total_chars)}</div>
      <div class="muted tiny-note">最近 {days} 天</div>
    </div>
    <div class="card kpi">
      <div class="kpi-label">连续阅读</div>
      <div class="kpi-num">{overview.streak_days || 0} 天</div>
      <div class="muted tiny-note">最长 {overview.longest_streak_days || 0} 天</div>
    </div>
    <div class="card kpi">
      <div class="kpi-label">今日阅读</div>
      <div class="kpi-num">{fmtDuration(overview.today_seconds)}</div>
      <div class="muted tiny-note">按本机日期统计</div>
    </div>
  </div>
{/if}

<style>
  .kpi-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
    gap: 12px;
    margin-bottom: 12px;
  }
  .kpi { padding: 14px 16px; }
  .kpi-label { font-size: 12px; color: var(--muted); }
  .kpi-num { font-size: 26px; font-weight: 700; line-height: 1.3; margin: 2px 0; }
  .kpi-grid.compact {
    grid-template-columns: repeat(auto-fit, minmax(112px, 1fr));
    gap: 8px;
    margin-bottom: 0;
  }
  .compact .kpi { padding: 10px 12px; }
  .compact .kpi-num { font-size: 20px; }
</style>
