<script>
  // 临时缓存是馆藏维护的独立入口：单独包一层，避免与馆藏维护共用同一个
  // 组件实例导致 initialTier 只在首次创建时生效。
  import CollectionAdmin from './CollectionAdmin.svelte';
</script>

<CollectionAdmin initialTier="temp" />
