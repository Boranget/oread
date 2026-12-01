<script>
  import { onMount } from 'svelte';
  import { api, describeFailure, getRole } from '../../lib/api.js';
  import { confirmDialog, alertDialog } from '../../lib/dialog.js';

  export let role = 'user';
  const isAdmin = (role || getRole()) === 'admin';

  // 导出：服务端生成 zip 后返回一次性下载地址，浏览器直接流式写盘。
  let exporting = false;
  let exportErr = '';
  let exportResult = null;

  // 导入：只做「上传 + 校验 + 暂存」，重启服务后才会真正替换数据。
  let status = null; // { pending, import? }
  let statusErr = '';
  let loading = false;
  let file = null;
  let uploading = false;
  let uploadPct = 0;
  let importErr = '';
  let importDone = null;
  let cancelBusy = false;

  onMount(loadStatus);

  async function loadStatus() {
    if (!isAdmin) return;
    loading = true;
    statusErr = '';
    try {
      status = await api.adminImportStatus();
    } catch (e) {
      statusErr = describeFailure(e, '读取导入状态');
    } finally {
      loading = false;
    }
  }

  async function createExport() {
    exporting = true;
    exportErr = '';
    exportResult = null;
    try {
      exportResult = await api.adminCreateExport();
    } catch (e) {
      exportErr = describeFailure(e, '生成导出包');
    } finally {
      exporting = false;
    }
  }

  function pickFile(e) {
    file = e.target.files && e.target.files[0] ? e.target.files[0] : null;
    importErr = '';
    importDone = null;
  }

  async function upload() {
    if (!file || uploading) return;
    if (
      !(await confirmDialog({
        title: '导入整机数据',
        message:
          '导入包会替换当前服务器的账号、书源、馆藏书目与书籍文件。\n' +
          '现有数据会先整体备份到 backups/，但只有重启服务后才会生效。\n\n继续上传？',
        confirmText: '上传并校验',
        danger: true,
      }))
    ) {
      return;
    }
    uploading = true;
    uploadPct = 0;
    importErr = '';
    importDone = null;
    try {
      const res = await api.adminImport(file, (loaded, total) => {
        if (total) uploadPct = Math.min(100, Math.round((loaded / total) * 100));
      });
      importDone = res;
      file = null;
      await loadStatus();
    } catch (e) {
      importErr = describeFailure(e, '上传导入包');
    } finally {
      uploading = false;
    }
  }

  async function cancelImport() {
    if (
      !(await confirmDialog({
        title: '取消导入',
        message: '删除已暂存的导入包？当前数据不会受影响。',
        confirmText: '删除',
        danger: true,
      }))
    ) {
      return;
    }
    cancelBusy = true;
    try {
      await api.adminCancelImport();
      importDone = null;
      await loadStatus();
    } catch (e) {
      await alertDialog({ title: '取消失败', message: describeFailure(e, '取消导入') });
    } finally {
      cancelBusy = false;
    }
  }

  function fmtBytes(n) {
    const v = Number(n) || 0;
    if (v >= 1024 * 1024 * 1024) return (v / (1024 * 1024 * 1024)).toFixed(2) + ' GB';
    if (v >= 1024 * 1024) return (v / (1024 * 1024)).toFixed(1) + ' MB';
    if (v >= 1024) return (v / 1024).toFixed(1) + ' KB';
    return v + ' B';
  }

  // 后端存的是 RFC 3339；移动端老浏览器的 Date 解析不保证可用，失败时原样显示。
  function fmtTime(v) {
    const d = new Date(v);
    return Number.isNaN(d.getTime()) ? String(v || '') : d.toLocaleString();
  }

  $: pending = !!(status && status.pending && status.import);
</script>

{#if !isAdmin}
  <div class="card"><p class="err">需要管理员权限。</p></div>
{:else}
<div class="page-stack">
  <div class="card">
    <h3>导出整站数据</h3>
    <p class="muted">
      打包当前服务器的账号、书源、规则、馆藏书目与全部书籍文件，用于迁移到另一台服务器。
      备份目录、日志、图片缓存与派生索引不会进入导出包（索引会在新服务器重建）。
    </p>
    <div class="row">
      <button on:click={createExport} disabled={exporting}>
        {exporting ? '正在打包…' : '生成导出包'}
      </button>
      {#if exportResult}
        <a class="link-btn" href={exportResult.download_url} download={exportResult.file_name}>
          下载 {exportResult.file_name}（{fmtBytes(exportResult.bytes)}）
        </a>
      {/if}
    </div>
    {#if exporting}
      <p class="muted">正在为数据库做一致性快照并打包书库，数据量大时可能需要几分钟。</p>
    {/if}
    {#if exportErr}<p class="err">{exportErr}</p>{/if}
    {#if exportResult}
      <p class="muted">
        共 {exportResult.entries} 个文件，{fmtBytes(exportResult.bytes)}。
        下载链接 2 小时内有效，过期后重新生成即可；下载完成后服务端会自动删除临时包。
      </p>
    {/if}
  </div>

  <div class="card">
    <h3>导入整站数据</h3>
    <p class="muted">
      上传另一台服务器生成的导出包。服务端会先解压、校验数据库完整性并暂存，
      <b>重启服务后</b>才会用导入包替换现有数据；现有数据会整体备份到
      <code>backups/pre-restore-&lt;时间&gt;</code>。
    </p>

    {#if statusErr}<p class="err">{statusErr}</p>{/if}

    {#if pending}
      <div class="warn-box">
        <div class="warn-title">已有待应用的导入包</div>
        <div class="warn-item">
          文件：{status.import.original_name || '（未命名）'} ·
          {fmtBytes(status.import.bytes)}
        </div>
        <div class="warn-item">
          书目 {status.import.books} 本 · 用户库 {status.import.users} 个 ·
          上传于 {fmtTime(status.import.created_at)}
        </div>
        <div class="warn-item">重启服务后生效。重新上传会替换这个暂存包。</div>
        <div class="row" style="margin-top:8px">
          <button class="ghost" on:click={cancelImport} disabled={cancelBusy}>
            {cancelBusy ? '删除中…' : '取消导入'}
          </button>
        </div>
      </div>
    {/if}

    {#if importDone}
      <div class="warn-box">
        <div class="warn-title">已暂存，等待重启</div>
        <div class="warn-item">
          导入包已通过校验。请重启服务进程，启动时会先应用导入包再打开数据库。
        </div>
      </div>
    {/if}

    <div class="field">
      <div class="field-label">选择导出包（.zip）</div>
      <input type="file" accept=".zip,application/zip" on:change={pickFile} disabled={uploading} />
      <div class="field-hint muted">文件会流式写盘，不会整体读进内存。</div>
    </div>

    <div class="row">
      <button on:click={upload} disabled={!file || uploading}>
        {uploading ? `上传中… ${uploadPct}%` : '上传并校验'}
      </button>
      {#if file}<span class="muted">{file.name} · {fmtBytes(file.size)}</span>{/if}
    </div>

    {#if uploading}
      <progress max="100" value={uploadPct}></progress>
    {/if}
    {#if importErr}<p class="err">{importErr}</p>{/if}
    {#if loading}<p class="muted">读取导入状态…</p>{/if}
  </div>
</div>
{/if}

<style>
  h3 { margin: 0 0 8px; font-size: 15px; }
  .page-stack { display: flex; flex-direction: column; gap: 12px; }
  progress { width: 100%; margin-top: 8px; }
  code { font-size: 12px; }
</style>
