<script>
  // 修复包工作台：导出 → 外部/AI 修改 → 上传 → 审核差异 → 应用/回滚。
  // 这里不会自动应用任何东西：应用必须由管理员在看完错误和文件差异后点击。
  import { createEventDispatcher, onMount } from 'svelte';
  import { api, describeFailure } from './api.js';

  export let bookUrl = '';
  export let name = '';

  const dispatch = createEventDispatcher();

  let fileInput = null;
  let exporting = false;
  let uploading = false;
  let uploadPct = 0;
  let applying = false;
  let busyHistory = false;
  let err = '';
  let notice = '';
  let report = null;
  let history = [];
  let currentRevision = 0;
  let pendingRollback = '';
  let pending = [];
  let pendingBusy = false;
  let agent = null;
  let agentBusy = false;
  let copied = '';

  $: blocked = !!(report && (report.issues || []).some((i) => i.severity === 'error'));
  $: errors = report ? (report.issues || []).filter((i) => i.severity === 'error') : [];
  $: warnings = report ? (report.issues || []).filter((i) => i.severity === 'warning') : [];
  $: stale = !!(report && report.base_revision !== report.current_revision);

  onMount(() => {
    loadHistory();
    loadPending();
    // AI 提交后管理员不必反复手动刷新；弹窗关闭即停止轮询。
    const timer = setInterval(() => {
      if (!uploading && !applying) loadPending();
    }, 15000);
    return () => clearInterval(timer);
  });

  function fmtTime(v) {
    if (!v) return '';
    return String(v).replace('T', ' ').slice(0, 19);
  }

  function fmtBytes(n) {
    const v = Number(n) || 0;
    if (v >= 1024 * 1024) return (v / 1024 / 1024).toFixed(1) + ' MB';
    if (v >= 1024) return (v / 1024).toFixed(1) + ' KB';
    return v + ' B';
  }

  function fmtChange(c) {
    if (c.kind === 'added') return '新增';
    if (c.kind === 'removed') return '删除';
    return '修改';
  }

  function changeHint(c) {
    if (c.kind === 'added') return `${fmtBytes(c.new_size)}`;
    if (c.kind === 'removed') return `${fmtBytes(c.old_size)}`;
    const delta = (Number(c.new_size) || 0) - (Number(c.old_size) || 0);
    const sign = delta >= 0 ? '+' : '';
    return `${fmtBytes(c.old_size)} → ${fmtBytes(c.new_size)}（${sign}${delta} B）`;
  }

  function downloadBlob(blob, filename) {
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = filename;
    a.rel = 'noopener';
    a.style.display = 'none';
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }

  async function exportPackage() {
    if (exporting || !bookUrl) return;
    exporting = true;
    err = '';
    notice = '';
    try {
      const r = await api.repairExport(bookUrl);
      const safe = (name || 'book').replace(/[\\/:*?"<>|]/g, '_').trim() || 'book';
      downloadBlob(r.blob, `${safe}-修复包.zip`);
      notice = '修复包已开始下载。修改完成后，把整个 ZIP 上传回来审核。';
    } catch (e) {
      err = describeFailure(e, '导出修复包');
    } finally {
      exporting = false;
    }
  }

  function pickFile() {
    if (!uploading) fileInput && fileInput.click();
  }

  async function onFile(e) {
    const file = e.target.files && e.target.files[0];
    e.target.value = '';
    if (!file) return;
    uploading = true;
    uploadPct = 0;
    err = '';
    notice = '';
    report = null;
    try {
      const res = await api.repairImport(file, bookUrl, (loaded, total) => {
        uploadPct = total ? Math.round((loaded / total) * 100) : 0;
      });
      report = res && res.report ? res.report : res;
      const hasErrors = ((report && report.issues) || []).some((i) => i.severity === 'error');
      notice = hasErrors ? '' : '校验完成，请检查文件差异后决定是否应用。';
      await loadPending();
    } catch (e) {
      err = describeFailure(e, '上传修复包');
    } finally {
      uploading = false;
      uploadPct = 0;
    }
  }

  async function loadHistory() {
    if (!bookUrl) return;
    busyHistory = true;
    try {
      const res = await api.repairHistory(bookUrl);
      history = (res && res.entries) || [];
      currentRevision = Number(res && res.current_revision) || 0;
    } catch (e) {
      // 历史读取失败不挡主流程；导出/上传仍可用。
      history = [];
    } finally {
      busyHistory = false;
    }
  }

  async function loadPending() {
    if (!bookUrl) return;
    pendingBusy = true;
    try {
      const res = await api.repairPending(bookUrl);
      pending = (res && res.reports) || [];
    } catch (e) {
      // 待审核列表失败不打断主流程；手动上传仍然可用。
    } finally {
      pendingBusy = false;
    }
  }

  function selectPending(item) {
    report = item;
    pendingRollback = '';
    err = '';
    notice = '已载入这份待审核修复包。';
  }

  function buildAgentPrompt(grant) {
    const origin = typeof location !== 'undefined' ? location.origin : '';
    return [
      '你是书籍修复助手。请完成一次修复任务：',
      `1. 下载修复包（GET）：${origin}${grant.package_url}`,
      '2. 解压后只修改 book/ 下的文件。不要增删章节，不要改 OEBPS/content.opf 的 book-url、章节 id、章节顺序和 oread:chapter-url；不要加脚本、iframe、事件属性或外网资源。',
      '3. 把修改后的完整目录重新打成 ZIP（根目录保留 repair.json，book/ 保持完整），用 multipart 字段 file 上传：',
      `   curl -X POST "${origin}${grant.submit_url}" -F "file=@fixed.zip"`,
      `4. 用状态接口确认结果：GET ${origin}${grant.status_url}`,
      '修复包提交后不会自动应用，管理员会在网页端审核。',
    ].join('\n');
  }

  async function createAgent() {
    if (agentBusy || !bookUrl) return;
    agentBusy = true;
    err = '';
    notice = '';
    try {
      const res = await api.repairAgentCreate(bookUrl);
      agent = { ...res, prompt: buildAgentPrompt(res) };
      notice = 'AI 修复令牌已生成，24 小时内有效；应用仍需要你审核。';
    } catch (e) {
      err = describeFailure(e, '生成 AI 修复令牌');
    } finally {
      agentBusy = false;
    }
  }

  async function revokeAgent() {
    if (!agent) return;
    try {
      await api.repairAgentRevoke(agent.session.session_id);
      agent = null;
      copied = '';
      notice = '令牌已吊销，AI 不能再下载或提交。';
    } catch (e) {
      err = describeFailure(e, '吊销 AI 令牌');
    }
  }

  async function copyText(text, key) {
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(text);
      } else {
        const ta = document.createElement('textarea');
        ta.value = text;
        ta.style.position = 'fixed';
        ta.style.opacity = '0';
        document.body.appendChild(ta);
        ta.select();
        document.execCommand('copy');
        ta.remove();
      }
      copied = key;
      setTimeout(() => {
        if (copied === key) copied = '';
      }, 1500);
    } catch (e) {
      err = '复制失败，请手动选中文本复制。';
    }
  }

  async function apply() {
    if (!report || blocked || applying) return;
    applying = true;
    err = '';
    notice = '';
    try {
      const res = await api.repairApply({
        job_id: report.job_id,
        revision: report.current_revision,
      });
      notice = `修复已应用，修订号 ${res.revision}。原书已备份，可随时回滚。`;
      report = null;
      await Promise.all([loadHistory(), loadPending()]);
      dispatch('applied');
    } catch (e) {
      err = describeFailure(e, '应用修复');
    } finally {
      applying = false;
    }
  }

  async function discard() {
    if (!report) return;
    try {
      await api.repairDiscard(report.job_id);
      report = null;
      notice = '已放弃这次修复，暂存文件已清理。';
      await loadPending();
    } catch (e) {
      err = describeFailure(e, '放弃修复');
    }
  }

  async function refreshReport() {
    if (!report) return;
    try {
      const res = await api.repairReport(report.job_id);
      report = res && res.report ? res.report : res;
    } catch (e) {
      err = describeFailure(e, '刷新校验报告');
    }
  }

  async function rollback(entry) {
    if (pendingRollback !== entry.history_id) {
      pendingRollback = entry.history_id;
      return;
    }
    pendingRollback = '';
    err = '';
    notice = '';
    try {
      const res = await api.repairRollback({
        book_url: bookUrl,
        history_id: entry.history_id,
        revision: currentRevision,
      });
      notice = `已回滚到修复前版本，修订号 ${res.revision}。`;
      await Promise.all([loadHistory(), loadPending()]);
      dispatch('applied');
    } catch (e) {
      err = describeFailure(e, '回滚修复');
      await loadHistory();
    }
  }
</script>

<div class="modal-mask">
  <div class="modal repair-modal" role="dialog" aria-label="修复书籍">
    <div class="row" style="margin-bottom:8px">
      <strong style="font-size:15px">修复书籍</strong>
      <div class="spacer"></div>
      <button class="ghost" on:click={() => dispatch('close')}>关闭</button>
    </div>

    <p class="muted repair-intro">
      整个流程分两步：先下载修复包，交给外部工具或 AI 修改 <code>book/</code> 里的文件；
      再把整个 ZIP 上传回来。系统会重新体检并列出改动，只有你点「应用」才会动到图书馆。
    </p>

    <div class="repair-steps">
      <div class="repair-step">
        <div class="step-head">
          <span class="step-no">1</span>
          <b>导出修复包</b>
        </div>
        <p class="muted tiny-note">
          下载这本书的 ZIP。里面 <code>book/</code> 是正文文件，改完保持目录结构不变。
        </p>
        <button on:click={exportPackage} disabled={exporting || uploading}>
          {exporting ? '正在打包…' : '下载修复包（ZIP）'}
        </button>
      </div>

      <div class="repair-step">
        <div class="step-head">
          <span class="step-no">2</span>
          <b>上传修改后的包</b>
        </div>
        <p class="muted tiny-note">
          选择修改后的 ZIP 上传。系统会体检并列出文件差异，不会自动应用。
        </p>
        <button class="ghost" on:click={pickFile} disabled={uploading || applying}>
          {uploading ? `上传中 ${uploadPct}%` : '选择 ZIP 上传'}
        </button>
        <input
          bind:this={fileInput}
          type="file"
          accept=".zip,application/zip"
          hidden
          on:change={onFile}
        />
      </div>
    </div>

    {#if uploading}
      <div class="repair-progress"><div style={`width:${uploadPct}%`}></div></div>
    {/if}

    {#if err}<p class="err">{err}</p>{/if}
    {#if notice}<p class="ok-line">{notice}</p>{/if}

    <details class="agent-box" open={pending.length > 0}>
      <summary>
        待审核修复包
        {#if pending.length}<span class="badge">{pending.length}</span>{/if}
        <span class="muted tiny-note">（AI 或手工上传，应用/放弃后消失）</span>
      </summary>
      <div class="row" style="margin:6px 0">
        <button class="ghost mini" on:click={loadPending} disabled={pendingBusy}>
          {pendingBusy ? '读取中…' : '刷新待审核'}
        </button>
      </div>
      {#if !pending.length}
        <p class="muted tiny-note">当前没有待审核的修复包。</p>
      {:else}
        <ul class="pending-list">
          {#each pending as item}
            <li class:active={report && report.job_id === item.job_id}>
              <button class="ghost mini" on:click={() => selectPending(item)}>审核</button>
              <span class="pending-time">{fmtTime(item.created_at)}</span>
              <span class="muted">
                {item.changes.length} 个文件改动 ·
                {(item.issues || []).filter((i) => i.severity === 'error').length} 个错误
              </span>
              <span class="pending-job">{item.job_id.slice(0, 8)}</span>
            </li>
          {/each}
        </ul>
      {/if}
    </details>

    <details class="agent-box">
      <summary>让 AI 直接请求（一次性令牌）</summary>
      <p class="muted tiny-note">
        令牌只对这本书有效，24 小时后自动失效。AI 只能下载修复包、提交暂存包、查状态；
        不能应用、不能改元数据，也不会绕过下面的审核。
      </p>
      {#if !agent}
        <button on:click={createAgent} disabled={agentBusy}>
          {agentBusy ? '生成中…' : '生成 AI 修复令牌'}
        </button>
      {:else}
        <div class="agent-token">
          <code>{agent.token}</code>
          <button class="ghost mini" on:click={() => copyText(agent.token, 'token')}>
            {copied === 'token' ? '已复制' : '复制令牌'}
          </button>
        </div>
        <textarea readonly rows="8" value={agent.prompt}></textarea>
        <div class="row" style="margin-top:6px">
          <button on:click={() => copyText(agent.prompt, 'prompt')}>
            {copied === 'prompt' ? '已复制' : '复制给 AI 的说明'}
          </button>
          <button class="ghost" on:click={revokeAgent}>吊销令牌</button>
          <span class="muted tiny-note">到期：{fmtTime(agent.session.expires_at)}</span>
        </div>
      {/if}
    </details>

    {#if report}
      <div class="repair-report">
        <div class="row repair-head">
          <div>
            <b>{report.title || name || '未命名'}</b>
            <div class="muted tiny-note">
              基于修订号 {report.base_revision} · 当前 {report.current_revision}
              · {report.checked_files} 个文件 · 包 {fmtBytes(report.package_bytes)}
            </div>
          </div>
          <span class:badge={true} class:blocked-badge={blocked}>
            {blocked ? `阻止应用：${errors.length} 个错误` : `可应用：${errors.length} 个错误 · ${warnings.length} 个提醒`}
          </span>
        </div>

        {#if stale}
          <div class="warn-box">
            <div class="warn-title">修复包已经过期</div>
            <div>上传后这本书又被修改过。请重新导出修复包，避免覆盖更新的内容。</div>
          </div>
        {/if}

        {#if errors.length}
          <div class="issue-block">
            <div class="issue-title">错误（必须修正）</div>
            <ul class="issue-list">
              {#each errors as issue}
                <li>
                  <span class="issue-code">{issue.code}</span>
                  {#if issue.path}<code>{issue.path}</code>{/if}
                  {issue.message}
                </li>
              {/each}
            </ul>
          </div>
        {/if}

        {#if warnings.length}
          <details class="issue-block">
            <summary class="issue-title">提醒（{warnings.length}）</summary>
            <ul class="issue-list">
              {#each warnings as issue}
                <li>
                  <span class="issue-code">{issue.code}</span>
                  {#if issue.path}<code>{issue.path}</code>{/if}
                  {issue.message}
                </li>
              {/each}
            </ul>
          </details>
        {/if}

        <div class="issue-block">
          <div class="issue-title">
            文件差异（{report.changes.length}{report.changes_truncated ? '+' : ''}）
          </div>
          {#if !report.changes.length}
            <p class="muted">修复包与当前书没有文件差异。</p>
          {:else}
            <ul class="change-list">
              {#each report.changes as c}
                <li>
                  <span class="change-kind {c.kind}">{fmtChange(c)}</span>
                  <code class="change-path">{c.path}</code>
                  <span class="muted change-size">{changeHint(c)}</span>
                </li>
              {/each}
            </ul>
            {#if report.changes_truncated}
              <p class="muted tiny-note">改动超过 500 个文件，这里只列出前 500 个。</p>
            {/if}
          {/if}
        </div>

        <div class="row repair-footer">
          <button on:click={apply} disabled={blocked || applying || stale} title={stale ? '修复包已过期，请重新导出' : ''}>
            {applying ? '正在应用…' : '应用这次修复'}
          </button>
          <button class="ghost" on:click={refreshReport} disabled={applying}>刷新报告</button>
          <button class="ghost" on:click={discard} disabled={applying}>放弃</button>
        </div>
        <p class="muted tiny-note">
          应用前会把当前书目录完整备份到 <code>.repair/history/</code>；替换失败会自动换回。
        </p>
      </div>
    {/if}

    <div class="repair-history">
      <div class="row">
        <b style="font-size:13px">修复历史</b>
        <div class="spacer"></div>
        <button class="ghost mini" on:click={loadHistory} disabled={busyHistory}>
          {busyHistory ? '读取中…' : '刷新'}
        </button>
      </div>
      {#if !history.length}
        <p class="muted tiny-note">还没有应用过修复。</p>
      {:else}
        <ul class="history-list">
          {#each history as h}
            <li>
              <div class="history-main">
                <span class:badge={true}>
                  {h.status === 'rolled_back' ? '已回滚' : h.status === 'prepared' ? '未完成' : '已应用'}
                </span>
                <span>{h.applied_at ? h.applied_at.slice(0, 19).replace('T', ' ') : h.history_id}</span>
                <span class="muted">
                  修订 {h.base_revision} → {h.applied_revision}{#if h.rollback_revision != null} → 回滚 {h.rollback_revision}{/if}
                </span>
              </div>
              {#if h.status === 'applied'}
                {#if pendingRollback === h.history_id}
                  <div class="rollback-confirm">
                    <span>确认回滚到这次修复前？当前版本会另存备查。</span>
                    <button class="mini" on:click={() => rollback(h)}>确认回滚</button>
                    <button class="ghost mini" on:click={() => (pendingRollback = '')}>取消</button>
                  </div>
                {:else}
                  <button class="ghost mini" on:click={() => rollback(h)}>回滚</button>
                {/if}
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </div>
  </div>
</div>

<style>
  .repair-modal {
    max-width: 640px;
    max-height: 86vh;
    overflow-y: auto;
  }
  .repair-intro {
    margin: 4px 0 12px;
    font-size: 13px;
    line-height: 1.65;
  }
  .repair-intro code,
  .issue-list code,
  .change-path {
    font-size: 12px;
  }
  .repair-steps {
    display: grid;
    gap: 10px;
    margin-bottom: 12px;
  }
  .repair-step {
    border: 1px solid var(--border, #e3e3e6);
    border-radius: 8px;
    padding: 10px 12px;
  }
  .step-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .step-no {
    width: 20px;
    height: 20px;
    border-radius: 50%;
    background: var(--accent, #b3392f);
    color: var(--on-accent, #fff);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    font-size: 12px;
    font-weight: 600;
    flex: none;
  }
  .repair-step .tiny-note {
    margin: 6px 0 8px;
  }
  .repair-progress {
    height: 6px;
    border-radius: 3px;
    background: var(--soft-bg, #eee);
    overflow: hidden;
    margin: 6px 0 10px;
  }
  .repair-progress div {
    height: 100%;
    background: var(--accent);
    transition: width 0.2s;
  }
  .agent-box {
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 8px 10px;
    margin: 10px 0;
    font-size: 13px;
  }
  .agent-box summary {
    cursor: pointer;
    line-height: 1.6;
  }
  .agent-box summary .badge {
    margin: 0 4px;
  }
  .agent-token {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
    margin: 8px 0;
    padding: 6px 8px;
    border-radius: 6px;
    background: var(--soft-bg, #f4f4f5);
  }
  .agent-token code {
    flex: 1 1 260px;
    word-break: break-all;
    font-size: 11px;
  }
  .agent-box textarea {
    width: 100%;
    box-sizing: border-box;
    margin-top: 6px;
    padding: 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg, #fff);
    color: inherit;
    font-family: var(--mono, monospace);
    font-size: 11px;
    line-height: 1.55;
    resize: vertical;
  }
  .pending-list {
    margin: 4px 0 0;
    padding: 0;
    list-style: none;
    max-height: 180px;
    overflow-y: auto;
  }
  .pending-list li {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    padding: 6px 4px;
    border-bottom: 1px solid var(--border);
    font-size: 12px;
  }
  .pending-list li:last-child {
    border-bottom: 0;
  }
  .pending-list li.active {
    background: var(--soft-bg, #f4f4f5);
  }
  .pending-time {
    font-variant-numeric: tabular-nums;
  }
  .pending-job {
    margin-left: auto;
    color: var(--muted);
    font-family: var(--mono, monospace);
    font-size: 11px;
  }
  .repair-report {
    border: 1px solid var(--border);
    border-radius: 8px;
    padding: 12px;
    margin: 12px 0;
  }
  .repair-head {
    align-items: flex-start;
    gap: 10px;
  }
  .blocked-badge {
    background: #fde8e6;
    color: #a3261c;
    border-color: #e6b4ae;
  }
  .issue-block {
    margin-top: 12px;
  }
  .issue-title {
    font-size: 12px;
    font-weight: 600;
    margin-bottom: 6px;
  }
  .issue-list,
  .change-list,
  .history-list {
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 220px;
    overflow-y: auto;
    font-size: 12px;
  }
  .issue-list li,
  .change-list li,
  .history-list li {
    padding: 5px 0;
    border-bottom: 1px solid var(--border);
    line-height: 1.55;
  }
  .issue-list li:last-child,
  .change-list li:last-child,
  .history-list li:last-child {
    border-bottom: 0;
  }
  .issue-code {
    display: inline-block;
    font-family: var(--mono, monospace);
    font-size: 11px;
    color: var(--muted);
    margin-right: 6px;
  }
  .change-list li {
    display: flex;
    align-items: baseline;
    gap: 8px;
    flex-wrap: wrap;
  }
  .change-kind {
    flex: 0 0 auto;
    font-size: 11px;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--soft-bg, #eee);
  }
  .change-kind.added { color: #1f7a3d; }
  .change-kind.removed { color: #a3261c; }
  .change-path {
    flex: 1 1 220px;
    word-break: break-all;
  }
  .change-size {
    flex: 0 0 auto;
    font-variant-numeric: tabular-nums;
  }
  .repair-footer {
    margin-top: 14px;
    flex-wrap: wrap;
  }
  .repair-history {
    border-top: 1px solid var(--border);
    padding-top: 10px;
    margin-top: 6px;
  }
  .history-list li {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .history-main {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    flex: 1 1 auto;
  }
  .rollback-confirm {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    font-size: 12px;
  }
  :global(html[data-theme='eink']) .blocked-badge {
    background: #fff;
    color: #000;
    border-color: #000;
  }
</style>
