<script>
  import { createEventDispatcher, onMount } from 'svelte';
  import { api } from '../lib/api.js';
  import { route, navigate, buildPath } from '../lib/router.js';
  import PageHead from '../lib/PageHead.svelte';
  import BackLink from '../lib/BackLink.svelte';
  import { searchJobs } from '../lib/searchJobsStore.js';
  import LocalImport from '../lib/LocalImport.svelte';

  export let role = 'user';
  const isAdmin = role === 'admin';
  const dispatch = createEventDispatcher();

  // 采购页只保留两个入口：本地文件进馆、在线书源找书。
  const TABS = [
    { id: 'local', label: '本地导入' },
    { id: 'online', label: '在线书源' },
  ];
  const ONLINE_TABS = [
    { id: 'discover', label: '发现搜书' },
    { id: 'sources', label: '书源管理' },
    { id: 'jobs', label: '采购单' },
    { id: 'temp', label: '临时缓存' },
    { id: 'replace', label: '内容净化' },
  ];

  const LOADERS = {
    discover: () => import('./Discover.svelte'),
    sources: () => import('./Sources.svelte'),
    jobs: () => import('./admin/PurchaseOrders.svelte'),
    temp: () => import('./admin/TempCache.svelte'),
    replace: () => import('./ReplaceRules.svelte'),
  };

  let comps = {};
  let pending = {};
  let errs = {};

  let stats = null;
  let statsErr = '';
  let statsLoading = false;
  let lastImport = null;

  $: tab = TABS.some((t) => t.id === $route.query.tab) ? $route.query.tab : 'local';
  $: sub = ONLINE_TABS.some((t) => t.id === $route.query.sub) ? $route.query.sub : 'discover';
  $: if (isAdmin && tab === 'online') ensure(sub);
  // 旧链接 /acquire?tab=collection 与已删除的总览页统一落到新结构。
  $: if ($route.query.tab === 'collection') {
    navigate(buildPath('/acquire', { tab: 'online', sub: 'temp' }), { replace: true });
  } else if ($route.query.tab === 'overview') {
    navigate('/acquire', { replace: true });
  }

  onMount(() => {
    if (isAdmin) loadStats();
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
    const query = { tab: id === 'local' ? undefined : id };
    if (id === 'online') query.sub = sub === 'discover' ? undefined : sub;
    navigate(buildPath('/acquire', query));
  }

  function setSub(id) {
    navigate(buildPath('/acquire', { tab: 'online', sub: id === 'discover' ? undefined : id }));
  }

  async function loadStats() {
    statsLoading = true;
    statsErr = '';
    try {
      stats = await api.libraryStats();
    } catch (e) {
      statsErr = e.message;
    } finally {
      statsLoading = false;
    }
  }

  function onImported(e) {
    lastImport = { ...(e.detail?.book || {}), errs: e.detail?.errs || 0 };
    loadStats();
  }

  function goLibrary() {
    const q = lastImport && lastImport.title ? { q: lastImport.title } : {};
    navigate(buildPath('/library', q));
  }

  function fmtBytes(n) {
    const v = Number(n) || 0;
    if (v >= 1024 * 1024 * 1024) return (v / (1024 * 1024 * 1024)).toFixed(2) + ' GB';
    if (v >= 1024 * 1024) return (v / (1024 * 1024)).toFixed(1) + ' MB';
    if (v >= 1024) return (v / 1024).toFixed(1) + ' KB';
    return v + ' B';
  }
</script>

<PageHead backTo="/library" backLabel="图书馆" title="采购">
  <svelte:fragment slot="actions">
    {#if tab === 'local'}
      <button class="ghost" on:click={loadStats} disabled={statsLoading}>{statsLoading ? '读取中…' : '刷新'}</button>
    {/if}
  </svelte:fragment>
</PageHead>

{#if !isAdmin}
  <div class="card">
    <p class="err">采购、书源与临时缓存管理需要管理员权限。</p>
    <BackLink to="/library" label="图书馆" />
  </div>
{:else}
<div class="page-stack">
  <div class="tabs">
    {#each TABS as t (t.id)}
      <button class:on={tab === t.id} on:click={() => setTab(t.id)}>{t.label}</button>
    {/each}
  </div>

  {#if tab === 'local'}
    <LocalImport on:imported={onImported} />
    <div class="steps">
      <div class="card step">
        <span class="step-num">1</span>
        <b>上传解析</b>
        <span class="muted tiny-note">选择 EPUB 或 CBZ，服务端解压并读取元数据、目录与图片。</span>
      </div>
      <div class="card step">
        <span class="step-num">2</span>
        <b>查重确认</b>
        <span class="muted tiny-note">按文件、正文与书名作者查重；覆盖或新增都由你确认后才写入。</span>
      </div>
      <div class="card step">
        <span class="step-num">3</span>
        <b>写入馆藏</b>
        <span class="muted tiny-note">永久保存一份内容，书架、进度与阅读器立即可以打开。</span>
      </div>
    </div>
    {#if lastImport}
      <div class="card after-import">
        <div>
          <b>《{lastImport.title || '未命名'}》已写入馆藏</b>
          <p class="muted tiny-note">
            {#if lastImport.errs}体检发现 {lastImport.errs} 个错误，可在图书馆首页用管理员「编辑」运行 Check book。{:else}可以继续导入下一本，或去图书馆首页查看这本书。{/if}
          </p>
        </div>
        <button class="ghost" on:click={goLibrary}>去图书馆查看</button>
      </div>
    {/if}

    {#if statsErr}<p class="err">{statsErr}</p>{/if}
    <div class="stat-grid">
      <div class="card stat-card">
        <span class="stat-label">永久馆藏</span>
        <span class="stat-num">{stats ? `${stats.collection.books} 本` : '—'}</span>
        <span class="stat-note">{stats ? `${stats.collection.chapters} 章 · ${fmtBytes(stats.collection.bytes)}` : ''}</span>
      </div>
      <div class="card stat-card">
        <span class="stat-label">临时缓存</span>
        <span class="stat-num">{stats ? `${stats.temp.books} 本` : '—'}</span>
        <span class="stat-note">{stats ? `${fmtBytes(stats.temp.bytes)} · ${stats.temp.ttl_days} 天回收` : ''}</span>
      </div>
      <div class="card stat-card">
        <span class="stat-label">磁盘剩余</span>
        <span class="stat-num">{stats && stats.disk.free_mb != null ? fmtBytes(stats.disk.free_bytes) : '未知'}</span>
        <span class="stat-note">{stats ? `安全阀 ${stats.disk.floor_mb} MB` : ''}</span>
      </div>
      <div class="card stat-card">
        <span class="stat-label">搜索任务</span>
        <span class="stat-num">{$searchJobs.active} 个运行中</span>
        <span class="stat-note">共 {$searchJobs.jobs.length} 条记录</span>
      </div>
    </div>

    {#if stats && stats.disk.download_paused}
      <div class="warn-box">
        <div class="warn-title">后台整本下载已暂停</div>
        <div class="warn-item">磁盘剩余空间低于安全阀（{stats.disk.floor_mb} MB）。阅读与临时缓存不受影响，空间恢复后采购单会自动继续。</div>
      </div>
    {/if}

    <div class="card acquire-note">
      <b>入馆规则</b>
      <p class="muted tiny-note">永久入馆只允许管理员操作。在线搜索时可以直接点「入馆」并排队下载整本；此前打开过的书会先落在临时缓存，也可以在「在线书源 → 临时缓存」里补入馆。本地 EPUB / CBZ 直接进入永久馆藏。</p>
    </div>
  {:else if tab === 'online'}
    <div class="subtabs">
      {#each ONLINE_TABS as t (t.id)}
        <button class:on={sub === t.id} on:click={() => setSub(t.id)}>
          {t.label}{#if t.id === 'discover' && $searchJobs.active > 0}<span class="tab-badge">{$searchJobs.active}</span>{/if}
        </button>
      {/each}
    </div>
    {#if comps[sub]}
      <svelte:component
        this={comps[sub]}
        {role}
        on:open={(e) => dispatch('open', e.detail)}
        on:read={(e) => dispatch('read', e.detail)}
        on:saved={loadStats}
      />
    {:else if errs[sub]}
      <div class="card">
        <p class="err">{errs[sub]}</p>
        <button class="ghost" on:click={() => { comps = { ...comps }; ensure(sub); }}>重试</button>
      </div>
    {:else}
      <p class="loading">正在加载…</p>
    {/if}
  {/if}
</div>
{/if}

<style>
  .tab-badge {
    display: inline-block;
    min-width: 16px;
    margin-left: 4px;
    padding: 0 5px;
    border-radius: 999px;
    background: var(--accent);
    color: var(--on-accent, #fff);
    font-size: 11px;
    line-height: 16px;
    text-align: center;
  }
  .subtabs button.on .tab-badge { background: #fff; color: var(--accent); }
  .acquire-note { padding: 14px 16px; }
  .acquire-note .tiny-note { margin: 4px 0 0; line-height: 1.6; }
  .steps {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 12px;
  }
  .step { display: grid; gap: 4px; padding: 14px 16px; }
  .step-num {
    width: 22px;
    height: 22px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: 1px solid var(--accent);
    border-radius: 999px;
    color: var(--accent);
    font-size: 12px;
    font-weight: 700;
  }
  .step .tiny-note { margin: 0; line-height: 1.55; }
  .after-import {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 14px 16px;
  }
  .after-import .tiny-note { margin: 4px 0 0; }
  @media (max-width: 560px) {
    .after-import { flex-direction: column; align-items: stretch; }
  }
</style>
