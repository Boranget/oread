<script>
  // 书籍信息编辑：只保留元数据与封面。正文、文件、章节结构等高级编辑已下线，
  // 需要改正文/排版时走书详情的「修复」工作台。
  import { createEventDispatcher, onMount } from 'svelte';
  import { api, describeFailure } from './api.js';

  export let bookUrl = '';

  const dispatch = createEventDispatcher();

  let loading = true;
  let err = '';
  let notice = '';
  let busy = '';
  let data = null;
  let kind = 'text';
  let revision = 0;
  let chapters = [];
  let tab = 'meta';
  let form = emptyForm();

  let coverPreview = '';
  let coverHref = '';
  let coverMime = '';
  let coverUrl = '';
  let comicChapterRef = '';
  let thumbs = {};

  $: selectedComicChapter = chapters.find((c) => refOf(c) === comicChapterRef) || null;

  onMount(() => {
    load();
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  function onKey(e) {
    if (e.key === 'Escape') close();
  }

  function close() {
    dispatch('close');
  }

  function emptyForm() {
    return {
      name: '',
      author: '',
      intro: '',
      language: '',
      publisher: '',
      pubdate: '',
      series_name: '',
      series_index: '',
      subjects: '',
      isbn: '',
    };
  }

  function refOf(c) {
    return c.url || `local:${bookUrl}#${c.id}`;
  }

  function splitList(text) {
    return String(text || '')
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
  }

  function readFile(file) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result || ''));
      reader.onerror = () => reject(reader.error || new Error('读取文件失败'));
      reader.readAsDataURL(file);
    });
  }

  function mimeOf(dataUrl) {
    const m = /^data:([^;,]+)[;,]/.exec(String(dataUrl || ''));
    return m ? m[1] : '';
  }

  async function load() {
    loading = true;
    err = '';
    try {
      const res = await api.bookEdit(bookUrl);
      data = res;
      kind = res.kind === 'comic' ? 'comic' : 'text';
      revision = Number(res.revision) || 0;
      chapters = res.chapters || [];
      const m = res.meta || {};
      form = {
        name: m.title || '',
        author: m.author || '',
        intro: m.description || '',
        language: m.language || '',
        publisher: m.publisher || '',
        pubdate: m.pubdate || '',
        series_name: m.series || '',
        series_index: m.series_index == null ? '' : String(m.series_index),
        subjects: (m.subjects || []).join(', '),
        isbn: m.isbn || '',
      };
      coverHref = res.cover ? res.cover.href : '';
      coverPreview = res.cover && res.cover.data_url ? res.cover.data_url : '';
      coverMime = res.cover && res.cover.media_type ? res.cover.media_type : '';
      if (kind === 'comic' && coverHref && !coverPreview) {
        coverPreview = await pageThumb(coverHref);
      }
      if (!chapters.some((c) => refOf(c) === comicChapterRef)) {
        comicChapterRef = '';
        clearThumbs();
      }
    } catch (e) {
      err = describeFailure(e, '读取书籍信息');
    } finally {
      loading = false;
    }
  }

  function clearThumbs() {
    for (const url of Object.values(thumbs)) {
      if (url) URL.revokeObjectURL(url);
    }
    thumbs = {};
  }

  async function pageThumb(href) {
    if (thumbs[href]) return thumbs[href];
    try {
      const res = await api.comicImage('', `oread-img://${data.book_id}/${href}`);
      thumbs = { ...thumbs, [href]: res.objectUrl };
      return res.objectUrl || '';
    } catch {
      return '';
    }
  }

  async function pickComicChapter() {
    clearThumbs();
    if (!selectedComicChapter) return;
    for (const page of selectedComicChapter.pages || []) {
      await pageThumb(page.href);
    }
  }

  async function saveMeta() {
    err = '';
    notice = '';
    const rawIndex = String(form.series_index || '').trim();
    const index = rawIndex === '' ? null : Number(rawIndex);
    if (index != null && (!Number.isFinite(index) || index < 0)) {
      err = '系列序号必须是非负数';
      return;
    }
    busy = 'meta';
    try {
      await api.saveLibraryBookMeta({
        book_url: bookUrl,
        name: form.name,
        author: form.author,
        intro: form.intro,
        language: form.language,
        publisher: form.publisher,
        pubdate: form.pubdate,
        series_name: form.series_name,
        series_index: index,
        tags: splitList(form.subjects),
        identifiers: form.isbn.trim()
          ? [{ scheme: 'isbn', value: form.isbn.trim() }]
          : [],
      });
      await load();
      notice = '书籍信息已保存';
      dispatch('saved');
    } catch (e) {
      err = describeFailure(e, '保存书籍信息');
    } finally {
      busy = '';
    }
  }

  async function onCoverFile(e) {
    const file = e.currentTarget.files && e.currentTarget.files[0];
    e.currentTarget.value = '';
    if (!file) return;
    coverPreview = await readFile(file);
    coverMime = mimeOf(coverPreview) || file.type || '';
  }

  async function saveCover() {
    if (!coverPreview) return;
    err = '';
    notice = '';
    busy = 'cover';
    try {
      const res = await api.saveBookCover({
        book_url: bookUrl,
        revision,
        mime: coverMime || mimeOf(coverPreview) || 'image/jpeg',
        data: coverPreview,
      });
      revision = Number(res.revision) || revision;
      if (res.cover && res.cover.href) coverHref = res.cover.href;
      await load();
      notice = '封面已替换';
      dispatch('saved');
    } catch (e) {
      err = describeFailure(e, '替换封面');
    } finally {
      busy = '';
    }
  }

  async function saveCoverFromUrl() {
    const url = coverUrl.trim();
    if (!url) {
      err = '请填写图片网络地址';
      return;
    }
    err = '';
    notice = '';
    busy = 'cover-url';
    try {
      const res = await api.saveBookCover({ book_url: bookUrl, revision, url });
      revision = Number(res.revision) || revision;
      if (res.cover && res.cover.href) coverHref = res.cover.href;
      await load();
      coverUrl = '';
      notice = '封面已从网络地址替换';
      dispatch('saved');
    } catch (e) {
      err = describeFailure(e, '下载并替换封面');
    } finally {
      busy = '';
    }
  }

  async function pickComicCover(page) {
    if (!page || !page.href || busy === 'comic-cover') return;
    err = '';
    notice = '';
    busy = 'comic-cover';
    try {
      const res = await api.saveComicCover({
        book_url: bookUrl,
        revision,
        href: page.href,
      });
      revision = Number(res.revision) || revision;
      coverHref = page.href;
      coverPreview = thumbs[page.href] || '';
      coverMime = page.mime || 'image/jpeg';
      notice = '封面已更新';
      dispatch('saved');
      await load();
    } catch (e) {
      err = describeFailure(e, '选择封面');
    } finally {
      busy = '';
    }
  }
</script>

<div class="modal-mask">
  <div class="modal be-panel" role="dialog" aria-modal="true" aria-label="编辑书籍信息">
    <div class="be-head">
      <b class="be-title">{form.name || bookUrl}</b>
      <span class="badge">{kind === 'comic' ? '漫画' : '文字书'}</span>
      <span class="muted tiny-note">修订 {revision}</span>
      <div class="spacer"></div>
      <button class="ghost" on:click={close}>关闭</button>
    </div>

    {#if loading}
      <p class="loading">加载中…</p>
    {:else if err && !data}
      <p class="err">{err}</p>
    {:else if data}
      <div class="seg be-tabs">
        <button class:on={tab === 'meta'} on:click={() => (tab = 'meta')}>元数据</button>
        <button class:on={tab === 'cover'} on:click={() => (tab = 'cover')}>封面</button>
      </div>

      {#if err}<p class="err">{err}</p>{/if}
      {#if notice}<p class="ok-line">{notice}</p>{/if}

      {#if tab === 'meta'}
        <div class="be-grid">
          <label class="be-field be-wide">
            <span>书名</span>
            <input bind:value={form.name} />
          </label>
          <label class="be-field">
            <span>作者</span>
            <input bind:value={form.author} />
          </label>
          <label class="be-field">
            <span>语言</span>
            <input bind:value={form.language} placeholder="zh" />
          </label>
          <label class="be-field">
            <span>出版社</span>
            <input bind:value={form.publisher} />
          </label>
          <label class="be-field">
            <span>出版日期</span>
            <input bind:value={form.pubdate} placeholder="YYYY-MM-DD" />
          </label>
          <label class="be-field">
            <span>系列</span>
            <input bind:value={form.series_name} />
          </label>
          <label class="be-field">
            <span>系列序号</span>
            <input bind:value={form.series_index} inputmode="decimal" />
          </label>
          <label class="be-field">
            <span>ISBN</span>
            <input bind:value={form.isbn} />
          </label>
          <label class="be-field be-wide">
            <span>标签（逗号分隔）</span>
            <input bind:value={form.subjects} />
          </label>
          <label class="be-field be-wide">
            <span>简介</span>
            <textarea rows="5" bind:value={form.intro}></textarea>
          </label>
        </div>
        <div class="be-actions">
          <button on:click={saveMeta} disabled={busy === 'meta'}>
            {busy === 'meta' ? '保存中…' : '保存元数据'}
          </button>
        </div>
      {:else if tab === 'cover'}
        {#if coverPreview}
          <img class="be-cover" src={coverPreview} alt="封面预览" />
        {:else}
          <p class="muted tiny-note">当前没有封面。</p>
        {/if}
        {#if kind === 'text'}
          {#if coverHref}<p class="muted tiny-note">文件：OEBPS/{coverHref}</p>{/if}
          <div class="be-row">
            <input type="file" accept="image/jpeg,image/webp" on:change={onCoverFile} />
          </div>
          <div class="be-actions">
            <button on:click={saveCover} disabled={!coverPreview || busy === 'cover'}>
              {busy === 'cover' ? '保存中…' : '保存封面'}
            </button>
          </div>
          <div class="be-row">
            <input
              type="url"
              placeholder="https://example.com/cover.jpg"
              bind:value={coverUrl}
              disabled={busy === 'cover-url'}
            />
            <button
              on:click={saveCoverFromUrl}
              disabled={!coverUrl.trim() || busy === 'cover-url'}
            >
              {busy === 'cover-url' ? '下载中…' : '从网络地址保存'}
            </button>
          </div>
          <p class="muted tiny-note">
            只接受 JPEG / WebP；也可以填图片直链，由服务端下载后写入书目录的 content.opf，馆藏列表会立即使用新封面。
          </p>
        {:else}
          <p class="muted tiny-note">
            {coverHref ? `文件：${coverHref}（书根目录）` : '当前没有封面；可以从章节页里选一页。'}
          </p>
          <div class="be-row">
            <select bind:value={comicChapterRef} on:change={pickComicChapter}>
              <option value="">选择章节…</option>
              {#each chapters.filter((c) => !c.is_volume) as c}
                <option value={refOf(c)}>{c.title}</option>
              {/each}
            </select>
          </div>
          {#if selectedComicChapter}
            <div class="be-pages">
              {#each selectedComicChapter.pages || [] as page}
                <div class="be-page" class:be-page-current={coverHref === page.href}>
                  {#if thumbs[page.href]}
                    <img src={thumbs[page.href]} alt={page.href} />
                  {:else}
                    <div class="be-page-ph">{page.href}</div>
                  {/if}
                  <div class="be-actions">
                    <button
                      class="ghost"
                      disabled={busy === 'comic-cover' || coverHref === page.href}
                      on:click={() => pickComicCover(page)}
                    >
                      {coverHref === page.href
                        ? '当前封面'
                        : busy === 'comic-cover'
                          ? '设置中…'
                          : '设为封面'}
                    </button>
                  </div>
                </div>
              {/each}
            </div>
          {:else}
            <p class="muted tiny-note">先选择一话，再从页里选封面。</p>
          {/if}
          <p class="muted tiny-note">
            漫画封面只记录在 oread.json，并同步写入 ComicInfo.xml 的 FrontCover；导出 CBZ 时作为第一页。
          </p>
        {/if}
      {/if}
    {/if}
  </div>
</div>

<style>
  .be-panel {
    max-width: 820px;
    max-height: 88vh;
    overflow-y: auto;
  }
  .be-head {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-bottom: 10px;
  }
  .be-title {
    font-size: 15px;
    overflow-wrap: anywhere;
  }
  .be-tabs { margin-bottom: 12px; }
  .be-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 10px 12px;
  }
  .be-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 13px;
  }
  .be-field.be-wide { grid-column: 1 / -1; }
  .be-field input,
  .be-field textarea {
    width: 100%;
    box-sizing: border-box;
  }
  .be-actions {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 8px;
  }
  .be-row {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 10px;
  }
  .be-cover {
    display: block;
    max-width: 220px;
    max-height: 300px;
    margin: 8px 0;
    border-radius: 6px;
    object-fit: contain;
  }
  .be-pages {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(130px, 1fr));
    gap: 10px;
    margin-top: 10px;
    max-height: 50vh;
    overflow-y: auto;
  }
  .be-page {
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 6px;
  }
  .be-page-current { border-color: var(--accent); }
  .be-page img {
    width: 100%;
    height: 160px;
    object-fit: contain;
  }
  .be-page-ph {
    display: flex;
    align-items: center;
    justify-content: center;
    height: 160px;
    font-size: 11px;
    color: var(--muted);
    overflow-wrap: anywhere;
    padding: 4px;
    text-align: center;
  }
</style>
