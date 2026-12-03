<script>
  import { onMount, onDestroy } from 'svelte';
  import { api, getRole } from '../../lib/api.js';
  import { describeFailure } from '../../lib/apiErrors.js';
  import { confirmDialog } from '../../lib/dialog.js';

  // 临时缓存 = 在线阅读时落下的正文/图片，按 TTL 回收。
  // 永久馆藏的编辑与移出已经回到图书馆首页，这里只保留临时层所需操作。
  const isAdmin = getRole() === 'admin';

  const SORTS = [
    { id: 'title', label: '书名' },
    { id: 'author', label: '作者' },
  ];

  let sort = 'title';
  let q = '';
  let items = [];
  let nextCursor = null;
  let loading = false;
  let loadingMore = false;
  let error = '';
  let notice = '';
  let busyUrl = '';
  let estimatingUrl = '';
  let armedUrl = '';
  let armedTimer = null;
  let clearAllArmed = false;
  let clearAllTimer = null;

  onMount(() => {
    reload();
  });

  onDestroy(() => {
    clearTimeout(armedTimer);
    clearTimeout(clearAllTimer);
  });

  function fmtBytes(n) {
    const v = Number(n) || 0;
    if (v >= 1024 * 1024 * 1024) return (v / (1024 * 1024 * 1024)).toFixed(2) + ' GB';
    if (v >= 1024 * 1024) return (v / (1024 * 1024)).toFixed(1) + ' MB';
    if (v >= 1024) return (v / 1024).toFixed(1) + ' KB';
    return v + ' B';
  }

  function fmtDate(ts) {
    const n = Number(ts) || 0;
    if (!n) return '—';
    const d = new Date(n);
    const p = (x) => String(x).padStart(2, '0');
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
  }

  function isComic(b) {
    if (Number(b.book_source_type) === 2) return true;
    const kind = String(b.kind || '').toLowerCase();
    return kind === 'comic' || kind === 'manga' || kind === '漫画';
  }

  function isLocal(b) {
    return b.origin_name === '本地导入';
  }

  function sourceLabel(b) {
    if (isLocal(b)) return isComic(b) ? '本地 CBZ' : '本地 EPUB';
    if (b.origin_name) return b.origin_name;
    if (b.origin) return '在线书源';
    if (b.tier === 'collection') return '本地';
    return '未知来源';
  }

  function progressLabel(b) {
    if (b.download_percent == null) return '下载进度未知';
    return b.download_percent >= 100 ? '已下载完整' : `下载 ${b.download_percent}%`;
  }

  function fmtSpace(v) {
    return v == null ? '未知' : fmtBytes(v);
  }

  async function reload() {
    items = [];
    nextCursor = null;
    await loadPage(true);
  }

  async function loadPage(reset) {
    if (reset) {
      loading = true;
      error = '';
      notice = '';
    } else {
      loadingMore = true;
    }
    try {
      const res = await api.libraryBooks({
        tier: 'temp',
        sort,
        q,
        cursor: reset ? '' : nextCursor || '',
        limit: 50,
      });
      const page = res.items || [];
      items = reset ? page : items.concat(page);
      nextCursor = res.next_cursor || null;
    } catch (e) {
      error = describeFailure(e, reset ? '读取临时缓存' : '加载更多');
    } finally {
      loading = false;
      loadingMore = false;
    }
  }

  function setSort(s) {
    if (sort === s) return;
    sort = s;
    reload();
  }

  function search() {
    reload();
  }

  function disarm() {
    armedUrl = '';
    clearTimeout(armedTimer);
  }

  // 入馆：漫画先抽样预估体积（只提示，不硬拦），小说直接转永久馆藏并排队整本下载。
  async function collect(b) {
    if (!isAdmin) return;
    error = '';
    notice = '';
    disarm();
    if (isComic(b)) {
      estimatingUrl = b.book_url;
      try {
        const est = await api.libraryComicEstimate(b.book_url, b.origin || '');
        if (est.comic !== false) {
          const low = fmtSpace(est.estimated_low_bytes ?? est.estimated_bytes);
          const high = fmtSpace(est.estimated_high_bytes ?? est.estimated_bytes);
          const free = fmtSpace(est.disk_free_bytes);
          const enough = est.enough_space === false ? '\n空间可能不足，建议先清理。' : '';
          const body = low === '未知'
            ? '无法取得足够样本，体积只能按实际下载计算。'
            : `预计占 ${low}～${high}，当前剩余 ${free}。`;
          if (
            !(await confirmDialog({
              title: '入馆',
              message: `${body}${enough}\n\n抽样估算，以实际下载为准。确定入馆吗？`,
              confirmText: '入馆',
            }))
          ) {
            return;
          }
        }
      } catch (e) {
        if (
          !(await confirmDialog({
            title: '入馆',
            message: `体积预检失败：${describeFailure(e, '体积预估')}\n仍要入馆吗？`,
            confirmText: '仍然入馆',
            danger: true,
          }))
        ) {
          return;
        }
      } finally {
        estimatingUrl = '';
      }
    }
    let allowDuplicate = false;
    try {
      const check = await api.libraryCollectCheck(b.book_url, {
        name: b.name,
        author: b.author,
      });
      const duplicates = (check && check.duplicates) || [];
      if (duplicates.length) {
        const ok = await confirmDialog({
          title: '疑似已入馆',
          message: `馆藏里已经有《${b.name || b.book_url}》的同名同作者版本。仍然入馆会多保留一个来源。`,
          details: duplicates.map((item) => ({
            label: item.name || item.book_url,
            meta: `${item.author || '未知作者'} · ${item.tier === 'temp' ? '临时缓存' : '馆藏'}`,
          })),
          confirmText: '仍然入馆',
          cancelText: '取消',
        });
        if (!ok) return;
        allowDuplicate = true;
      }
    } catch {
      // 查重是提示性能力：失败不阻塞入馆，服务端 collect 仍有兜底校验。
    }
    busyUrl = b.book_url;
    try {
      const res = await api.libraryCollect(b.book_url, b.origin || '', {
        allowDuplicate,
      });
      notice = res.queued
        ? '已入馆，后台整本下载已排队'
        : '已入馆；这本书缺少书源记录，未能排队下载，可在书架打开一次后再入馆';
      await reload();
    } catch (e) {
      error = describeFailure(e, '入馆');
    } finally {
      busyUrl = '';
    }
  }

  async function removeBook(b) {
    if (!isAdmin) return;
    if (armedUrl !== b.book_url) {
      armedUrl = b.book_url;
      clearTimeout(armedTimer);
      armedTimer = setTimeout(() => (armedUrl = ''), 4000);
      return;
    }
    disarm();
    busyUrl = b.book_url;
    error = '';
    notice = '';
    try {
      const res = await api.libraryDelete(b.book_url);
      notice = `已删除：${res.deleted_chapters} 章目录 / ${res.deleted_contents} 章正文，释放 ${fmtBytes(res.bytes_freed)}`;
      await reload();
    } catch (e) {
      error = describeFailure(e, '删除临时缓存');
    } finally {
      busyUrl = '';
    }
  }

  async function cleanTemp() {
    if (!isAdmin) return;
    busyUrl = '*';
    error = '';
    notice = '';
    try {
      const res = await api.libraryCleanTemp();
      notice = res.books
        ? `已回收 ${res.books} 本过期临时缓存（${res.contents} 章），释放 ${fmtBytes(res.bytes_freed)}`
        : '没有过期的临时缓存';
      await reload();
    } catch (e) {
      error = describeFailure(e, '回收临时缓存');
    } finally {
      busyUrl = '';
    }
  }

  // 清空全部临时缓存：两步确认，只删 tier='temp'，馆藏不受影响。
  function armClearAll() {
    if (!isAdmin) return;
    if (!clearAllArmed) {
      clearAllArmed = true;
      clearTimeout(clearAllTimer);
      clearAllTimer = setTimeout(() => (clearAllArmed = false), 4000);
      return;
    }
    clearTimeout(clearAllTimer);
    clearAllArmed = false;
    clearAllTemp();
  }

  async function clearAllTemp() {
    busyUrl = '*';
    error = '';
    notice = '';
    try {
      const res = await api.cacheClear('');
      notice = `已清空全部临时缓存：删除 ${res.deleted} 章，释放 ${fmtBytes(res.bytes_freed)}；馆藏不受影响`;
      await reload();
    } catch (e) {
      error = describeFailure(e, '清空临时缓存');
    } finally {
      busyUrl = '';
    }
  }
</script>

<div class="page-stack">
  <div class="toolbar">
    <input class="grow" placeholder="搜索书名、作者、系列、标签" bind:value={q} on:keydown={(e) => e.key === 'Enter' && search()} />
    <select value={sort} on:change={(e) => setSort(e.currentTarget.value)} aria-label="排序">
      {#each SORTS as s (s.id)}
        <option value={s.id}>{s.label}</option>
      {/each}
    </select>
    <button class="ghost" on:click={search} disabled={loading}>搜索</button>
    {#if isAdmin}
      <button class="ghost" on:click={cleanTemp} disabled={busyUrl === '*'}>回收过期临时缓存</button>
      <button class="ghost" on:click={armClearAll} disabled={busyUrl === '*'}>
        {clearAllArmed ? '再次点击确认清空' : '清空全部临时缓存'}
      </button>
    {/if}
  </div>

  {#if !isAdmin}
    <div class="warn-box readonly">
      <div class="warn-title">只读模式：入馆与清理需要管理员</div>
      <div class="warn-item">你可以浏览临时缓存与占用；入馆、删除整本与回收缓存仅管理员可操作。</div>
    </div>
  {/if}

  {#if error}<p class="err">{error}</p>{/if}
  {#if notice}<p class="ok-line">{notice}</p>{/if}

  {#if loading && items.length === 0}
    <p class="loading">加载中…</p>
  {:else if items.length === 0}
    <div class="empty">
      还没有临时缓存。在线阅读或搜索打开一本书后，内容会先缓存在这里；也可以直接点「入馆」转为永久馆藏。
    </div>
  {:else}
    <div class="lib-list">
      {#each items as b (b.book_url)}
        <div class="card lib-book">
          <div class="lib-book-main">
            <div class="lib-book-head">
              <b class="lib-book-name">{b.name || '未命名书籍'}</b>
              <span class="badge src-badge">{sourceLabel(b)}</span>
              {#if b.download_percent != null}
                <span class="badge" class:ok={b.download_percent >= 100}>{progressLabel(b)}</span>
              {/if}
            </div>
            {#if !b.name || b.name === '未命名书籍'}
              <div class="muted tiny-note lib-book-url">{b.book_url}</div>
            {/if}
            <div class="muted tiny-note">
              {b.author || '佚名'}{#if b.series_name} · {b.series_name}{#if b.series_index != null} #{b.series_index}{/if}{/if} · 已缓存 {b.cached_chapters} / {b.total_chapter_num || '?'} 章 · 正文 {fmtBytes(b.content_bytes)}{#if b.image_bytes} · 图片 {fmtBytes(b.image_bytes)}{/if}
              · 最近访问 {fmtDate(b.last_accessed_at)}
            </div>
            {#if b.download_percent != null}
              <div class="lib-meter" aria-hidden="true"><div style={`width:${b.download_percent}%`}></div></div>
            {/if}
          </div>
          {#if isAdmin}
            <div class="lib-book-actions">
              <button on:click={() => collect(b)} disabled={!!busyUrl || estimatingUrl === b.book_url}>{estimatingUrl === b.book_url ? '预估体积…' : '入馆'}</button>
              <button class="ghost" on:click={() => removeBook(b)} disabled={!!busyUrl}>
                {armedUrl === b.book_url ? '再次点击确认删除' : '删除'}
              </button>
            </div>
          {/if}
        </div>
      {/each}
    </div>
    {#if nextCursor}
      <div class="lib-more">
        <button class="ghost" on:click={() => loadPage(false)} disabled={loadingMore}>
          {loadingMore ? '加载中…' : '加载更多'}
        </button>
      </div>
    {/if}
  {/if}
</div>

<style>
  .src-badge { font-weight: 600; }
  .badge.ok { border-color: var(--accent); color: var(--accent); }
  .lib-list { display: grid; gap: 10px; }
  .lib-book {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 12px 14px;
    margin: 0;
  }
  .lib-book-main { flex: 1; min-width: 0; display: grid; gap: 4px; }
  .lib-book-head { display: flex; align-items: baseline; gap: 8px; flex-wrap: wrap; min-width: 0; }
  .lib-book-name { overflow-wrap: anywhere; }
  .lib-book-url { overflow-wrap: anywhere; }
  .lib-book-actions { display: flex; gap: 8px; flex-wrap: wrap; justify-content: flex-end; }
  .lib-meter { height: 6px; border: 1px solid var(--border); background: transparent; }
  .lib-meter div { height: 100%; background: var(--accent); }
  .lib-more { display: flex; justify-content: center; }
  @media (max-width: 560px) {
    .lib-book { flex-direction: column; }
    .lib-book-actions { justify-content: flex-start; }
  }
</style>
