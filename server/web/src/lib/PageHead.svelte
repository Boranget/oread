<script>
  import BackLink from './BackLink.svelte';

  // 页头唯一结构：返回行（可选）+ 标题行（标题 / meta / 操作）。
  // 顶级页不传 backTo；二级页统一由这里渲染返回入口。
  export let title = '';
  export let meta = '';
  export let backTo = '';
  export let backLabel = '返回';
</script>

<div class="page-head">
  {#if backTo}
    <div class="page-head-top">
      <BackLink to={backTo} label={backLabel} />
    </div>
  {/if}
  <div class="page-head-main">
    <h2>{title}</h2>
    {#if meta}<span class="page-count">{meta}</span>{/if}
    {#if $$slots.actions}
      <div class="page-actions">
        <slot name="actions" />
      </div>
    {/if}
  </div>
</div>
