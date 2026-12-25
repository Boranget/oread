<script>
  import { onMount } from 'svelte';
  import { api } from './api.js';
  import { describeFailure } from './apiErrors.js';

  // 存储与缓存维护：只读统计 + 手动清理过期/残留数据。
  // 不碰永久馆藏、修复备份（.repair/history）和回收站（trash），后端也拒绝清理它们。
  let data = null;
  let loading = false;
  let cleaning = false;
  let confirmOpen = false;
  let err = '';
  let notice = '';
  let cleanErr = '';

  onMount(load);

  async function load() {
    loading = true;
    err = '';
    try {
      data = await api.libraryStorage();
    } catch (e) {
      err = describeFailure(e, '读取存储状态');
    } finally {
      loading = false;
    }
  }

  async function runClean() {
    cleaning = true;
    cleanErr = '';
    notice = '';
    try {
      const r = await api.libraryStorageClean();
      const parts = [];
      if (r.temp_books) parts.push(`${r.temp_books} 本过期缓存`);
      if (r.trashed) parts.push(`${r.trashed} 个目录移入回收站`);
      if (r.bytes_freed) parts.push(`释放 ${fmtBytes(r.bytes_freed)}`);
      notice = parts.length ? `已清理：${parts.join('，')}。` : '没有需要清理的过期数据。';
      confirmOpen = false;
      await load();
    } catch (e) {
      cleanErr = describeFailure(e, '清理过期数据');
    } finally {
      cleaning = false;
    }
  }

  function fmtBytes(n) {
    const v = Number(n) || 0;
    if (v >= 1024 * 1024 * 1024) return (v / (1024 * 1024 * 1024)).toFixed(2) + ' GB';
    if (v >= 1024 * 1024) return (v / (1024 * 1024)).toFixed(1) + ' MB';
    if (v >= 1024) return (v / 1024).toFixed(1) + ' KB';
    return v + ' B';
  }

  $: totalCleanable = data
    ? (data.cleanable || []).reduce((sum, b) => sum + (Number(b.bytes) || 0), 0)
    : 0;
  $: hasCleanable = data
    ? (data.cleanable || []).some((b) => (Number(b.bytes) || 0) > 0 || (Number(b.entries) || 0) > 0)
    : false;
</script>

<div class="card">
  <div class="section-head">
    <h3>存储与缓存</h3>
    <div class="page-actions">
      <button class="ghost" on:click={load} disabled={loading || cleaning}>{loading ? '读取中…' : '刷新'}</button>
      <button
        class="ghost"
        on:click={() => { confirmOpen = !confirmOpen; cleanErr = ''; notice = ''; }}
        disabled={loading || cleaning || !data}
      >
        {confirmOpen ? '取消清理' : '清理过期数据'}
      </button>
    </div>
  </div>

  {#if err}<p class="err">{err}</p>{/if}
  {#if cleanErr}<p class="err">{cleanErr}</p>{/if}
  {#if notice}<p class="ok-note">{notice}</p>{/if}

  {#if confirmOpen && data}
    <div class="confirm-box">
      <p>
        将清理：过期临时缓存（{data.temp.expired_books} 本，移入回收站）、导入/修复暂存、
        过期 AI 修复令牌、1 小时前的导出文件。暂存数据约 <b>{fmtBytes(totalCleanable)}</b>。
      </p>
      <p class="muted field-hint">不会删除永久馆藏、修复备份和回收站内容。</p>
      <div class="confirm-actions">
        <button on:click={runClean} disabled={cleaning}>{cleaning ? '清理中…' : '确认清理'}</button>
      </div>
    </div>
  {/if}

  {#if loading && !data}
    <p class="loading">读取存储状态…</p>
  {:else if data}
    <div class="health-grid">
      <div>
        <span class="muted">临时缓存</span>
        <b>{data.temp.books} 本 · {fmtBytes(data.temp.bytes)}</b>
        <span class="muted">{data.temp.expired_books} 本已过期 · {data.temp.ttl_days} 天回收</span>
      </div>
      <div>
        <span class="muted">磁盘剩余</span>
        <b>{data.disk.free_mb == null ? '未知' : fmtBytes(data.disk.free_bytes)}</b>
        <span class="muted">安全阀 {data.disk.floor_mb} MB</span>
      </div>
    </div>

    {#if data.disk.paused}
      <div class="warn-box">
        <div class="warn-title">磁盘空间低于安全阀</div>
        <div class="warn-item">后台整本下载已暂停，阅读不受影响。清理过期数据或释放磁盘空间后可恢复。</div>
      </div>
    {/if}

    <div class="bucket-block">
      <div class="muted field-hint note-block">可清理（只清过期/残留）</div>
      <ul>
        {#each data.cleanable as b (b.label)}
          <li>
            <span class="name">{b.label}</span>
            <span class="muted">{b.entries} 项</span>
            <b>{fmtBytes(b.bytes)}</b>
          </li>
        {/each}
      </ul>
    </div>

    <div class="bucket-block">
      <div class="muted field-hint note-block">受保护（不会自动清理）</div>
      <ul>
        {#each data.protected as b (b.label)}
          <li>
            <span class="name">{b.label}</span>
            <span class="muted">{b.entries} 项</span>
            <b>{fmtBytes(b.bytes)}</b>
          </li>
        {/each}
      </ul>
    </div>

    <p class="muted field-hint">
      清理只处理过期/残留数据；修复备份可在书籍详情里回滚，回收站需手动清空。{hasCleanable ? '' : '当前没有残留。'}
    </p>
  {:else}
    <p class="muted">暂无存储数据。</p>
  {/if}
</div>

<style>
  .health-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(180px, 1fr)); gap: 10px; }
  .health-grid > div { display: flex; flex-direction: column; gap: 2px; }
  .health-grid span { font-size: 12px; }
  .health-grid b { font-size: 15px; font-variant-numeric: tabular-nums; }
  .bucket-block { margin-top: 14px; }
  .bucket-block ul { list-style: none; margin: 6px 0 0; padding: 0; display: grid; gap: 4px; font-size: 12px; }
  .bucket-block li { display: grid; grid-template-columns: minmax(0, 1fr) max-content max-content; gap: 10px; align-items: baseline; }
  .bucket-block .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bucket-block b { font-variant-numeric: tabular-nums; white-space: nowrap; }
  .confirm-box { border: 1px solid var(--border); border-radius: 8px; padding: 10px 12px; margin: 10px 0; background: var(--soft-bg, #f6f6f7); }
  .confirm-box p { margin: 0 0 6px; }
  .confirm-actions { display: flex; gap: 8px; }
  .ok-note { color: var(--ok, #2f7d4f); font-size: 13px; }
</style>
