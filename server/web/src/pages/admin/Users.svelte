<script>
  import { onMount } from 'svelte';
  import { api, describeFailure, getRole, getToken, parseJwt } from '../../lib/api.js';

  export let role = 'user';

  const claims = parseJwt(getToken());
  const accountId = Number(claims.sub) || 0;
  const isAdmin = (role || getRole()) === 'admin';

  const ROLES = [
    { id: 'user', label: '普通读者' },
    { id: 'readonly', label: '只读' },
    { id: 'admin', label: '管理员' },
  ];

  let users = [];
  let loading = false;
  let error = '';
  let busy = 0;

  let showCreate = false;
  let newUser = { username: '', password: '', role: 'user' };
  let createBusy = false;
  let createErr = '';

  let assignUser = null;
  let assignBooks = [];
  let assignSelected = [];
  let assignInitial = [];
  let assignQ = '';
  let assignLoading = false;
  let assignBusy = false;
  let assignErr = '';
  let assignMsg = '';
  let assignSeq = 0;

  $: enabledAdminCount = users.filter((u) => u.role === 'admin' && !u.disabled).length;

  onMount(load);

  function roleText(r) {
    return ROLES.find((x) => x.id === r)?.label || r;
  }

  async function load() {
    if (!isAdmin) return;
    loading = true;
    error = '';
    try {
      const res = await api.adminUsers();
      users = (res && res.users) || [];
    } catch (e) {
      error = describeFailure(e, '读取用户列表');
    } finally {
      loading = false;
    }
  }

  async function toggleUser(u) {
    busy = u.id;
    error = '';
    try {
      await api.adminSetUserStatus(u.id, !u.disabled);
      await load();
    } catch (e) {
      error = describeFailure(e, u.disabled ? '启用账号' : '停用账号');
    } finally {
      busy = 0;
    }
  }

  async function changeRole(u, next) {
    if (next === u.role) return;
    if (!confirm(`把「${u.username}」的角色改为「${roleText(next)}」？\n该账号需要重新登录后生效。`)) {
      await load();
      return;
    }
    busy = u.id;
    error = '';
    try {
      await api.adminSetUserRole(u.id, next);
      await load();
    } catch (e) {
      error = describeFailure(e, '修改角色');
      await load();
    } finally {
      busy = 0;
    }
  }

  function openCreate() {
    showCreate = true;
    newUser = { username: '', password: '', role: 'user' };
    createErr = '';
  }

  async function createUser() {
    createErr = '';
    const username = newUser.username.trim();
    if (!username || !newUser.password) {
      createErr = '请输入用户名和密码';
      return;
    }
    createBusy = true;
    try {
      await api.adminCreateUser({ username, password: newUser.password, role: newUser.role });
      showCreate = false;
      await load();
    } catch (e) {
      createErr = describeFailure(e, '新建用户');
    } finally {
      createBusy = false;
    }
  }

  function openAssign(u) {
    assignUser = u;
    assignBooks = [];
    assignSelected = [];
    assignInitial = [];
    assignQ = '';
    assignErr = '';
    assignMsg = '';
    loadAssign();
  }

  async function loadAssign() {
    if (!assignUser) return;
    const my = ++assignSeq;
    assignLoading = true;
    assignErr = '';
    try {
      const [books, shelf] = await Promise.all([
        api.libraryBooks({ tier: 'collection', q: assignQ.trim(), limit: 200 }),
        api.adminUserShelf(assignUser.id),
      ]);
      if (my !== assignSeq) return;
      assignBooks = (books && books.items) || [];
      assignSelected = (shelf && shelf.book_ids) || [];
      assignInitial = [...assignSelected];
    } catch (e) {
      if (my === assignSeq) assignErr = describeFailure(e, '读取馆藏与已分配书籍');
    } finally {
      if (my === assignSeq) assignLoading = false;
    }
  }

  function submitAssignSearch(e) {
    if (e) e.preventDefault();
    loadAssign();
  }

  function toggleAssign(id) {
    assignSelected = assignSelected.includes(id)
      ? assignSelected.filter((x) => x !== id)
      : [...assignSelected, id];
  }

  function isAssigned(id) {
    return assignSelected.includes(id);
  }

  async function saveAssign() {
    if (!assignUser || assignBusy) return;
    const add = assignSelected.filter((id) => !assignInitial.includes(id));
    const remove = assignInitial.filter((id) => !assignSelected.includes(id));
    if (!add.length && !remove.length) {
      assignMsg = '没有变化';
      return;
    }
    assignBusy = true;
    assignErr = '';
    assignMsg = '';
    try {
      const res = await api.adminAssignShelf(assignUser.id, add, remove);
      assignInitial = [...assignSelected];
      assignMsg = `已保存：新增 ${Number(res.added) || 0} 本，收回 ${Number(res.removed) || 0} 本`;
      if ((res.failures || []).length) {
        assignErr = res.failures.map((f) => `${f.book_id}：${f.error}`).join('；');
      }
    } catch (e) {
      assignErr = describeFailure(e, '保存分配');
    } finally {
      assignBusy = false;
    }
  }

  // 后端时间均为 UTC datetime('now') 字符串，换成本机时区展示；空值表示从未网页登录
  function fmtServerTime(s) {
    if (!s) return '从未登录';
    const d = new Date(String(s).replace(' ', 'T') + 'Z');
    if (Number.isNaN(d.getTime())) return String(s);
    const p = (n) => String(n).padStart(2, '0');
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
  }
</script>

<div class="page-head">
  <h2>用户</h2>
  <span class="page-count">{users.length} 个账号</span>
  <div class="page-actions">
    <button class="ghost" on:click={load} disabled={loading}>{loading ? '读取中…' : '刷新'}</button>
    <button on:click={openCreate}>新建用户</button>
  </div>
</div>

{#if !isAdmin}
  <div class="card"><p class="err">只有管理员可以管理用户。</p></div>
{:else}
  {#if error}<p class="err">{error}</p>{/if}
  {#if users.length}
    <div class="user-table">
      <div class="user-row user-head">
        <span>用户名</span><span>角色</span><span>状态</span><span>最后登录</span><span></span>
      </div>
      {#each users as u (u.id)}
        <div class="user-row">
          <span class="user-name">
            {u.username}{#if u.id === accountId}<span class="muted">（当前）</span>{/if}
          </span>
          <span class="user-meta user-role" data-label="角色">
            <select
              value={u.role}
              on:change={(e) => changeRole(u, e.currentTarget.value)}
              disabled={busy === u.id || u.id === accountId}
              aria-label={`${u.username} 的角色`}
            >
              {#each ROLES as r (r.id)}
                <option value={r.id}>{r.label}</option>
              {/each}
            </select>
          </span>
          <span class="user-meta user-state" class:user-off={u.disabled} data-label="状态">{u.disabled ? '已停用' : '启用中'}</span>
          <span class="user-meta user-login muted" data-label="最后登录">{fmtServerTime(u.last_login_at)}</span>
          <span class="user-op">
            <button class="ghost" on:click={() => openAssign(u)} disabled={busy === u.id}>分配书籍</button>
            <button
              class="ghost"
              on:click={() => toggleUser(u)}
              disabled={busy === u.id || u.id === accountId || (u.role === 'admin' && !u.disabled && enabledAdminCount <= 1)}
            >
              {busy === u.id ? '处理中…' : u.disabled ? '启用' : '停用'}
            </button>
          </span>
        </div>
      {/each}
    </div>
    <div class="muted field-hint">只读账号只能看书架，书籍由管理员分配；普通读者可自行借阅。停用会立即让该账号所有已登录设备失效；改角色后需要重新登录。不能停用当前账号或最后一个启用中的管理员。</div>
  {:else if !loading}
    <p class="muted field-hint">暂无用户。</p>
  {/if}
{/if}

{#if showCreate}
  <div class="modal-mask" on:click|self={() => (showCreate = false)}>
    <div class="modal create-modal" role="dialog" aria-modal="true" aria-label="新建用户">
      <div class="row" style="margin-bottom:14px">
        <b>新建用户</b>
        <div class="spacer"></div>
        <button class="ghost" on:click={() => (showCreate = false)}>关闭</button>
      </div>
      <div class="field">
        <div class="field-label">用户名</div>
        <input bind:value={newUser.username} placeholder="2–32 个字符，不含空白" autocomplete="off" />
      </div>
      <div class="field">
        <div class="field-label">初始密码</div>
        <input type="password" bind:value={newUser.password} placeholder="6–128 个字符" autocomplete="new-password" />
      </div>
      <div class="field">
        <div class="field-label">角色</div>
        <div class="seg" style="margin:0">
          {#each ROLES as r (r.id)}
            <button class:on={newUser.role === r.id} on:click={() => (newUser.role = r.id)}>{r.label}</button>
          {/each}
        </div>
        <div class="muted field-hint">
          {#if newUser.role === 'admin'}管理员可管理图书馆、用户与书源。
          {:else if newUser.role === 'readonly'}只读账号只能看书架，书籍由管理员分配，不能自行借阅。
          {:else}普通读者可浏览馆藏并自行借阅。{/if}
        </div>
      </div>
      {#if createErr}<p class="err">{createErr}</p>{/if}
      <div class="row" style="margin-top:14px">
        <div class="spacer"></div>
        <button class="ghost" on:click={() => (showCreate = false)} disabled={createBusy}>取消</button>
        <button on:click={createUser} disabled={createBusy}>{createBusy ? '创建中…' : '创建用户'}</button>
      </div>
    </div>
  </div>
{/if}

{#if assignUser}
  <div class="modal-mask" on:click|self={() => (assignUser = null)}>
    <div class="modal assign-modal" role="dialog" aria-modal="true" aria-label={`为 ${assignUser.username} 分配书籍`}>
      <div class="row" style="margin-bottom:10px">
        <b>分配书籍 · {assignUser.username}</b>
        <div class="spacer"></div>
        <button class="ghost" on:click={() => (assignUser = null)}>关闭</button>
      </div>
      <p class="muted field-hint" style="margin:0 0 10px">
        勾选即加入对方书架，取消勾选即收回；不会删除馆藏与阅读记录。最多显示 200 本，可用搜索缩小范围。
      </p>
      <form class="row" on:submit={submitAssignSearch} style="margin-bottom:10px">
        <input bind:value={assignQ} placeholder="搜索书名 / 作者" style="flex:1;min-width:0" />
        <button class="ghost" type="submit" disabled={assignLoading}>搜索</button>
      </form>
      {#if assignErr}<p class="err">{assignErr}</p>{/if}
      {#if assignMsg}<p class="ok-line">{assignMsg}</p>{/if}
      {#if assignLoading}
        <p class="loading">读取中…</p>
      {:else if !assignBooks.length}
        <p class="muted">馆藏里没有匹配的书。</p>
      {:else}
        <div class="assign-list">
          {#each assignBooks as b (b.book_url)}
            <label class="assign-row">
              <input
                type="checkbox"
                checked={isAssigned(b.book_url)}
                on:change={() => toggleAssign(b.book_url)}
              />
              <span class="assign-title">{b.name || b.book_url}</span>
              <span class="muted assign-author">{b.author || '未知作者'}</span>
            </label>
          {/each}
        </div>
      {/if}
      <div class="row" style="margin-top:14px">
        <span class="muted small">已选 {assignSelected.length} 本</span>
        <div class="spacer"></div>
        <button class="ghost" on:click={() => (assignUser = null)} disabled={assignBusy}>取消</button>
        <button on:click={saveAssign} disabled={assignBusy || assignLoading}>
          {assignBusy ? '保存中…' : '保存分配'}
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .field-hint { font-size: 11px; margin-top: 8px; line-height: 1.5; }
  .field { margin-bottom: 14px; }
  .field-label { font-size: 13px; color: var(--muted); margin-bottom: 6px; }
  .create-modal { max-width: 520px; }
  .assign-modal { max-width: 680px; }
  .assign-list {
    border: 1px solid var(--border);
    border-radius: 8px;
    max-height: 46vh;
    overflow: auto;
  }
  .assign-row {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) minmax(0, 140px);
    gap: 10px;
    align-items: center;
    padding: 8px 10px;
    border-top: 1px solid var(--border);
    font-size: 13px;
    cursor: pointer;
  }
  .assign-row:first-child { border-top: 0; }
  .assign-row:hover { background: var(--soft-bg, #f7f7f8); }
  .assign-row input { width: auto; margin: 0; accent-color: var(--accent); }
  .assign-title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .assign-author { font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .user-op { display: flex; gap: 6px; flex-wrap: wrap; }
  .user-role select { width: 100%; padding: 5px 6px; font-size: 12px; min-height: 30px; }
  .small { font-size: 12px; }
  @media (min-width: 861px) {
    .user-row { grid-template-columns: minmax(100px, 1.1fr) 104px 70px minmax(110px, 1fr) 210px; }
  }
</style>
