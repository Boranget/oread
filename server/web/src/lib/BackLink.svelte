<script>
  import { href } from './router.js';

  // 统一的二级页返回入口：比文字链接更高的触控目标，移动端也容易点中。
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
    min-height: 40px;
    padding: 7px 14px 7px 11px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--card);
    color: var(--fg);
    text-decoration: none;
    font-size: 14px;
    line-height: 1.2;
    white-space: nowrap;
  }
  .back-link:hover {
    border-color: var(--accent);
    color: var(--accent);
  }
  .arrow {
    font-size: 16px;
    line-height: 1;
  }
  @media (max-width: 560px) {
    .back-link {
      min-height: 44px;
      padding-right: 16px;
    }
  }
</style>
