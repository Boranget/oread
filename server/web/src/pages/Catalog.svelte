<script>
  import { createEventDispatcher, onMount } from 'svelte';
  import { api } from '../lib/api.js';
  import { route, navigate, href, buildPath } from '../lib/router.js';
  import BookCard from '../lib/BookCard.svelte';
  import BookCover from '../lib/BookCover.svelte';
  import BookEditor from '../lib/BookEditor.svelte';
  import PageHead from '../lib/PageHead.svelte';
  import { confirmDialog, alertDialog } from '../lib/dialog.js';

  const dispatch = createEventDispatcher();
  let openingUrl = '';
  // 图书馆的阅读按钮兼作「借阅」：不在书架时先加入书架，再直接打开阅读器。
  async function dispatchRead(book) {
    if (openingUrl) return;
    if (!isShelf && !isReadonly && !book.on_shelf) {
      openingUrl = book.book_url;
      try {
        await api.addToShelf({
          book_id: book.book_url,
          source_id: book.origin || '',
          name: book.name,
          author: book.author,
          cover: book.cover_url,
        });
        if (data) {
          data = {
            ...data,
            items: (data.items || []).map((b) =>
              b.book_url === book.book_url ? { ...b, on_shelf: true } : b
            ),
          };
        }
      } catch (e) {
        openingUrl = '';
        await alertDialog({
          title: '加入书架失败',
          message: e.message || String(e),
        });
        return;
      }
      openingUrl = '';
    }
    dispatch('read', book);
  }

  // library = 全部馆藏（找书/借阅）；shelf = 我的书架（已借阅的书 + 个人阅读状态）
  export let mode = 'library';
  export let role = 'user';
  $: isShelf = mode === 'shelf';
  $: isAdmin = role === 'admin';
  $: isReadonly = role === 'readonly';
  $: basePath = isShelf ? '/shelf' : '/library';

  const STATUS_TABS = [
    { id: 'all', label: '全部' },
    { id: 'none', label: '未读' },
    { id: 'reading', label: '在读' },
    { id: 'finished', label: '已读' },
  ];
  const SORTS = [
    { id: 'recent', label: '最近阅读' },
    { id: 'added', label: '最近加入' },
    { id: 'title', label: '书名' },
    { id: 'author', label: '作者' },
    { id: 'series', label: '系列' },
    { id: 'progress', label: '进度' },
  ];
  const DIMS = [
    { key: 'author', label: '作者' },
    { key: 'series', label: '系列' },
    { key: 'tag', label: '标签' },
    { key: 'publisher', label: '出版社' },
    { key: 'language', label: '语言' },
  ];
  const PAGE_SIZE = 24;
  // want 只作为历史数据保留；UI 统一按「未读」展示。
  const STATUS_LABEL = { want: '未读', reading: '在读', finished: '已读' };

  let data = null;
  let loading = true;
  let error = '';
  let qInput = '';

  // 多选只作用于当前页，避免跨页选中后批量接口打到不在列表里的书。
  let selectMode = false;
  let selected = [];
  let batchBusy = '';
  let batchMsg = '';
  let batchErr = '';
  let batchFailures = [];

  let view = 'grid';
  // 管理视图：图书馆首页直接提供编辑与移出馆藏（仅永久馆藏列表）。
  let editingUrl = '';
  let actionBusy = '';
  let actionMsg = '';
  let actionErr = '';
  $: canAdminBooks = isAdmin && !isShelf;

  onMount(() => {
    try {
      const v = localStorage.getItem('oread_catalog_view');
      if (v === 'grid' || v === 'list') view = v;
    } catch {
      /* ignore */
    }
  });

  $: query = $route.query;
  // 个人阅读状态只在书架页生效；图书馆只负责全局馆藏。
  $: status = isShelf ? query.status || 'all' : 'all';
  $: page = Math.max(1, Number(query.page) || 1);
  $: sort = query.sort || 'recent';
  $: q = query.q || '';
  $: shelfOnly = isShelf;
  $: dims = DIMS.map((d) => ({ ...d, value: query[d.key] || '' })).filter((d) => d.value);
  $: qInput = q;

  $: queryKey = JSON.stringify({
    mode,
    status,
    page,
    sort,
    q,
    author: query.author || '',
    series: query.series || '',
    tag: query.tag || '',
    publisher: query.publisher || '',
    language: query.language || '',
  });
  let lastQueryKey = '';
  $: if (queryKey !== lastQueryKey) {
    lastQueryKey = queryKey;
    selected = [];
    selectMode = false;
    batchMsg = '';
    batchErr = '';
    batchFailures = [];
    load();
  }

  $: items = (data && data.items) || [];
  $: total = Number(data && data.total) || 0;
  $: pages = Number(data && data.pages) || 0;
  $: selectedBooks = items.filter((b) => selected.includes(b.book_url));
  $: selectedOnShelf = selectedBooks.filter((b) => b.on_shelf);
  $: selectedOffShelf = selectedBooks.filter((b) => !b.on_shelf);

  async function load() {
    loading = true;
    error = '';
    try {
      data = await api.libraryCatalog({
        status,
        author: query.author,
        series: query.series,
        tag: query.tag,
        publisher: query.publisher,
        language: query.language,
        q,
        sort,
        page,
        limit: PAGE_SIZE,
        shelf: shelfOnly ? '1' : '',
      });
    } catch (e) {
      error = e.message;
      data = null;
    } finally {
      loading = false;
    }
  }

  function apply(patch, { resetPage = true } = {}) {
    const next = { ...$route.query, ...patch };
    if (resetPage) delete next.page;
    navigate(buildPath(basePath, next));
  }

  function submitSearch(e) {
    if (e) e.preventDefault();
    apply({ q: qInput.trim() });
  }

  function setStatus(id) {
    apply({ status: id === 'all' ? undefined : id });
  }

  function setSort(value) {
    apply({ sort: value === 'recent' ? undefined : value });
  }

  function clearDim(key) {
    apply({ [key]: undefined });
  }

  function clearAll() {
    navigate(basePath);
  }

  function goPage(p) {
    if (p < 1 || (pages && p > pages) || p === page) return;
    const next = { ...$route.query, page: p === 1 ? undefined : p };
    navigate(buildPath(basePath, next));
  }

  function toggleView() {
    view = view === 'grid' ? 'list' : 'grid';
    try {
      localStorage.setItem('oread_catalog_view', view);
    } catch {
      /* ignore */
    }
  }

  function toggleSelectMode() {
    selectMode = !selectMode;
    if (!selectMode) clearSelection();
  }

  function clearSelection() {
    selected = [];
    batchMsg = '';
    batchErr = '';
    batchFailures = [];
  }

  function onSelect(e) {
    const { book, checked } = e.detail;
    const url = book.book_url;
    selected = checked ? [...new Set([...selected, url])] : selected.filter((x) => x !== url);
  }

  // 单本借阅 / 归还：借阅 = 加入当前账号书架，归还 = 移出书架（保留馆藏与阅读记录）
  function selectPage() {
    selected = items.map((b) => b.book_url);
  }

  function failureLines(results) {
    return (results || [])
      .filter((r) => !r.ok)
      .map((r) => {
        const book = items.find((b) => b.book_url === r.book_id);
        return `${book ? book.name || book.book_url : r.book_id}：${r.error || '失败'}`;
      });
  }

  function applyBatchResult(label, r) {
    const ok = Number(r && r.updated) || 0;
    const fail = Number(r && r.failed) || 0;
    batchMsg = `${label}：成功 ${ok} 本` + (fail ? `，失败 ${fail} 本` : '');
    batchFailures = failureLines(r && r.results).slice(0, 20);
  }

  async function batchStatus(value) {
    if (!selected.length) return;
    batchBusy = 'status';
    batchMsg = '';
    batchErr = '';
    batchFailures = [];
    try {
      const r = await api.setReadingStatus(selected, value);
      batchMsg = value ? `已标记 ${r.updated} 本` : `已清除 ${r.updated} 本的状态`;
      await load();
    } catch (e) {
      batchErr = `批量设置状态失败：${e.message}`;
    } finally {
      batchBusy = '';
    }
  }

  async function batchAddShelf() {
    const targets = selectedOffShelf;
    if (!targets.length) return;
    batchBusy = 'shelf';
    batchMsg = '';
    batchErr = '';
    batchFailures = [];
    const failures = [];
    let ok = 0;
    for (const b of targets) {
      try {
        await api.addToShelf({
          book_id: b.book_url,
          source_id: b.origin || '',
          name: b.name,
          author: b.author,
          cover: b.cover_url,
        });
        ok += 1;
      } catch (e) {
        failures.push(`${b.name || b.book_url}：${e.message}`);
      }
    }
    batchMsg = `借阅：成功 ${ok} 本` + (failures.length ? `，失败 ${failures.length} 本` : '');
    batchFailures = failures.slice(0, 20);
    batchBusy = '';
    await load();
  }

  async function batchRemove() {
    const targets = selectedOnShelf;
    if (!targets.length) return;
    if (
      !(await confirmDialog({
        title: '归还',
        message: `从书架归还选中的 ${targets.length} 本书？\n不会删除阅读记录与正文缓存；馆藏内容不受影响。`,
        confirmText: '归还',
        danger: true,
      }))
    ) {
      return;
    }
    batchBusy = 'remove';
    batchMsg = '';
    batchErr = '';
    batchFailures = [];
    try {
      const r = await api.shelfBatch(targets.map((b) => b.book_url));
      applyBatchResult(`归还 ${targets.length} 本`, r);
      await load();
    } catch (e) {
      batchErr = `批量归还失败：${e.message}`;
    } finally {
      batchBusy = '';
    }
  }

  async function releaseBook(book) {
    if (!canAdminBooks) return;
    const title = book.name || book.book_url;
    if (
      !(await confirmDialog({
        title: '移出馆藏',
        message: `把《${title}》移出馆藏？\n\n内容会降级为临时缓存，按 TTL 回收或手动删除；书架上的阅读进度不受影响。`,
        confirmText: '移出馆藏',
        danger: true,
      }))
    ) {
      return;
    }
    actionBusy = book.book_url;
    actionMsg = '';
    actionErr = '';
    try {
      await api.libraryRelease(book.book_url);
      actionMsg = `《${title}》已移出馆藏，转为临时缓存`;
      await load();
    } catch (e) {
      actionErr = `移出馆藏失败：${e.message}`;
    } finally {
      actionBusy = '';
    }
  }
</script>

<PageHead
  title={isShelf ? '我的书架' : '图书馆'}
  meta={data ? (isShelf ? `${total} 本在书架` : `${total} 本`) : ''}
>
  <svelte:fragment slot="actions">
    {#if !isShelf}
      <a class="ghost-link" href={href('/browse')}>浏览维度</a>
      {#if isAdmin}
        <a class="ghost-link" href={href('/acquire')}>采购</a>
      {/if}
    {/if}
    {#if !isReadonly}
      <button class="ghost" on:click={toggleSelectMode}>{selectMode ? '退出多选' : '多选'}</button>
    {/if}
    <button class="ghost" on:click={load} disabled={loading}>{loading ? '读取中…' : '刷新'}</button>
  </svelte:fragment>
</PageHead>

<div class="page-stack">
{#if isShelf}
  <div class="tabs">
    {#each STATUS_TABS as t (t.id)}
      <button class:on={status === t.id} on:click={() => setStatus(t.id)}>{t.label}</button>
    {/each}
  </div>
  {#if isReadonly}
    <p class="muted readonly-hint">只读账号：书架由管理员分配，不能自行借阅或归还。</p>
  {/if}
{/if}

<div class="toolbar">
  <form class="search-form" on:submit={submitSearch}>
    <input
      bind:value={qInput}
      placeholder={isShelf ? '搜索我的书架' : '搜索书名、作者、系列、标签'}
      aria-label={isShelf ? '搜索书架' : '搜索馆藏'}
    />
  </form>
  <select value={sort} on:change={(e) => setSort(e.currentTarget.value)} aria-label="排序">
    {#each SORTS as s (s.id)}
      <option value={s.id}>{s.label}</option>
    {/each}
  </select>
  <button class="ghost view-toggle" on:click={toggleView}>{view === 'grid' ? '列表' : '网格'}</button>
</div>

{#if dims.length || q}
  <div class="active-filters">
    {#if q}
      <button class="chip on" on:click={() => apply({ q: undefined })}>搜索：{q}<span class="x">×</span></button>
    {/if}
    {#each dims as d (d.key)}
      <button class="chip on" on:click={() => clearDim(d.key)}>{d.label}：{d.value}<span class="x">×</span></button>
    {/each}
    <button class="ghost mini" on:click={clearAll}>清除全部</button>
  </div>
{/if}

{#if selectMode}
  <div class="batch-bar">
    <div class="batch-line">
      <strong>已选 {selected.length} 本</strong>
      <span class="muted">（本页 {items.length} 本）</span>
      <button class="ghost mini" on:click={selectPage} disabled={!items.length}>全选本页</button>
      <button class="ghost mini" on:click={clearSelection} disabled={!selected.length}>清空</button>
    </div>
    {#if isShelf}
      <div class="batch-line">
        <span class="muted">状态</span>
        <button class="ghost mini" on:click={() => batchStatus('reading')} disabled={!selected.length || !!batchBusy}>在读</button>
        <button class="ghost mini" on:click={() => batchStatus('finished')} disabled={!selected.length || !!batchBusy}>已读</button>
        <button class="ghost mini" on:click={() => batchStatus('')} disabled={!selected.length || !!batchBusy}>清除状态</button>
      </div>
    {/if}
    {#if !isReadonly}
      <div class="batch-line">
        {#if isShelf}
          <button class="danger mini" on:click={batchRemove} disabled={!selectedOnShelf.length || !!batchBusy}>归还选中</button>
        {:else}
          <button class="ghost mini" on:click={batchAddShelf} disabled={!selectedOffShelf.length || !!batchBusy}>借阅选中</button>
        {/if}
      </div>
    {/if}
  </div>
{/if}

{#if batchMsg}<p class="ok-line">{batchMsg}</p>{/if}
{#if batchErr}<p class="err">{batchErr}</p>{/if}
{#if actionMsg}<p class="ok-line">{actionMsg}</p>{/if}
{#if actionErr}<p class="err">{actionErr}</p>{/if}
{#if batchFailures.length}
  <ul class="fail-list">
    {#each batchFailures as line}<li>{line}</li>{/each}
  </ul>
{/if}

{#if error}
  <div class="card">
    <p class="err">{error}</p>
    <button class="ghost" on:click={load}>重试</button>
  </div>
{:else if loading && !data}
  <p class="loading">加载中…</p>
{:else if !items.length}
  <div class="card empty-card">
    {#if isReadonly && isShelf}
      <b>书架还是空的</b>
      <p class="muted">只读账号的书籍由管理员分配；分配后会出现在这里。</p>
    {:else if q || dims.length || status !== 'all' || shelfOnly}
      <b>没有符合条件的书</b>
      <p class="muted">换个筛选条件，或清除全部筛选后再看。</p>
      <button class="ghost" on:click={clearAll}>清除筛选</button>
    {:else}
      <b>馆藏还是空的</b>
      <p class="muted">馆藏是所有人共享的内容层。管理员导入 EPUB 后，这里会出现全部书籍。</p>
      {#if isAdmin}
        <a class="btn-link" href={href('/acquire?tab=local')}>去导入</a>
      {:else}
        <p class="muted">请联系管理员导入书籍。</p>
      {/if}
    {/if}
  </div>
{:else if view === 'grid'}
  <div class="grid auto">
    {#each items as book (book.book_url)}
      <BookCard
        {book}
        selectable={selectMode}
        selected={selected.includes(book.book_url)}
        adminActions={canAdminBooks}
        readonly={isReadonly}
        on:select={onSelect}
        on:read={(e) => dispatchRead(e.detail)}
        on:edit={(e) => (editingUrl = e.detail.book_url)}
        on:release={(e) => releaseBook(e.detail)}
      />
    {/each}
  </div>
{:else}
  <div class="list">
    {#each items as book (book.book_url)}
      {@const pct = Math.max(0, Math.min(100, Number(book.reading_progress) || 0))}
      <div class="card list-row">
        {#if selectMode}
          <input
            type="checkbox"
            class="pick"
            checked={selected.includes(book.book_url)}
            on:change={(e) => onSelect({ detail: { book, checked: e.currentTarget.checked } })}
            aria-label="选择《{book.name || book.book_url}》"
          />
        {/if}
        <a class="thumb" href={href(`/book?url=${encodeURIComponent(book.book_url)}`)}>
          <span class="thumb-ph">{(book.name || '?').slice(0, 2)}</span>
          <BookCover url={book.cover_url} imgClass="cover" />
        </a>
        <div class="row-main">
          <a class="row-title" href={href(`/book?url=${encodeURIComponent(book.book_url)}`)}>{book.name || book.book_url}</a>
          <div class="muted small">
            {book.author || '未知作者'}
            {#if book.series_name} · {book.series_name}{#if book.series_index != null} #{book.series_index}{/if}{/if}
            {#if book.publisher} · {book.publisher}{/if}
          </div>
          <div class="row-meta">
            {#if book.status}<span class="badge">{STATUS_LABEL[book.status] || book.status}</span>{/if}
            {#if book.on_shelf}<span class="badge">在书架</span>{/if}
            <span class="muted small">{pct > 0 ? `已读 ${pct.toFixed(0)}%` : '未开始'}</span>
          </div>
        </div>
        <div class="row-actions">
          <button class="ghost mini" on:click={() => dispatchRead(book)}>
            {book.on_shelf || isReadonly ? '阅读' : '加入书架并阅读'}
          </button>
          <a class="ghost mini link-btn" href={href(`/book?url=${encodeURIComponent(book.book_url)}`)}>详情</a>
          {#if canAdminBooks}
            <button class="ghost mini" on:click={() => (editingUrl = book.book_url)} disabled={!!actionBusy}>编辑</button>
            <button class="ghost mini" on:click={() => releaseBook(book)} disabled={!!actionBusy}>移出馆藏</button>
          {/if}
        </div>
      </div>
    {/each}
  </div>
{/if}

{#if pages > 1}
  <div class="pager">
    <button class="ghost mini" on:click={() => goPage(page - 1)} disabled={page <= 1}>上一页</button>
    <span class="muted">第 {page} / {pages} 页 · 共 {total} 本</span>
    <button class="ghost mini" on:click={() => goPage(page + 1)} disabled={page >= pages}>下一页</button>
  </div>
{/if}
</div>

{#if editingUrl}
  <BookEditor
    bookUrl={editingUrl}
    on:close={() => (editingUrl = '')}
    on:saved={() => {
      editingUrl = '';
      actionMsg = '已保存书籍信息';
      actionErr = '';
      load();
    }}
  />
{/if}

<style>
  .readonly-hint { font-size: 12px; margin: 0; }
  .search-form { flex: 2 1 220px; }
  .search-form input { width: 100%; }
  .view-toggle { flex: 0 0 auto; }
  .active-filters { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin: 0 0 12px; }
  .active-filters .chip { display: inline-flex; align-items: center; gap: 4px; }
  .active-filters .x { font-size: 15px; line-height: 1; }
  .batch-bar {
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--card);
    padding: 10px 12px;
    margin: 0 0 10px;
  }
  .batch-line { margin: 0 0 8px; line-height: 1.9; }
  .batch-line:last-child { margin-bottom: 0; }
  .batch-line > * { margin: 4px 6px 0 0; }
  .fail-list { margin: 6px 0 0; padding-left: 20px; font-size: 12px; color: var(--err, #b3392f); }
  .fail-list li { line-height: 1.5; word-break: break-word; }
  .empty-card { padding: 26px 20px; display: grid; gap: 10px; justify-items: start; }
  .empty-card p { margin: 0; max-width: 560px; line-height: 1.6; }
  .list { display: grid; gap: 10px; }
  .list-row { display: flex; align-items: center; gap: 12px; padding: 10px 12px; }
  .pick { width: auto; margin: 0; }
  .mini { padding: 6px 10px; font-size: 12px; min-height: 32px; line-height: 1; }
  .thumb {
    position: relative;
    flex: 0 0 54px;
    aspect-ratio: 3 / 4;
    border-radius: 6px;
    overflow: hidden;
    background: var(--soft-bg, #eee);
    display: block;
  }
  .thumb-ph {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--muted);
    font-size: 15px;
    font-weight: 600;
  }
  .row-main { flex: 1; min-width: 0; display: grid; gap: 3px; }
  .row-title { color: var(--fg); text-decoration: none; font-weight: 600; overflow-wrap: anywhere; }
  .row-title:hover { color: var(--accent); }
  .row-meta { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  .row-actions { display: flex; gap: 6px; flex-wrap: wrap; justify-content: flex-end; }
  .link-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-height: 32px;
    padding: 6px 10px;
    border: 1px solid var(--accent);
    color: var(--accent);
    background: transparent;
    text-decoration: none;
    border-radius: 8px;
    line-height: 1;
  }
  .link-btn:hover { background: var(--accent-weak, rgba(179, 57, 47, 0.08)); }
  .pager { margin: 0; text-align: center; }
  .pager button { margin: 0 4px; }
</style>
