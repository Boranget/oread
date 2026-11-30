<script>
  import { createEventDispatcher, onMount } from 'svelte';
  import { api } from '../../lib/api.js';
  import { route, navigate, href, buildPath } from '../../lib/router.js';
  import PageHead from '../../lib/PageHead.svelte';
  import BackLink from '../../lib/BackLink.svelte';
  import { searchJobs } from '../../lib/searchJobsStore.js';
  import SystemHealth from './SystemHealth.svelte';

  export let role = 'user';

  const dispatch = createEventDispatcher();
  const isAdmin = role === 'admin';

  const TABS = [
    { id: 'overview', label: '总览' },
    { id: 'users', label: '用户' },
  ];

  const LOADERS = {
    users: () => import('./Users.svelte'),
  };

  let comps = {};
  let pending = {};
  let errs = {};

  let stats = null;
  let home = null;
  let overviewErr = '';
  let overviewLoading = false;

  $: tab = TABS.some((t) => t.id === $route.query.tab) ? $route.query.tab : 'overview';
  $: if (isAdmin && tab !== 'overview') ensure(tab);

  onMount(() => {
    if (isAdmin) loadOverview();
  });

  function ensure(id) {
    if (comps[id] || pending[id] || !LOADERS[id]) return;
    pending[id] = true;
    errs[id] = '';
    LOADERS[id]()
      .then((mod) => {
        comps[id] = mod.default;
      })
      .catch((e) => {
        errs[id] = `页面加载失败：${e && e.message ? e.message : e}`;
      })
      .finally(() => {
        pending[id] = false;
      });
  }

  function setTab(id) {
    navigate(buildPath('/admin', { tab: id === 'overview' ? undefined : id }));
  }

  async function loadOverview() {
    overviewLoading = true;
    overviewErr = '';
    try {
      const [s, h] = await Promise.all([api.libraryStats(), api.libraryHome()]);
      stats = s;
      home = h;
    } catch (e) {
      overviewErr = e.message;
    } finally {
      overviewLoading = false;
    }
  }

  function fmtBytes(n) {
    const v = Number(n) || 0;
    if (v >= 1024 * 1024 * 1024) return (v / (1024 * 1024 * 1024)).toFixed(2) + ' GB';
    if (v >= 1024 * 1024) return (v / (1024 * 1024)).toFixed(1) + ' MB';
    if (v >= 1024) return (v / 1024).toFixed(1) + ' KB';
    return v + ' B';
  }
</script>

<PageHead backTo="/library" backLabel="图书馆" title="管理">
  <svelte:fragment slot="actions">
    {#if tab === 'overview'}
      <button class="ghost" on:click={loadOverview} disabled={overviewLoading}>{overviewLoading ? '读取中…' : '刷新'}</button>
    {/if}
  </svelte:fragment>
</PageHead>

{#if !isAdmin}
  <div class="card">
    <p class="err">需要管理员权限。</p>
    <BackLink to="/shelf" label="书架" />
  </div>
{:else}
<div class="page-stack">
  <div class="tabs">
    {#each TABS as t (t.id)}
      <button class:on={tab === t.id} on:click={() => setTab(t.id)}>
        {t.label}
      </button>
    {/each}
  </div>

  {#if tab === 'overview'}
    {#if overviewErr}<p class="err">{overviewErr}</p>{/if}
    {#if overviewLoading && !stats}
      <p class="loading">读取中…</p>
    {:else}
      <div class="stat-grid">
        <a class="card stat-card" href={href('/acquire?tab=collection')}>
          <span class="stat-label">馆藏</span>
          <span class="stat-num">{stats ? stats.collection.books : '—'} 本</span>
          <span class="stat-note">{stats ? `${stats.collection.chapters} 章 · ${fmtBytes(stats.collection.bytes)}` : ''}</span>
        </a>
        <a class="card stat-card" href={href('/acquire?tab=collection')}>
          <span class="stat-label">临时缓存</span>
          <span class="stat-num">{stats ? stats.temp.books : '—'} 本</span>
          <span class="stat-note">{stats ? `${fmtBytes(stats.temp.bytes)} · ${stats.temp.ttl_days} 天回收` : ''}</span>
        </a>
        <div class="card stat-card">
          <span class="stat-label">磁盘剩余</span>
          <span class="stat-num">{stats && stats.disk.free_mb != null ? fmtBytes(stats.disk.free_bytes) : '未知'}</span>
          <span class="stat-note">{stats ? `安全阀 ${stats.disk.floor_mb} MB` : ''}</span>
        </div>
        <a class="card stat-card" href={href('/acquire?tab=online&sub=discover')}>
          <span class="stat-label">搜索任务</span>
          <span class="stat-num">{$searchJobs.active} 个运行中</span>
          <span class="stat-note">共 {$searchJobs.jobs.length} 条记录</span>
        </a>
      </div>

      {#if home && home.stats}
        <div class="card">
          <div class="section-head">
            <h3>我的阅读</h3>
            <div class="page-actions">
              <a class="ghost-link" href={href('/library')}>去图书馆</a>
            </div>
          </div>
          <div class="stat-grid">
            <a class="card stat-card compact flat" href={href('/shelf?status=reading')}><b class="stat-num">{home.stats.reading}</b><span class="stat-label">在读</span></a>
            <a class="card stat-card compact flat" href={href('/shelf?status=none')}><b class="stat-num">{home.stats.unread || 0}</b><span class="stat-label">未读</span></a>
            <a class="card stat-card compact flat" href={href('/shelf?status=finished')}><b class="stat-num">{home.stats.finished}</b><span class="stat-label">已读</span></a>
            <a class="card stat-card compact flat" href={href('/shelf')}><b class="stat-num">{home.stats.shelf}</b><span class="stat-label">在书架</span></a>
          </div>
        </div>
      {/if}

      {#if stats && stats.disk.download_paused}
        <div class="warn-box">
          <div class="warn-title">后台整本下载已暂停</div>
          <div class="warn-item">磁盘剩余空间低于安全阀（{stats.disk.floor_mb} MB）。阅读与临时缓存不受影响，空间恢复后采购单会自动继续。</div>
        </div>
      {/if}

      <SystemHealth />
    {/if}
  {:else if comps[tab]}
    <svelte:component
      this={comps[tab]}
      {role}
      on:open={(e) => dispatch('read', e.detail)}
      on:read={(e) => dispatch('read', e.detail)}
    />
  {:else if errs[tab]}
    <div class="card">
      <p class="err">{errs[tab]}</p>
      <button class="ghost" on:click={() => { comps = { ...comps }; ensure(tab); }}>重试</button>
    </div>
  {:else}
    <p class="loading">正在加载…</p>
  {/if}
</div>
{/if}

<style>
  a.stat-card { color: var(--fg); text-decoration: none; }
  a.stat-card:hover { border-color: var(--accent); }
</style>
