<script>
  import { href } from './router.js';

  // 统一的二级页返回入口：文字导航，不使用描边/胶囊，避免和操作按钮抢视觉。
  export let to = '/shelf';
  export let label = '返回';
</script>

<a class="back-link" href={href(to)} aria-label={`返回${label}`}>
  <span class="arrow" aria-hidden="true">←</span>
  <span>{label}</span>
</a>

<style>
  .back-link {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: 32px;
    padding: 4px 8px 4px 0;
    color: var(--muted);
    text-decoration: none;
    font-size: 13px;
    line-height: 1.2;
    white-space: nowrap;
  }
  .back-link:hover {
    color: var(--accent);
  }
  .arrow {
    font-size: 15px;
    line-height: 1;
  }
  @media (max-width: 560px) {
    .back-link {
      min-height: 44px;
    }
  }
</style>
