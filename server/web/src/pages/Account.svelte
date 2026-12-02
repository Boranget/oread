<script>
  import { createEventDispatcher, onMount } from 'svelte';
  import { api, describeFailure, getRole, getToken, parseJwt, clearToken } from '../lib/api.js';
  import { href } from '../lib/router.js';
  import PageHead from '../lib/PageHead.svelte';
  import StatsKpi from '../lib/StatsKpi.svelte';
  import ReadingLayout from '../lib/ReadingLayout.svelte';
  import { hasReadingStats } from '../lib/statsFormat.js';
  import { THEMES, setTheme } from '../lib/theme.js';
  import {
    PAGE_WIDTH_PX,
    fontIdFromServer,
    fontServerValue,
    syncLayoutSettings,
    widthIdFromPx,
    widthPxFromId,
  } from '../lib/readingPrefs.js';

  export let realRole = 'user';
  export let adminView = true;
  const dispatch = createEventDispatcher();

  $: isRealAdmin = realRole === 'admin';

  // 字段与后端 /api/settings（user_settings 键值表）保持一致。
  // 正文净化与全局缓存维护不在个人设置里：前者属于内容生产流程，后者属于管理端运维。
  const DEFAULTS = {
    theme: 'light',
    font_size: 18,
    line_height: 1.75,
    read_mode: 'scroll',
    page_width: PAGE_WIDTH_PX.normal,
    font_family: 'serif',
  };

  let settings = { ...DEFAULTS };
  let error = '';
  let notice = '';
  let loading = true;
  let saving = false;

  // 账户：用户名/角色来自本地 JWT claims；服务端权限判定始终以签名校验结果为准
  const claims = parseJwt(getToken());
  const accountName = String(claims.username || '');
  const accountRole = String(claims.role || getRole());

  let pwOld = '';
  let pwNew = '';
  let pwConfirm = '';
  let pwBusy = false;
  let pwErr = '';
  let pwNotice = '';

  // 「我的」里直接展示阅读统计；区间与统计页共用 localStorage。
  const STATS_DAYS = [7, 30, 90];
  let statsDays = STATS_DAYS.includes(Number(localStorage.getItem('oread_stats_days')))
    ? Number(localStorage.getItem('oread_stats_days'))
    : 7;
  let statsOverview = null;
  let statsLoading = true;
  let statsErr = '';

  async function loadStats() {
    statsLoading = true;
    statsErr = '';
    try {
      statsOverview = await api.statsOverview(statsDays);
    } catch (e) {
      statsErr = describeFailure(e, '读取阅读统计');
      statsOverview = null;
    } finally {
      statsLoading = false;
    }
  }

  function pickStatsDays(d) {
    if (!STATS_DAYS.includes(d) || d === statsDays) return;
    statsDays = d;
    try {
      localStorage.setItem('oread_stats_days', String(d));
    } catch {
      /* ignore */
    }
    loadStats();
  }

  // 书架状态是个人数据，属于「我的」；管理端只保留馆藏与系统指标。
  let shelfStats = null;
  let shelfStatsErr = '';

  async function loadShelfStats() {
    shelfStatsErr = '';
    try {
      const home = await api.libraryHome();
      shelfStats = (home && home.stats) || null;
    } catch (e) {
      shelfStatsErr = describeFailure(e, '读取书架概览');
      shelfStats = null;
    }
  }

  onMount(() => {
    loadStats();
    loadShelfStats();
  });

  function roleText(r) {
    if (r === 'admin') return '管理员';
    if (r === 'readonly') return '只读账号';
    return '普通读者';
  }

  // 后端按 Unicode 字符数校验 6–128，这里用 [...s].length 保持一致
  function passwordProblem() {
    if (!pwOld) return '请输入当前密码';
    const n = [...String(pwNew || '')].length;
    if (n < 6 || n > 128) return `新密码需为 6–128 个字符（当前 ${n} 个）`;
    if (pwNew !== pwConfirm) return '两次输入的新密码不一致';
    return '';
  }

  async function changePassword() {
    pwErr = '';
    pwNotice = '';
    const problem = passwordProblem();
    if (problem) {
      pwErr = problem;
      return;
    }
    pwBusy = true;
    try {
      await api.changePassword(pwOld, pwNew);
      pwNotice = '密码已修改，旧密码与所有旧登录状态已失效；正在返回登录页…';
      pwOld = '';
      pwNew = '';
      pwConfirm = '';
      clearToken();
      setTimeout(() => location.reload(), 1500);
    } catch (e) {
      pwErr = describeFailure(e, '修改密码');
    } finally {
      pwBusy = false;
    }
  }

  // 页宽 / 字体族：服务端 user_settings 为准，本机 key 只做离线兜底
  let layoutBusy = '';
  // 只有用户主动点过字体选项才改写服务端值，避免把别的客户端写入的 kai/song 等枚举覆盖成 serif
  let fontTouched = false;
  $: widthId = widthIdFromPx(settings.page_width);
  $: fontId = fontIdFromServer(settings.font_family);

  async function saveLayoutField(patch, name) {
    layoutBusy = name;
    error = '';
    try {
      await api.saveSettings(patch);
      notice = `已同步${name}到账号`;
      setTimeout(() => (notice = ''), 1800);
    } catch (e) {
      error = describeFailure(e, `保存${name}`);
    } finally {
      layoutBusy = '';
    }
  }

  function pickWidth(id) {
    if (!Object.prototype.hasOwnProperty.call(PAGE_WIDTH_PX, id)) return;
    const px = widthPxFromId(id);
    settings = { ...settings, page_width: px };
    // 本机立即生效，同时保留离线兜底
    localStorage.setItem('oread_read_width', id);
    saveLayoutField({ page_width: px }, '页宽');
  }

  function pickFont(id) {
    if (fontServerValue(id) !== id) return;
    fontTouched = true;
    settings = { ...settings, font_family: fontServerValue(id) };
    localStorage.setItem('oread_font_family', id);
    saveLayoutField({ font_family: fontServerValue(id) }, '字体族');
  }

  // 后端白名单：read_mode 仅这三个值，其它值会被 400 拒绝
  const READ_MODES = [
    { id: 'scroll', label: '上下滚动' },
    { id: 'paged', label: '左右翻页' },
    { id: 'fade', label: '仿真翻页（淡入 + 简化 3D）' },
  ];

  // 主题：四项与全局主题共用同一份账号偏好，点击即生效并持久化
  function pickTheme(t) {
    if (!THEMES.includes(t)) return;
    settings = { ...settings, theme: t };
    setTheme(t);
  }

  onMount(async () => {
    error = '';
    try {
      const s = await api.settings();
      const merged = { ...DEFAULTS, ...(s || {}) };
      // 非法枚举回退默认值，避免把脏值再提交给后端
      if (!READ_MODES.some((m) => m.id === merged.read_mode)) merged.read_mode = DEFAULTS.read_mode;
      if (!THEMES.includes(merged.theme)) merged.theme = DEFAULTS.theme;
      // 服务端优先；首次读取时把旧的本机页宽/字体迁移到账号（服务端仍为默认值才写）
      const layout = await syncLayoutSettings(s || {});
      merged.page_width = widthPxFromId(layout.width);
      // 服务端默认 serif 且迁移把本机值写上去时用迁移结果；否则保留原枚举（如 kai/song）
      const rawFont = String((s && s.font_family) || 'serif').trim();
      const migratedFont = fontServerValue(layout.fontFamily);
      merged.font_family =
        rawFont === 'serif' && migratedFont !== 'serif' ? migratedFont : rawFont || 'serif';
      settings = merged;
    } catch (e) {
      error = describeFailure(e, '读取设置');
    } finally {
      loading = false;
    }
  });

  async function save() {
    error = '';
    notice = '';
    saving = true;
    try {
      await api.saveSettings({
        theme: settings.theme,
        font_size: Number(settings.font_size),
        line_height: Number(settings.line_height),
        read_mode: settings.read_mode,
        page_width: Number(settings.page_width) || DEFAULTS.page_width,
        font_family: fontTouched ? fontServerValue(fontId) : settings.font_family || 'serif',
      });
      notice = '已保存';
      setTimeout(() => (notice = ''), 1800);
    } catch (e) {
      // 400 时 api.js 会把后端 {"error":"..."} 原样透出，按提示修改即可
      error = describeFailure(e, '保存设置');
    } finally {
      saving = false;
    }
  }

  function resetDefaults() {
    settings = { ...DEFAULTS };
    fontTouched = true;
    localStorage.setItem('oread_read_width', 'normal');
    localStorage.setItem('oread_font_family', 'serif');
    notice = '已恢复表单默认值，点击「保存设置」生效';
  }
</script>

<div class="me-page">
  <PageHead title="我的" meta="设置按账号保存" />

  {#if error}<p class="err">{error}</p>{/if}
  {#if notice}<p class="ok-line">{notice}</p>{/if}
  {#if loading}<p class="loading">读取设置…</p>{/if}

  <div class="settings-wrap">
  <div class="card stats-card">
    <div class="section-head">
      <h3>阅读统计</h3>
      <span class="page-count">最近 {statsDays} 天 · 按账号统计</span>
      <div class="page-actions">
        <div class="seg stats-range">
          {#each STATS_DAYS as d}
            <button class:on={statsDays === d} on:click={() => pickStatsDays(d)}>{d} 天</button>
          {/each}
        </div>
      </div>
    </div>
    {#if statsErr}
      <p class="stats-note err-text">
        {statsErr}
        <button class="ghost mini" on:click={loadStats}>重试</button>
      </p>
    {:else if statsLoading && !statsOverview}
      <p class="stats-note muted">读取中…</p>
    {:else if !hasReadingStats(statsOverview)}
      <p class="stats-note muted">还没有阅读记录，打开一本书读一会儿就会出现在这里。</p>
    {:else}
      <StatsKpi overview={statsOverview} days={statsDays} compact flat />
    {/if}
  </div>

  <div class="settings-cols">
    <div class="settings-col">
      <div class="card">
        <h3>阅读排版</h3>
        <ReadingLayout
          font={settings.font_size}
          line={settings.line_height}
          width={widthId}
          fontFamily={fontId}
          theme={settings.theme}
          busyField={layoutBusy}
          showHints
          on:font={(e) => (settings = { ...settings, font_size: e.detail })}
          on:line={(e) => (settings = { ...settings, line_height: e.detail })}
          on:width={(e) => pickWidth(e.detail)}
          on:font-family={(e) => pickFont(e.detail)}
          on:theme={(e) => pickTheme(e.detail)}
        />

        <div class="field">
          <div class="field-label">阅读模式</div>
          <select bind:value={settings.read_mode}>
            {#each READ_MODES as m}
              <option value={m.id}>{m.label}</option>
            {/each}
          </select>
          <div class="muted field-hint">阅读器内切换模式也会同步保存到这里；翻页模式按屏幕高度分页并保留阅读位置。</div>
        </div>
      </div>
    </div>

    <div class="settings-col">
      <div class="card">
        <div class="section-head">
          <h3>书架状态</h3>
          <span class="page-count">个人阅读进度</span>
        </div>
        {#if shelfStatsErr}
          <p class="stats-note err-text">
            {shelfStatsErr}
            <button class="ghost mini" on:click={loadShelfStats}>重试</button>
          </p>
        {:else if !shelfStats}
          <p class="stats-note muted">读取中…</p>
        {:else}
          <div class="stat-grid">
            <a class="card stat-card compact flat" href={href('/shelf?status=reading')}>
              <b class="stat-num">{shelfStats.reading || 0}</b><span class="stat-label">在读</span>
            </a>
            <a class="card stat-card compact flat" href={href('/shelf?status=none')}>
              <b class="stat-num">{shelfStats.unread || 0}</b><span class="stat-label">未读</span>
            </a>
            <a class="card stat-card compact flat" href={href('/shelf?status=finished')}>
              <b class="stat-num">{shelfStats.finished || 0}</b><span class="stat-label">已读</span>
            </a>
            <a class="card stat-card compact flat" href={href('/shelf')}>
              <b class="stat-num">{shelfStats.shelf || 0}</b><span class="stat-label">在书架</span>
            </a>
          </div>
        {/if}
      </div>

      <div class="card">
        <h3>账户</h3>
        <div class="account-head">
          <span class="muted">当前账号</span>
          <b>{accountName || '未记录'}</b>
          <span class="badge">{roleText(accountRole)}</span>
        </div>

        {#if isRealAdmin}
          <div class="view-row">
            <div>
              <b>管理视图</b>
              <div class="muted small">关闭后界面与普通读者一致，仅保留此开关；服务端权限不变。</div>
            </div>
            <label class="view-switch">
              <input
                type="checkbox"
                checked={adminView}
                on:change={(e) => dispatch('adminview', e.currentTarget.checked)}
              />
              <span>{adminView ? '已开启' : '已关闭'}</span>
            </label>
          </div>
        {/if}

        {#if accountRole === 'admin'}
          <div class="warn-box">
            <div class="warn-title">默认密码请立即修改</div>
            <div class="warn-item">首次部署的 admin 账号可能仍在使用部署默认密码。修改成功后旧密码立即失效，所有已登录设备都需要用新密码重新登录。</div>
          </div>
        {/if}

        <div class="field">
          <div class="field-label">修改密码</div>
          <input
            type="password"
            placeholder="当前密码"
            autocomplete="current-password"
            bind:value={pwOld}
          />
          <div style="height:8px"></div>
          <input
            type="password"
            placeholder="新密码（6–128 个字符）"
            autocomplete="new-password"
            bind:value={pwNew}
          />
          <div style="height:8px"></div>
          <input
            type="password"
            placeholder="再次输入新密码"
            autocomplete="new-password"
            bind:value={pwConfirm}
          />
          <div class="muted field-hint">密码按字符数校验 6–128；提交前会本地检查长度与两次输入是否一致。</div>
          {#if pwErr}<p class="err">{pwErr}</p>{/if}
          {#if pwNotice}<p class="ok-line">{pwNotice}</p>{/if}
          <div class="form-actions">
            <button class="primary" on:click={changePassword} disabled={pwBusy}>
              {pwBusy ? '提交中…' : '修改密码'}
            </button>
          </div>
        </div>
      </div>
    </div>
  </div>

  <div class="row sticky-actions">
    <button class="ghost" on:click={resetDefaults} disabled={saving}>恢复默认</button>
    <div class="spacer"></div>
    <button on:click={save} disabled={saving}>{saving ? '保存中…' : '保存设置'}</button>
  </div>
  </div>
</div>

<style>
  .me-page { max-width: 960px; margin: 0 auto; }
  .settings-wrap { display: grid; gap: 12px; }
  /* 显式分栏：左右各自连续堆叠，避免自动排布被高卡片撑出大段空白 */
  .settings-cols { display: grid; gap: 12px; align-items: start; }
  .settings-col { display: grid; gap: 12px; align-content: start; }
  .stats-card { grid-column: 1 / -1; }
  .stats-note { margin: 10px 0 0; font-size: 13px; line-height: 1.5; }
  .err-text { color: var(--err); }
  .stats-note .mini { margin-left: 6px; }
  .stats-card :global(.stat-grid) { margin-top: 10px; }
  .view-row {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    padding: 12px 0;
    margin: 4px 0 8px;
    border-top: 1px solid var(--border);
    border-bottom: 1px solid var(--border);
  }
  .view-row > div:first-child { flex: 1; min-width: 200px; }
  .view-row .small { margin-top: 2px; }
  .view-switch {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 7px 12px;
    border: 1px solid var(--border);
    border-radius: 8px;
    font-size: 13px;
    color: var(--muted);
    cursor: pointer;
    user-select: none;
  }
  .view-switch input { width: auto; margin: 0; accent-color: var(--accent); }
  .account-head { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; margin-bottom: 12px; }
  .account-head b { font-size: 15px; }
  .stats-range { padding: 3px; }
  .stats-range button { min-height: 30px; padding: 4px 9px; font-size: 12px; }
  .form-actions { display: flex; gap: 8px; flex-wrap: wrap; margin: 10px 0 4px; }
</style>
