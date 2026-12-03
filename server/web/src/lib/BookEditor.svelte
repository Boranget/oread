<script>
  import { createEventDispatcher, onDestroy, onMount } from 'svelte';
  import { api, describeFailure } from './api.js';
  import { confirmDialog } from './dialog.js';
  import BookFileEditor from './BookFileEditor.svelte';

  export let bookUrl = '';
  export let initialTab = 'meta';
  export let initialChapter = '';
  export let initialPage = '';
  const dispatch = createEventDispatcher();

  let loading = true;
  let err = '';
  let notice = '';
  let data = null;
  let kind = 'text';
  let revision = 0;
  let chapters = [];
  let tab = 'meta';
  let initialApplied = false;
  let busy = '';
  let form = emptyForm();

  let chapterRef = '';
  let chapterTitle = '';
  let chapterHtml = '';
  let loadedChapterHtml = '';
  let chapterRevision = 0;
  let chapterLoading = false;
  let chapterLoadSeq = 0;
  let chapterErr = '';
  let chapterDirty = false;
  let chapterEditable = true;
  let chapterUnsupported = [];
  let chapterKey = 0;
  let newChapterTitle = '';
  let structureBusy = '';

  // TipTap 只在打开正文页时按需加载，避免 ~150KB 编辑器进入首屏主包。
  let RichEditor = null;
  let richLoading = false;

  let coverPreview = '';
  let coverHref = '';
  let coverMime = '';
  let coverUrl = '';
  let pageBusy = '';
  let thumbUrls = {};
  let fileDirty = false;

  // 全屏/沉浸：只切换布局，不重建编辑器，已输入未保存的内容保持原样。
  let immersive = false;
  let vvHeight = 0;
  let prevBodyOverflow = '';
  let bodyLocked = false;

  $: selectedChapter = chapters.find((c) => refOf(c) === chapterRef) || null;
  $: if (selectedChapter) loadThumbs();

  // 正文图片预览缓存：key 是「章节 href + 相对 src」，值是 object URL 的 Promise。
  // 模型里始终保存相对地址，这里只负责让管理端能看到图。
  const imagePreviewCache = new Map();
  const ABSOLUTE_IMAGE = /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i;

  onMount(() => {
    load();
    window.addEventListener('keydown', onKey);
    // 移动端软键盘弹出时 visualViewport 会变矮，用它同步全屏高度。
    const vv = typeof window !== 'undefined' ? window.visualViewport : null;
    if (vv) {
      vv.addEventListener('resize', syncViewportHeight);
      vv.addEventListener('scroll', syncViewportHeight);
    }
    return () => {
      window.removeEventListener('keydown', onKey);
      if (vv) {
        vv.removeEventListener('resize', syncViewportHeight);
        vv.removeEventListener('scroll', syncViewportHeight);
      }
      setBodyLock(false);
      clearThumbs();
    };
  });

  onDestroy(() => {
    for (const p of imagePreviewCache.values()) {
      p.then((url) => {
        if (url) URL.revokeObjectURL(url);
      }).catch(() => {});
    }
    imagePreviewCache.clear();
  });

  function onKey(e) {
    if (e.key !== 'Escape') return;
    // 全屏时先退回普通布局，避免一次 Esc 直接关掉编辑面板
    if (immersive) {
      toggleImmersive(false);
      return;
    }
    close();
  }

  function syncViewportHeight() {
    const vv = typeof window !== 'undefined' ? window.visualViewport : null;
    vvHeight = vv ? Math.round(vv.height) : 0;
  }

  function setBodyLock(on) {
    if (typeof document === 'undefined') return;
    // 只恢复自己加上的锁，避免覆盖其他组件的滚动锁
    if (on && !bodyLocked) {
      prevBodyOverflow = document.body.style.overflow;
      document.body.style.overflow = 'hidden';
      bodyLocked = true;
    } else if (!on && bodyLocked) {
      document.body.style.overflow = prevBodyOverflow;
      prevBodyOverflow = '';
      bodyLocked = false;
    }
  }

  function toggleImmersive(next = !immersive) {
    immersive = !!next;
    if (immersive) syncViewportHeight();
    else vvHeight = 0;
    setBodyLock(immersive);
  }

  async function close() {
    if (
      tab === 'files' &&
      fileDirty &&
      !(await confirmDialog({
        message: '文件编辑器里有未保存修改，关闭会丢弃。继续？',
        confirmText: '关闭',
        danger: true,
      }))
    ) {
      return;
    }
    if (
      tab === 'content' &&
      chapterDirty &&
      !(await confirmDialog({
        message: '当前章节有未保存修改，关闭会丢弃。继续？',
        confirmText: '关闭',
        danger: true,
      }))
    ) {
      return;
    }
    dispatch('close');
  }

  async function switchTab(next) {
    if (tab === next) return;
    if (tab === 'files' && next !== 'files' && fileDirty) {
      if (
        !(await confirmDialog({
          message: '文件编辑器里有未保存修改，切换会丢弃。继续？',
          confirmText: '切换',
          danger: true,
        }))
      ) {
        return;
      }
      fileDirty = false;
    }
    if (tab === 'content' && next !== 'content' && chapterDirty) {
      if (
        !(await confirmDialog({
          message: '当前章节有未保存修改，切换会丢弃。继续？',
          confirmText: '切换',
          danger: true,
        }))
      ) {
        return;
      }
      // 丢弃改动：恢复成服务端最后一次返回的内容，避免切回来看到“假的已保存”。
      chapterHtml = loadedChapterHtml;
      chapterDirty = false;
      chapterKey += 1;
    }
    tab = next;
    if (next === 'content') {
      ensureRichEditor();
      // 从「高级文件」切回来时重读当前章：源码保存可能改了正文或修订号。
      if (chapterRef) await selectChapter();
    }
  }

  async function ensureRichEditor() {
    if (RichEditor || richLoading) return RichEditor;
    richLoading = true;
    try {
      RichEditor = (await import('./ChapterRichEditor.svelte')).default;
    } finally {
      richLoading = false;
    }
    return RichEditor;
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

  function fmtBytes(n) {
    const v = Number(n) || 0;
    if (v >= 1024 * 1024) return (v / (1024 * 1024)).toFixed(1) + ' MB';
    if (v >= 1024) return (v / 1024).toFixed(1) + ' KB';
    return v + ' B';
  }

  function splitList(text) {
    return String(text || '')
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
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
      // 重新载入后保留仍在目录里的当前章节。
      if (!chapters.some((c) => refOf(c) === chapterRef)) chapterRef = '';
      // 元数据保存会推进修订号；未改动的正文可直接跟随新修订，避免下一次保存 409。
      if (chapterRef && !chapterDirty) chapterRevision = revision;
      // 首次载入时应用入口参数：从阅读器打开时直接定位到当前章节。
      if (!initialApplied) {
        initialApplied = true;
        if (initialTab === 'content' || initialTab === 'cover' || initialTab === 'files') tab = initialTab;
        if (tab === 'content') ensureRichEditor();
        if (initialChapter && chapters.some((c) => refOf(c) === initialChapter)) {
          chapterRef = initialChapter;
          await selectChapter();
        }
      }
    } catch (e) {
      err = describeFailure(e, '读取编辑信息');
    } finally {
      loading = false;
    }
  }

  function clearThumbs() {
    for (const url of Object.values(thumbUrls)) {
      if (url) URL.revokeObjectURL(url);
    }
    thumbUrls = {};
  }

  async function loadThumbs() {
    if (kind !== 'comic' || !data || !selectedChapter) {
      clearThumbs();
      return;
    }
    const pages = selectedChapter.pages || [];
    const wanted = new Set(pages.map((p) => p.href));
    for (const [href, url] of Object.entries(thumbUrls)) {
      if (!wanted.has(href) && url) URL.revokeObjectURL(url);
    }
    for (const page of pages) {
      if (thumbUrls[page.href]) continue;
      try {
        const res = await api.comicImage('', `oread-img://${data.book_id}/${page.href}`);
        thumbUrls = { ...thumbUrls, [page.href]: res.objectUrl };
      } catch {
        // 缩略图失败不影响换页；文件选择仍然可用。
      }
    }
  }

  function escapeHtml(text) {
    return String(text || '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  function paragraphsToHtml(paragraphs) {
    const list = (paragraphs || []).map((p) => String(p || '').trim()).filter(Boolean);
    return list.length ? list.map((p) => `<p>${escapeHtml(p)}</p>`).join('') : '<p></p>';
  }

  // 章节内相对图片 → oread-img:// 本地代理。解析失败返回空串，编辑器显示占位。
  function resolveEditorImage(src) {
    const raw = String(src || '').trim();
    if (!raw || ABSOLUTE_IMAGE.test(raw)) return Promise.resolve(raw);
    const chapter = chapters.find((c) => refOf(c) === chapterRef);
    if (!chapter || !chapter.href || !data || !data.book_id) return Promise.resolve('');
    const key = `${chapter.href}\u0000${raw}`;
    const cached = imagePreviewCache.get(key);
    if (cached) return cached;
    const pending = (async () => {
      const dir = String(chapter.href).split('/').slice(0, -1);
      const out = dir.slice();
      for (const part of raw.replace(/^\.\//, '').split('/')) {
        if (!part || part === '.') continue;
        if (part === '..') out.pop();
        else out.push(part);
      }
      if (!out.length) return '';
      const href = `OEBPS/${out.join('/')}`;
      const res = await api.comicImage('', `oread-img://${data.book_id}/${href}`);
      return res.objectUrl || '';
    })().catch(() => '');
    imagePreviewCache.set(key, pending);
    return pending;
  }

  // 插图上传：先落盘并登记 OPF，再把返回的相对 src 插进当前章节。
  async function uploadChapterImage({ dataUrl }) {
    const res = await api.addBookChapterImage({
      book_url: bookUrl,
      chapter_url: chapterRef,
      revision: chapterRevision,
      data: dataUrl,
    });
    revision = Number(res.revision) || revision;
    chapterRevision = Math.max(chapterRevision, revision);
    notice = '图片已写入书目录，保存本章后生效';
    return { src: res.src, alt: '' };
  }

  async function selectChapter() {
    const seq = ++chapterLoadSeq;
    chapterLoading = false;
    chapterErr = '';
    chapterHtml = '';
    loadedChapterHtml = '';
    chapterTitle = '';
    chapterDirty = false;
    chapterEditable = true;
    chapterUnsupported = [];
    const c = chapters.find((x) => refOf(x) === chapterRef);
    if (!c) return;
    chapterTitle = c.title || '';
    if (kind === 'comic') return;
    if (c.is_volume) {
      chapterErr = '卷标题没有正文';
      return;
    }
    chapterLoading = true;
    try {
      const res = await api.bookEditChapter(bookUrl, chapterRef);
      // 快速连点章节时只认最后一次请求，避免旧响应覆盖新选择。
      if (seq !== chapterLoadSeq) return;
      chapterRevision = Math.max(chapterRevision, Number(res.revision) || 0);
      chapterTitle = res.title || chapterTitle;
      chapterHtml = res.html || paragraphsToHtml(res.paragraphs);
      loadedChapterHtml = chapterHtml;
      chapterEditable = res.editable !== false;
      chapterUnsupported = res.unsupported || [];
      chapterKey += 1;
      ensureRichEditor();
    } catch (e) {
      if (seq === chapterLoadSeq) chapterErr = describeFailure(e, '读取本章');
    } finally {
      if (seq === chapterLoadSeq) chapterLoading = false;
    }
  }

  async function pickChapter(ref) {
    if (ref === chapterRef) return;
    if (
      chapterDirty &&
      !(await confirmDialog({
        message: '当前章节有未保存修改，切换会丢弃。继续？',
        confirmText: '切换',
        danger: true,
      }))
    ) {
      return;
    }
    chapterRef = ref;
    await selectChapter();
  }

  function onChapterChange(e) {
    chapterHtml = e.detail;
    chapterDirty = chapterHtml !== loadedChapterHtml;
  }

  function applyChapterStructure(res) {
    revision = Number(res.revision) || revision;
    chapterRevision = revision;
    chapters = res.chapters || chapters;
    if (!chapters.some((c) => refOf(c) === chapterRef)) {
      chapterRef = '';
      chapterHtml = '';
      loadedChapterHtml = '';
      chapterDirty = false;
    }
  }

  async function addChapter() {
    chapterErr = '';
    notice = '';
    if (kind !== 'text') return;
    if (
      chapterDirty &&
      !(await confirmDialog({
        message: '当前章节有未保存修改，新增章节会丢弃。继续？',
        confirmText: '新增',
        danger: true,
      }))
    ) {
      return;
    }
    structureBusy = 'create';
    try {
      const res = await api.createBookChapter({
        book_url: bookUrl,
        revision,
        title: newChapterTitle.trim() || '新章节',
        after: chapterRef || undefined,
      });
      applyChapterStructure(res);
      chapterRef = res.ref || '';
      newChapterTitle = '';
      await selectChapter();
      notice = '已新增章节';
      dispatch('saved');
    } catch (e) {
      chapterErr = describeFailure(e, '新增章节');
    } finally {
      structureBusy = '';
    }
  }

  async function deleteChapter(ref) {
    const target = chapters.find((c) => refOf(c) === ref);
    if (!target) return;
    if (
      !(await confirmDialog({
        message: `删除《${target.title}》？正文文件会一并删除，不能撤销。`,
        confirmText: '删除',
        danger: true,
      }))
    ) {
      return;
    }
    if (
      target.is_volume === false &&
      ref === chapterRef &&
      chapterDirty &&
      !(await confirmDialog({
        message: '当前章节有未保存修改，删除会丢弃。继续？',
        confirmText: '删除',
        danger: true,
      }))
    ) {
      return;
    }
    chapterErr = '';
    notice = '';
    structureBusy = 'delete';
    try {
      const res = await api.deleteBookChapter({
        book_url: bookUrl,
        chapter_url: ref,
        revision,
      });
      applyChapterStructure(res);
      if (ref === chapterRef) {
        chapterRef = '';
        chapterHtml = '';
        loadedChapterHtml = '';
        chapterTitle = '';
      }
      notice = '章节已删除';
      dispatch('saved');
    } catch (e) {
      chapterErr = describeFailure(e, '删除章节');
    } finally {
      structureBusy = '';
    }
  }

  async function moveChapter(index, delta) {
    const to = index + delta;
    if (to < 0 || to >= chapters.length) return;
    if (chapterDirty) {
      chapterErr = '请先保存当前章节，再调整章节顺序';
      return;
    }
    const ordered = chapters.slice();
    const [item] = ordered.splice(index, 1);
    ordered.splice(to, 0, item);
    chapterErr = '';
    notice = '';
    structureBusy = 'order';
    try {
      const res = await api.orderBookChapters({
        book_url: bookUrl,
        revision,
        chapter_refs: ordered.map(refOf),
      });
      applyChapterStructure(res);
      notice = '章节顺序已保存';
      dispatch('saved');
    } catch (e) {
      chapterErr = describeFailure(e, '调整章节顺序');
    } finally {
      structureBusy = '';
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
      notice = '元数据已写入书目录';
      dispatch('saved');
    } catch (e) {
      err = describeFailure(e, '保存元数据');
    } finally {
      busy = '';
    }
  }

  async function saveChapter() {
    chapterErr = '';
    notice = '';
    busy = 'chapter';
    const ref = chapterRef;
    const html = chapterHtml;
    try {
      const res = await api.saveBookChapter({
        book_url: bookUrl,
        chapter_url: ref,
        revision: chapterRevision,
        html,
      });
      revision = Number(res.revision) || revision;
      // 保存期间若已切到别的章节，不要把旧章节的“已保存”状态套到新章节上；
      // 但修订号是全书单调递增的，可以安全跟进，避免下一次保存误报冲突。
      chapterRevision = Math.max(chapterRevision, revision);
      if (chapterRef === ref) {
        loadedChapterHtml = html;
        chapterDirty = false;
      }
      notice = '本章正文已保存';
      dispatch('saved');
    } catch (e) {
      chapterErr = describeFailure(e, '保存正文');
      // 修订冲突：重新读一次，避免用户继续在旧内容上编辑。
      if (e && e.status === 409 && chapterRef === ref) await selectChapter();
    } finally {
      busy = '';
    }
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
      coverPreview = thumbUrls[page.href] || '';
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

  async function onPageFile(e, page) {
    const file = e.currentTarget.files && e.currentTarget.files[0];
    e.currentTarget.value = '';
    if (!file) return;
    err = '';
    notice = '';
    pageBusy = page.href;
    try {
      const dataUrl = await readFile(file);
      const res = await api.replaceComicPage({
        book_url: bookUrl,
        chapter_url: chapterRef,
        href: page.href,
        revision,
        mime: mimeOf(dataUrl) || file.type || 'image/jpeg',
        data: dataUrl,
      });
      revision = Number(res.revision) || revision;
      clearThumbs();
      await load();
      notice = '本页已替换';
      dispatch('saved');
    } catch (e) {
      err = describeFailure(e, '替换漫画页');
    } finally {
      pageBusy = '';
    }
  }
</script>

<div
  class="be-overlay"
  class:fs={immersive}
  style={immersive && vvHeight ? `--be-vv-h:${vvHeight}px` : ''}
  role="presentation"
  on:click|self={close}
>
  <div class="be-panel" class:fs={immersive} role="dialog" aria-modal="true" aria-label="编辑馆藏">
    <div class="be-head">
      <b class="be-title">{form.name || bookUrl}</b>
      <span class="badge">{kind === 'comic' ? '漫画' : '文字书'}</span>
      <span class="muted tiny-note">修订 {revision}</span>
      <div class="spacer"></div>
      <button class="ghost" on:click={() => toggleImmersive()} aria-pressed={immersive}>
        {immersive ? '退出全屏' : '全屏'}
      </button>
      <button class="ghost" on:click={close}>关闭</button>
    </div>

    {#if loading}
      <p class="loading">加载中…</p>
    {:else if err && !data}
      <p class="err">{err}</p>
    {:else if data}
      <div class="seg be-tabs">
        <button class:on={tab === 'meta'} on:click={() => switchTab('meta')}>元数据</button>
        <button class:on={tab === 'content'} on:click={() => switchTab('content')}>
          {kind === 'comic' ? '页面' : '正文'}
        </button>
        <button class:on={tab === 'cover'} on:click={() => switchTab('cover')}>封面</button>
        {#if kind === 'text'}
          <button class:on={tab === 'files'} on:click={() => switchTab('files')}>高级文件</button>
        {/if}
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
      {:else if tab === 'content'}
        {#if chapterErr}<p class="err">{chapterErr}</p>{/if}

        {#if kind === 'text'}
          <div class="be-chapters">
            <aside class="be-chapter-side">
              <div class="be-chapter-add">
                <input
                  placeholder="新章节标题"
                  bind:value={newChapterTitle}
                  on:keydown={(e) => {
                    if (e.key === 'Enter') addChapter();
                  }}
                  disabled={!!structureBusy}
                />
                <button on:click={addChapter} disabled={!!structureBusy}>
                  {structureBusy === 'create' ? '新增中…' : '新增'}
                </button>
              </div>
              <ul class="be-chapter-list">
                {#each chapters as c, i}
                  <li class:on={refOf(c) === chapterRef} class:be-volume={c.is_volume}>
                    <button class="be-chapter-pick" on:click={() => pickChapter(refOf(c))}>
                      <span class="be-chapter-no">{i + 1}</span>
                      <span class="be-chapter-name">{c.title}</span>
                      {#if c.is_volume}<span class="badge">卷</span>{/if}
                      {#if !c.cached && !c.is_volume}<span class="muted tiny-note">未缓存</span>{/if}
                    </button>
                    <span class="be-chapter-tools">
                      <button
                        class="ghost"
                        title="上移"
                        aria-label="上移"
                        on:click={() => moveChapter(i, -1)}
                        disabled={i === 0 || !!structureBusy}
                      >↑</button>
                      <button
                        class="ghost"
                        title="下移"
                        aria-label="下移"
                        on:click={() => moveChapter(i, 1)}
                        disabled={i === chapters.length - 1 || !!structureBusy}
                      >↓</button>
                      <button
                        class="ghost"
                        title="删除"
                        aria-label="删除"
                        on:click={() => deleteChapter(refOf(c))}
                        disabled={!!structureBusy || chapters.length <= 1}
                      >×</button>
                    </span>
                  </li>
                {/each}
              </ul>
              <p class="muted tiny-note">↑↓ 调整顺序；顺序保存到 OPF spine，不改文件名。</p>
            </aside>

            <section class="be-chapter-main">
              {#if !chapterRef}
                <p class="muted tiny-note">
                  从左侧选择一章，或输入标题新增。未缓存的章节需要先打开一次或等整本下载完成。
                </p>
              {:else if chapterLoading}
                <p class="muted tiny-note">读取中…</p>
              {:else if selectedChapter && selectedChapter.is_volume}
                <p class="muted tiny-note">{chapterTitle} 是卷标题，没有正文；可在左侧调整顺序或删除。</p>
              {:else}
                <div class="be-chapter-head">
                  <b class="be-chapter-title">{chapterTitle}</b>
                  <span class="muted tiny-note">修订 {chapterRevision}</span>
                  <div class="spacer"></div>
                  <button
                    on:click={saveChapter}
                    disabled={busy === 'chapter' || !chapterDirty || !chapterEditable}
                  >
                    {busy === 'chapter' ? '保存中…' : chapterDirty ? '保存本章' : '已保存'}
                  </button>
                </div>
                {#if !chapterEditable}
                  <p class="be-warn">
                    本章含 {chapterUnsupported.join('、')}，TipTap 编辑器没有对应节点；已切换为只读，
                    请用「高级文件」修改源码，避免保存时结构被拍平。
                  </p>
                {/if}
                <div class="be-editor">
                  {#if !chapterEditable}
                    <div class="be-readonly">{@html chapterHtml}</div>
                  {:else if RichEditor}
                    {#key `${chapterRef}:${chapterKey}`}
                      <svelte:component
                        this={RichEditor}
                        html={chapterHtml}
                        disabled={!chapterEditable}
                        resolveImage={resolveEditorImage}
                        uploadImage={uploadChapterImage}
                        on:change={onChapterChange}
                      />
                    {/key}
                  {:else}
                    <p class="muted tiny-note">编辑器加载中…</p>
                  {/if}
                </div>
                <p class="muted tiny-note">
                  支持段落、标题、列表、代码块、分隔线与插图（JPEG / WebP）；内联加粗/斜体会在保存时拍平为纯文本。
                </p>
              {/if}
            </section>
          </div>
        {:else}
          <div class="be-row">
            <select bind:value={chapterRef} on:change={selectChapter}>
              <option value="">选择章节…</option>
              {#each chapters.filter((c) => !c.is_volume) as c}
                <option value={refOf(c)}>{c.title}{c.cached ? '' : '（未缓存）'}</option>
              {/each}
            </select>
            <button class="ghost" on:click={selectChapter} disabled={!chapterRef || chapterLoading}>
              {chapterLoading ? '读取中…' : '读取'}
            </button>
          </div>

          {#if selectedChapter}
            <p class="muted tiny-note">{selectedChapter.title} · {selectedChapter.pages.length} 页 · 只接受 JPEG / WebP</p>
            <div class="be-pages">
              {#each selectedChapter.pages as page, i}
                <div class="be-page" class:be-page-current={initialPage && page.href === initialPage}>
                  {#if thumbUrls[page.href]}
                    <img src={thumbUrls[page.href]} alt={`第 ${i + 1} 页`} />
                  {:else}
                    <div class="be-page-ph">第 {i + 1} 页</div>
                  {/if}
                  <div class="muted tiny-note">
                    {page.width && page.height ? `${page.width}×${page.height} · ` : ''}{fmtBytes(page.bytes)}
                  </div>
                  <label class="be-file">
                    {pageBusy === page.href ? '替换中…' : '替换'}
                    <input
                      type="file"
                      accept="image/jpeg,image/webp"
                      disabled={pageBusy === page.href}
                      on:change={(e) => onPageFile(e, page)}
                    />
                  </label>
                </div>
              {/each}
            </div>
          {:else}
            <p class="muted tiny-note">先选择一话，再逐页替换。</p>
          {/if}
        {/if}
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
            <select bind:value={chapterRef} on:change={selectChapter}>
              <option value="">选择章节…</option>
              {#each chapters.filter((c) => !c.is_volume) as c}
                <option value={refOf(c)}>{c.title}{c.cached ? '' : '（未缓存）'}</option>
              {/each}
            </select>
          </div>
          {#if selectedChapter}
            <div class="be-pages">
              {#each selectedChapter.pages as page, i}
                <div class="be-page" class:be-page-current={coverHref === page.href}>
                  {#if thumbUrls[page.href]}
                    <img src={thumbUrls[page.href]} alt={`第 ${i + 1} 页`} />
                  {:else}
                    <div class="be-page-ph">第 {i + 1} 页</div>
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
      {:else if tab === 'files'}
        <p class="muted tiny-note">
          源码 / 文件编辑只保留给高级场景：改 CSS、修 OPF、跨文件替换与 Check book。日常改正文请用「正文」。
        </p>
        <BookFileEditor
          bookUrl={bookUrl}
          {revision}
          on:revision={(e) => (revision = e.detail)}
          on:dirty={(e) => (fileDirty = e.detail)}
          on:saved={() => dispatch('saved')}
        />
      {/if}
    {/if}
  </div>
</div>

<style>
  .be-overlay {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 50;
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding: 20px 12px;
    overflow: auto;
    background: rgba(0, 0, 0, 0.45);
  }
  .be-panel {
    width: min(1180px, 100%);
    padding: 14px 16px 18px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--card, #fff);
    color: inherit;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.18);
  }
  .be-editor { min-width: 0; }

  /* 全屏 / 沉浸：铺满视口，只切布局不做动画（墨水屏与低端设备友好） */
  .be-overlay.fs {
    top: 0;
    right: auto;
    bottom: auto;
    left: 0;
    width: 100%;
    height: var(--be-vv-h, 100dvh);
    padding: 0;
    overflow: hidden;
    background: var(--card, #fff);
  }
  .be-panel.fs {
    display: flex;
    flex-direction: column;
    box-sizing: border-box;
    width: 100%;
    max-width: none;
    height: 100%;
    /* 安全区：刘海屏 / 横屏缺口 / 底部手势条 */
    padding: env(safe-area-inset-top) calc(16px + env(safe-area-inset-right))
      calc(8px + env(safe-area-inset-bottom)) calc(16px + env(safe-area-inset-left));
    border: 0;
    border-radius: 0;
    box-shadow: none;
    overflow: auto;
    overscroll-behavior: contain;
  }
  .be-panel.fs .be-head {
    flex: none;
    margin: 0;
    padding: 10px 0;
    border-bottom: 1px solid var(--border);
  }
  .be-panel.fs .be-tabs {
    flex: none;
    margin: 10px 0 8px;
  }
  /* 正文页：章节栏与编辑器吃满剩余高度，其余页签保持整页滚动 */
  .be-panel.fs .be-chapters {
    flex: 1 1 auto;
    grid-template-columns: minmax(220px, 300px) minmax(0, 1fr);
    align-items: stretch;
    min-height: 0;
    margin-top: 0;
  }
  .be-panel.fs .be-chapter-side {
    display: flex;
    flex-direction: column;
    min-height: 0;
    margin-top: 8px;
    overflow: hidden;
  }
  .be-panel.fs .be-chapter-add { flex: none; }
  .be-panel.fs .be-chapter-list {
    flex: 1 1 auto;
    min-height: 0;
    max-height: none;
    overflow: auto;
  }
  .be-panel.fs .be-chapter-main {
    display: flex;
    flex-direction: column;
    min-height: 0;
    margin-top: 8px;
  }
  .be-panel.fs .be-editor {
    display: flex;
    flex-direction: column;
    flex: 1 1 auto;
    min-height: 0;
  }
  /* 正文编辑器在父组件里改为可伸缩，去掉固定的 62vh 高度上限 */
  .be-panel.fs .be-editor :global(.rt) {
    display: flex;
    flex-direction: column;
    flex: 1 1 auto;
    min-height: 0;
  }
  .be-panel.fs .be-editor :global(.rt-host) {
    flex: 1 1 auto;
    min-height: 0;
    max-height: none;
  }
  .be-panel.fs .be-editor .be-readonly {
    flex: 1 1 auto;
    min-height: 0;
    max-height: none;
  }
  .be-head {
    display: flex;
    align-items: baseline;
    gap: 8px;
    flex-wrap: wrap;
    margin-bottom: 8px;
  }
  .be-title {
    overflow-wrap: anywhere;
  }
  .be-tabs {
    margin: 8px 0 12px;
  }
  .be-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
    gap: 10px 12px;
  }
  .be-field {
    display: grid;
    gap: 4px;
    min-width: 0;
  }
  .be-field > span {
    font-size: 12px;
    color: var(--muted);
  }
  .be-field input,
  .be-field textarea {
    width: 100%;
    box-sizing: border-box;
  }
  .be-wide {
    grid-column: 1 / -1;
  }
  .be-chapters {
    display: grid;
    grid-template-columns: minmax(230px, 300px) minmax(0, 1fr);
    gap: 12px;
    align-items: start;
    margin-top: 4px;
  }
  .be-chapter-side {
    min-width: 0;
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 8px;
  }
  .be-chapter-add {
    display: flex;
    gap: 6px;
    margin-bottom: 8px;
  }
  .be-chapter-add input {
    flex: 1;
    min-width: 0;
  }
  .be-chapter-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 2px;
    max-height: 480px;
    overflow: auto;
  }
  .be-chapter-list li {
    display: flex;
    align-items: center;
    gap: 2px;
    border-radius: 4px;
    min-width: 0;
  }
  .be-chapter-list li.on {
    background: rgba(59, 130, 246, 0.14);
  }
  .be-chapter-pick {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    border: 0;
    background: transparent;
    color: inherit;
    text-align: left;
    cursor: pointer;
    font-size: 13px;
  }
  .be-chapter-no {
    flex: none;
    width: 2em;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    text-align: right;
  }
  .be-chapter-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .be-volume .be-chapter-name {
    font-weight: 600;
  }
  .be-chapter-tools {
    display: inline-flex;
    flex: none;
    gap: 0;
  }
  .be-chapter-tools button {
    padding: 1px 5px;
    font-size: 12px;
    line-height: 1.4;
  }
  .be-chapter-main {
    min-width: 0;
  }
  .be-chapter-head {
    display: flex;
    align-items: baseline;
    gap: 8px;
    flex-wrap: wrap;
    margin-bottom: 6px;
  }
  .be-chapter-title {
    overflow-wrap: anywhere;
  }
  .be-warn {
    margin: 0 0 8px;
    padding: 8px 10px;
    border: 1px solid rgba(217, 119, 6, 0.4);
    border-radius: 6px;
    background: rgba(217, 119, 6, 0.1);
    font-size: 12px;
    line-height: 1.6;
  }
  .be-readonly {
    min-height: 360px;
    max-height: 62vh;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 12px 14px;
    line-height: 1.75;
    font-size: 15px;
    background: var(--card, #fff);
    opacity: 0.9;
  }
  .be-readonly :global(p) {
    margin: 0.5em 0;
  }
  .be-readonly :global(h2) {
    font-size: 1.35em;
    margin: 0.9em 0 0.4em;
  }
  .be-readonly :global(h3) {
    font-size: 1.15em;
    margin: 0.8em 0 0.35em;
  }
  .be-readonly :global(img) {
    max-width: 100%;
    display: block;
    margin: 0.6em auto;
  }
  .be-readonly :global(table) {
    border-collapse: collapse;
    margin: 0.6em 0;
  }
  .be-readonly :global(td),
  .be-readonly :global(th) {
    border: 1px solid var(--border);
    padding: 3px 6px;
  }
  @media (max-width: 860px) {
    .be-chapters {
      grid-template-columns: minmax(0, 1fr);
    }
    .be-chapter-list {
      max-height: 220px;
    }
    /* 全屏时移动端上下分栏：章节栏固定占比，正文编辑器吃满剩余高度 */
    .be-panel.fs {
      padding-left: calc(12px + env(safe-area-inset-left));
      padding-right: calc(12px + env(safe-area-inset-right));
    }
    .be-panel.fs .be-head { padding: 8px 0; }
    .be-panel.fs .be-tabs { margin: 8px 0 6px; }
    .be-panel.fs .be-chapters {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: minmax(0, 32%) minmax(0, 68%);
      gap: 8px;
    }
    .be-panel.fs .be-chapter-side { margin-top: 0; }
    .be-panel.fs .be-chapter-main { margin-top: 0; }
    /* 章节栏里的操作提示在沉浸模式下让位给列表 */
    .be-panel.fs .be-chapter-side > .tiny-note { display: none; }
  }
  .be-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin: 8px 0;
  }
  .be-row select {
    flex: 1;
    min-width: 180px;
  }
  .be-row input[type='url'] {
    flex: 1;
    min-width: 220px;
  }
  .be-actions {
    display: flex;
    justify-content: flex-end;
    margin-top: 10px;
  }
  .be-cover {
    max-width: 220px;
    max-height: 320px;
    border: 1px solid var(--border);
    margin: 8px 0;
  }
  .be-pages {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(130px, 1fr));
    gap: 10px;
    margin-top: 10px;
  }
  .be-page {
    display: grid;
    gap: 4px;
    justify-items: start;
    padding: 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    min-width: 0;
  }
  .be-page-current {
    border-color: var(--accent, #3b82f6);
    box-shadow: 0 0 0 2px var(--accent, #3b82f6);
  }
  .be-page img {
    max-width: 100%;
    max-height: 180px;
    border: 1px solid var(--border);
  }
  .be-page-ph {
    width: 100%;
    padding: 24px 0;
    text-align: center;
    border: 1px dashed var(--border);
    color: var(--muted);
  }
  .be-file {
    position: relative;
    display: inline-block;
    padding: 3px 10px;
    border: 1px solid var(--border);
    border-radius: 4px;
    cursor: pointer;
    font-size: 13px;
  }
  .be-file input {
    position: absolute;
    top: 0;
    left: 0;
    width: 100%;
    height: 100%;
    opacity: 0;
    cursor: pointer;
  }
</style>
