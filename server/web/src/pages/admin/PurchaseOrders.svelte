<script>
  import { onMount, onDestroy } from 'svelte';
  import { api } from '../../lib/api.js';
  import { describeFailure } from '../../lib/apiErrors.js';

  // 采购单 = 服务端后台整本下载队列。页面只轮询进度，不参与下载。
  const STATUS_LABEL = {
    queued: '排队中',
    running: '下载中',
    done: '已完成',
    partial: '部分完成',
    failed: '失败',
    cancelled: '已取消',
  };

  let jobs = [];
  let jobsErr = '';
  let jobsLoading = false;
  let pollTimer = null;
  // 默认只显示进行中的任务；已完成/失败记录收进可展开的历史。
  let showFinished = false;
  $: activeJobs = jobs.filter((j) => j.status === 'queued' || j.status === 'running');
  $: finishedJobs = jobs.filter((j) => j.status !== 'queued' && j.status !== 'running');

  onMount(() => {
    loadJobs();
    pollTimer = setInterval(() => {
      if (activeJobs.length > 0) loadJobs();
    }, 5000);
    return () => clearInterval(pollTimer);
  });

  onDestroy(() => clearInterval(pollTimer));

  function jobDone(j) {
    const done = Number(j.done || 0) + Number(j.skipped || 0);
    const total = Number(j.total || 0);
    return total ? Math.min(total, done) : done;
  }

  function jobPercent(j) {
    if (!j.total) return null;
    return Math.min(100, Math.round((jobDone(j) * 100) / j.total));
  }

  async function loadJobs() {
    jobsLoading = true;
    jobsErr = '';
    try {
      const res = await api.libraryJobs({ limit: 100 });
      jobs = res.items || [];
    } catch (e) {
      jobsErr = describeFailure(e, '读取采购单');
    } finally {
      jobsLoading = false;
    }
  }

  async function cancelJob(j) {
    jobsErr = '';
    try {
      const res = await api.libraryJobCancel(j.id);
      if (!res.cancelled) jobsErr = '采购单已结束，无需取消';
      await loadJobs();
    } catch (e) {
      jobsErr = describeFailure(e, '取消采购单');
    }
  }
</script>

<div class="card purchase-orders">
  <div class="section-head">
    <h3>采购单（后台整本下载）</h3>
    <div class="page-actions">
      <button class="ghost" on:click={loadJobs} disabled={jobsLoading}>{jobsLoading ? '读取中…' : '刷新'}</button>
    </div>
  </div>

  {#if jobsErr}<p class="err">{jobsErr}</p>{/if}
  {#if jobs.length === 0}
    <p class="muted tiny-note">还没有采购单。入馆一本书后，服务端会排队下载整本。</p>
  {:else}
    {#if activeJobs.length}
      <div class="lib-job-list">
        {#each activeJobs as j (j.id)}
          <div class="lib-job">
            <div class="lib-job-main">
              <div class="lib-book-head">
                <b class="lib-book-name">{j.name || '未命名书籍'}</b>
                <span class="badge">{STATUS_LABEL[j.status] || j.status}</span>
              </div>
              <div class="muted tiny-note">
                {j.done} 新下载 · 已完成 {jobDone(j)} / {j.total || '?'} 章 · 跳过 {j.skipped} · 失败 {j.failed}
                {#if j.error} · {j.error}{/if}
              </div>
              {#if jobPercent(j) != null}
                <div class="lib-meter" aria-hidden="true"><div style={`width:${jobPercent(j)}%`}></div></div>
              {/if}
            </div>
            <button class="ghost" on:click={() => cancelJob(j)}>取消</button>
          </div>
        {/each}
      </div>
    {:else}
      <p class="muted tiny-note">当前没有进行中的采购单。下载完成后任务会自动从上方列表消失。</p>
    {/if}
    {#if finishedJobs.length}
      <details class="lib-job-history" bind:open={showFinished}>
        <summary>已结束 {finishedJobs.length} 条（点击查看）</summary>
        <div class="lib-job-list">
          {#each finishedJobs as j (j.id)}
            <div class="lib-job">
              <div class="lib-job-main">
                <div class="lib-book-head">
                  <b class="lib-book-name">{j.name || '未命名书籍'}</b>
                  <span class="badge">{STATUS_LABEL[j.status] || j.status}</span>
                </div>
                <div class="muted tiny-note">
                  已完成 {jobDone(j)} / {j.total || '?'} 章 · 跳过 {j.skipped} · 失败 {j.failed}
                  {#if j.error} · {j.error}{/if}
                </div>
              </div>
            </div>
          {/each}
        </div>
      </details>
    {/if}
  {/if}
</div>

<style>
  .purchase-orders { padding: 14px 16px; }
  .lib-job-list { display: grid; gap: 10px; }
  .lib-job-history { margin-top: 12px; }
  .lib-job-history summary {
    cursor: pointer;
    color: var(--muted);
    font-size: 13px;
    padding: 4px 0;
  }
  .lib-job {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 10px 0;
    border-top: 1px solid var(--border);
  }
  .lib-job:first-child { border-top: 0; }
  .lib-job-main { flex: 1; min-width: 0; display: grid; gap: 4px; }
  .lib-book-head { display: flex; align-items: baseline; gap: 8px; flex-wrap: wrap; min-width: 0; }
  .lib-book-name { overflow-wrap: anywhere; }
  .lib-meter { height: 6px; border: 1px solid var(--border); background: transparent; }
  .lib-meter div { height: 100%; background: var(--accent); }
  @media (max-width: 560px) {
    .lib-job { flex-direction: column; }
  }
</style>
