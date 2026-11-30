<script>
  import { fmtChars, fmtDuration } from './statsFormat.js';

  export let overview = null;
  export let days = 7;
  export let compact = false;
  // flat：嵌在卡片里时不再套第二层卡片边框
  export let flat = false;
</script>

{#if overview}
  <div class="stat-grid">
    <div class="card stat-card" class:compact class:flat>
      <div class="stat-label">阅读时长</div>
      <div class="stat-num">{fmtDuration(overview.total_seconds)}</div>
      <div class="stat-note">最近 {days} 天</div>
    </div>
    <div class="card stat-card" class:compact class:flat>
      <div class="stat-label">阅读字数</div>
      <div class="stat-num">{fmtChars(overview.total_chars)}</div>
      <div class="stat-note">最近 {days} 天</div>
    </div>
    <div class="card stat-card" class:compact class:flat>
      <div class="stat-label">连续阅读</div>
      <div class="stat-num">{overview.streak_days || 0} 天</div>
      <div class="stat-note">最长 {overview.longest_streak_days || 0} 天</div>
    </div>
    <div class="card stat-card" class:compact class:flat>
      <div class="stat-label">今日阅读</div>
      <div class="stat-num">{fmtDuration(overview.today_seconds)}</div>
      <div class="stat-note">按本机日期统计</div>
    </div>
  </div>
{/if}
