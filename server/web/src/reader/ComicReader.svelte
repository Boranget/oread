<script>
  import { createEventDispatcher, onMount, onDestroy, tick } from 'svelte';
  import { api, describeFailure, getRole } from '../lib/api.js';
  import BookEditor from '../lib/BookEditor.svelte';
  import { clamp, sibling } from './readerMath.js';
  import { createToastTimer, createProgressSaver, keyAction } from './readerSession.js';
  import { createComicImageCache } from './readerComicImages.js';
  import { createComicController, imageErrorText } from './readerComic.js';
  import { askCollect, confirmLeaveTemp, loadLibraryTier } from './readerLibrary.js';

  export let book; // { bookUrl, sourceId, name, author, bookType }
  const dispatch = createEventDispatcher();
  const isAdmin = getRole() === 'admin';

  // 馆藏层：试读（temp）时顶部显示「入馆」，离开前再询问一次。
  let tier = book.tier || '';
  let collecting = false;
  $: isTemp = tier === 'temp';

  let chapters = [],
    currentPos = -1,
    images = [],
    imgIndex = 0,
    toast = '';
  let tocLoading = true,
    tocError = '',
    chapterLoading = false,
    chapterError = '';
  let imageLoading = false,
    imageError = '',
    currentImg = null;
  let showToc = false,
    showEditor = false,
    editorSaved = false;
  const toastCtl = createToastTimer({ set: (m) => (toast = m), duration: 1800 });
  const progressSaver = createProgressSaver({ save: (p, k) => api.setProgress(p, k) });
  // 阅读模式：单页 / 连续滚动；缩放用 CSS 宽度（不用 transform，兼容老内核）
  let viewMode = 'page';
  let zoom = 1;
  // 单页看图方式：contain=整图、width=适宽（默认，等同旧行为）、free=手动缩放。
  let fitMode = 'width';
  // free 模式的缩放以“原图像素”为 100%，和连续模式按栏宽缩放分开，避免语义混淆。
  let freeZoom = 1;
  let freeZoomUserSet = false;
  let stageEl = null;
  let stageW = 0;
  let stageH = 0;
  let loadedNaturalW = 0;
  let scrollRaf = 0;
  // 连续模式的图片状态：src → { status, objectUrl, error }
  let pageState = {};
  const MODE_KEY = 'boran_comic_mode';
  const FIT_KEY = 'boran_comic_fit';
  const FIT_OPTIONS = [
    { id: 'contain', label: '整图', title: '完整显示整张图片，不裁切；小图不放大' },
    { id: 'width', label: '适宽', title: '按视口宽度铺满，小图会被放大（当前默认，可上下滚动）' },
    { id: 'free', label: '缩放', title: '手动缩放：100% = 原图像素，可调 5%–800%' },
  ];
  // 已下载图片的 objectURL 缓存（单页模式最多 6 张，超出按插入顺序回收，控制内存）
  const blobCache = createComicImageCache();

  const seed = {
    name: book.name || '',
    author: book.author || '',
    intro: book.intro || '',
    coverUrl: book.coverUrl || '',
  };

  $: currentChapter = currentPos >= 0 ? chapters[currentPos] || null : null;
  $: chapterTitle = currentChapter ? currentChapter.title || currentChapter.url : '';
  $: pageText = images.length ? `第 ${imgIndex + 1}/${images.length} 张` : '—';
  $: noPrevChapter = currentPos < 0 || sibling(currentPos, -1, chapters) < 0;
  $: noNextChapter = currentPos < 0 || sibling(currentPos, 1, chapters) < 0;

  // 单页模式的几何：整图按 stage 可视区（扣掉顶部栏）算，缩放以原图为 100%。
  $: headerNaturalW = currentImg ? Number(currentImg.width) || 0 : 0;
  $: imgNaturalW = headerNaturalW || loadedNaturalW;
  $: containH = stageH > 36 ? stageH - 36 : 0;
  $: containBoxStyle = containH > 0 ? `height:${containH}px;` : 'height:100%;';
  $: containStyle =
    containH > 0
      ? `max-width:${Math.max(1, stageW)}px;max-height:${containH}px;`
      : 'max-width:100%;max-height:100%;';
  $: freeBaseW = imgNaturalW > 0 ? imgNaturalW : stageW;
  $: pageImgStyle =
    fitMode === 'free'
      ? freeBaseW > 0
        ? `width:${Math.round(freeBaseW * freeZoom)}px;max-width:none;height:auto;`
        : `width:${Math.round(freeZoom * 100)}%;max-width:none;height:auto;`
      : '';
  $: showFit =
    viewMode === 'page' && images.length > 0 && !tocLoading && !chapterLoading && !chapterError;
  $: showZoom =
    images.length > 0 &&
    !tocLoading &&
    !chapterLoading &&
    !chapterError &&
    (viewMode === 'scroll' || fitMode === 'free');
  $: zoomLabel =
    viewMode === 'page' && fitMode === 'free'
      ? `${Math.round(freeZoom * 100)}%`
      : `${Math.round(zoom * 100)}%`;
  $: zoomMinusDisabled =
    viewMode === 'page' && fitMode === 'free' ? freeZoom <= 0.05 : zoom <= 1;
  $: zoomPlusDisabled = viewMode === 'page' && fitMode === 'free' ? freeZoom >= 8 : zoom >= 3;

  // 当前页在书目录里的相对路径（`oread-img://<book_id>/<href>` 去掉前缀）。
  function currentPageHref() {
    const url = (images[imgIndex] && images[imgIndex].url) || '';
    const m = /^oread-img:\/\/[^/]+\/(.+)$/.exec(url);
    return m ? m[1] : '';
  }

  // ---------- 连续滚动 / 缩放 ----------

  function measureStage() {
    if (!stageEl) return;
    stageW = stageEl.clientWidth || 0;
    stageH = stageEl.clientHeight || 0;
  }

  function onResize() {
    measureStage();
    if (viewMode === 'page' && fitMode === 'free' && !freeZoomUserSet) fitFreeToWidth();
  }

  function setViewMode(mode) {
    if (mode === viewMode) return;
    viewMode = mode;
    try {
      localStorage.setItem(MODE_KEY, mode);
    } catch {
      /* 隐私模式忽略 */
    }
    if (mode === 'page' && fitMode !== 'free') zoom = 1;
    tick().then(() => {
      measureStage();
      if (mode === 'scroll') {
        ensureWindow(imgIndex);
        scrollToPage(imgIndex);
      } else {
        if (stageEl) {
          stageEl.scrollTop = 0;
          stageEl.scrollLeft = 0;
        }
        if (fitMode === 'free' && !freeZoomUserSet) fitFreeToWidth();
      }
    });
    if (mode === 'page' && images.length) {
      // 单页模式复用连续模式已下载的当前页，避免重复回源。
      const src = images[imgIndex] && images[imgIndex].url;
      const rec = src && pageState[src];
      if (src && rec && rec.status === 'ok') {
        blobCache.put(src, rec);
        const next = { ...pageState };
        delete next[src];
        pageState = next;
      }
      clearPageState();
      showImage(imgIndex);
    }
  }

  function setFitMode(mode) {
    if (!FIT_OPTIONS.some((o) => o.id === mode) || mode === fitMode) return;
    fitMode = mode;
    try {
      localStorage.setItem(FIT_KEY, mode);
    } catch {
      /* 隐私模式忽略 */
    }
    if (mode !== 'free') {
      zoom = 1;
    } else {
      freeZoom = 1;
      freeZoomUserSet = false;
    }
    tick().then(() => {
      measureStage();
      if (stageEl) {
        stageEl.scrollTop = 0;
        stageEl.scrollLeft = 0;
      }
      if (mode === 'free') fitFreeToWidth();
    });
  }

  // free 模式进入时先按“适宽”比例显示，但百分比始终相对原图（100% = 原始像素）。
  // 第一次用未出现滚动条时的宽度算，若图片高于视口会出现纵向滚动条、可用宽度变窄，
  // 再按窄后的 clientWidth 校正一次，避免差十几像素导致横向滚动。
  let fitToken = 0;
  async function fitFreeToWidth(naturalW) {
    const measured = Number(naturalW) || 0;
    const base = measured > 0 ? measured : imgNaturalW > 0 ? imgNaturalW : stageW;
    if (!(base > 0) || !stageEl) return;
    const token = ++fitToken;
    const apply = (avail) => {
      if (!(avail > 0)) return;
      freeZoom = clamp(Math.floor((avail / base) * 10000) / 10000, 0.05, 8);
    };
    apply(stageEl.clientWidth || stageW);
    await tick();
    if (token !== fitToken || !stageEl || freeZoomUserSet) return;
    const img = stageEl.querySelector('.cm-img');
    if (!img) return;
    const avail = stageEl.clientWidth;
    if (img.getBoundingClientRect().width > avail + 1) apply(avail);
  }

  function zoomBy(dir) {
    if (viewMode === 'page' && fitMode === 'free') {
      freeZoom = clamp(Math.round((freeZoom + dir * 0.1) * 100) / 100, 0.05, 8);
      freeZoomUserSet = true;
      return;
    }
    zoom = clamp(Math.round((zoom + dir * 0.5) * 2) / 2, 1, 3);
  }

  function zoomOriginal() {
    freeZoom = 1;
    freeZoomUserSet = true;
  }

  function onPageImgLoad(e) {
    const el = e && e.currentTarget;
    if (!el) return;
    const w = Number(el.naturalWidth) || 0;
    if (w > 0) loadedNaturalW = w;
    if (fitMode === 'free' && !freeZoomUserSet) fitFreeToWidth(w);
  }

  const revokeUrl = (url) => {
    try {
      if (url) URL.revokeObjectURL(url);
    } catch {
      /* ignore */
    }
  };

  function clearPageState() {
    for (const rec of Object.values(pageState)) revokeUrl(rec && rec.objectUrl);
    pageState = {};
  }

  function loadScrollPage(i) {
    if (i < 0 || i >= images.length) return;
    const src = images[i].url;
    const st = pageState[src];
    if (st && (st.status === 'loading' || st.status === 'ok')) return;
    const chapterUrl = currentChapter ? currentChapter.url : '';
    pageState = { ...pageState, [src]: { status: 'loading' } };
    api
      .comicImage(book.sourceId || '', src, chapterUrl, book.bookUrl)
      .then((rec) => {
        if (!images.some((im) => im.url === src)) {
          revokeUrl(rec.objectUrl);
          return;
        }
        pageState = {
          ...pageState,
          [src]: { status: 'ok', objectUrl: rec.objectUrl, width: rec.width, height: rec.height },
        };
      })
      .catch((e) => {
        pageState = { ...pageState, [src]: { status: 'error', error: imageErrorText(e) } };
      });
  }

  function retryScrollPage(i) {
    if (i < 0 || i >= images.length) return;
    const src = images[i].url;
    const next = { ...pageState };
    delete next[src];
    pageState = next;
    loadScrollPage(i);
  }

  // 连续模式只保留可视页附近若干张，翻远后回收 objectURL，翻回时按需重取。
  function ensureWindow(center) {
    if (viewMode !== 'scroll') return;
    const from = Math.max(0, center - 1);
    const to = Math.min(images.length - 1, center + 2);
    for (let i = from; i <= to; i++) loadScrollPage(i);
    evictScrollPages(center);
  }

  function evictScrollPages(center) {
    const keepFrom = Math.max(0, center - 3);
    const keepTo = Math.min(images.length - 1, center + 3);
    const keep = new Set(images.slice(keepFrom, keepTo + 1).map((im) => im.url));
    let changed = false;
    const next = {};
    for (const [src, rec] of Object.entries(pageState)) {
      if (keep.has(src) || rec.status !== 'ok') {
        next[src] = rec;
        continue;
      }
      try {
        URL.revokeObjectURL(rec.objectUrl);
      } catch {
        /* ignore */
      }
      changed = true;
    }
    if (changed) pageState = next;
  }

  // 连续模式下的键盘翻页：按页定位而不是走单页加载。
  function scrollPageBy(delta) {
    if (!images.length) return;
    const next = imgIndex + delta;
    if (next < 0) {
      goChapter(-1, 'last');
      return;
    }
    if (next >= images.length) {
      goChapter(1, 'first');
      return;
    }
    imgIndex = next;
    ensureWindow(next);
    scrollToPage(next);
    saveProgress();
  }

  function pageBoxStyle(im) {
    const w = Number(im && im.width) || 0;
    const h = Number(im && im.height) || 0;
    return `padding-bottom:${clamp(w > 0 && h > 0 ? (h / w) * 100 : 140, 20, 400)}%`;
  }

  function scrollToPage(i) {
    const el = stageEl && stageEl.querySelector(`[data-page="${i}"]`);
    if (el) stageEl.scrollTop = el.offsetTop;
  }

  function onStageScroll() {
    if (viewMode !== 'scroll' || !stageEl || scrollRaf) return;
    scrollRaf = requestAnimationFrame(() => {
      scrollRaf = 0;
      if (!stageEl || viewMode !== 'scroll') return;
      const top = stageEl.scrollTop + 40;
      let best = 0;
      const nodes = stageEl.querySelectorAll('[data-page]');
      for (const el of nodes) {
        if (el.offsetTop <= top) best = Number(el.dataset.page) || 0;
      }
      if (best !== imgIndex) {
        imgIndex = best;
        saveProgress();
      }
      ensureWindow(best);
    });
  }

  const rw = (n, get, set) => ({ ['get' + n]: get, ['set' + n]: (v) => set(v) });
  const comic = createComicController({
    api,
    describeFailure,
    book,
    seed,
    tick,
    clamp,
    imageCache: blobCache,
    toast: (m) => toastCtl.show(m),
    progressSaver,
    clearPageState,
    scrollToPage,
    ensureWindow,
    scrollPageBy,
    onClose: () => dispatch('close'),
    // DOM 侧的滚动与缩放由组件实现，编排层只负责发起
    resetStageScroll: () => {
      if (stageEl && viewMode === 'page') { stageEl.scrollTop = 0; stageEl.scrollLeft = 0; }
    },
    ...rw('ViewMode', () => viewMode, (v) => (viewMode = v)),
    ...rw('ChapterLoading', () => chapterLoading, (v) => (chapterLoading = v)),
    ...rw('Chapters', () => chapters, (v) => (chapters = v)),
    ...rw('CurrentPos', () => currentPos, (v) => (currentPos = v)),
    ...rw('Images', () => images, (v) => (images = v)),
    ...rw('ImgIndex', () => imgIndex, (v) => (imgIndex = v)),
    ...rw('TocLoading', () => tocLoading, (v) => (tocLoading = v)),
    ...rw('TocError', () => tocError, (v) => (tocError = v)),
    ...rw('ChapterError', () => chapterError, (v) => (chapterError = v)),
    ...rw('ImageLoading', () => imageLoading, (v) => (imageLoading = v)),
    ...rw('ImageError', () => imageError, (v) => (imageError = v)),
    ...rw('CurrentImg', () => currentImg, (v) => (currentImg = v)),
    ...rw('ShowToc', () => showToc, (v) => (showToc = v)),
    ...rw('Zoom', () => zoom, (v) => (zoom = v)),
    ...rw('FreeZoom', () => freeZoom, (v) => (freeZoom = v)),
    ...rw('FreeZoomUserSet', () => freeZoomUserSet, (v) => (freeZoomUserSet = v)),
    ...rw('LoadedNaturalW', () => loadedNaturalW, (v) => (loadedNaturalW = v)),
  });

  const {
    loadToc, loadChapter, showImage, retryImage, nextPage, prevPage, goChapter, jumpChapter, saveProgress, onPageHide, close,
  } = comic;

  async function loadTier() {
    const t = await loadLibraryTier(api, book.bookUrl);
    if (t) tier = t;
  }

  async function collectNow() {
    if (collecting) return false;
    collecting = true;
    try {
      const ok = await askCollect(api, book, seed, describeFailure);
      if (ok) {
        tier = 'collection';
        toastCtl.show('已入馆，后台开始下载整本');
      }
      return ok;
    } finally {
      collecting = false;
    }
  }

  // 关闭阅读器：试读且是管理员时先问是否入馆。
  let leaving = false;
  async function requestClose() {
    if (leaving) return;
    if (!isTemp || !isAdmin) {
      close();
      return;
    }
    leaving = true;
    try {
      if (await confirmLeaveTemp(api, book, seed, describeFailure)) close();
    } finally {
      leaving = false;
    }
  }

  function onKeydown(e) {
    const action = keyAction(e.key);
    if (!action) return;
    const tag = ((e.target && e.target.tagName) || '').toLowerCase();
    if (['input', 'textarea', 'select'].includes(tag)) return;
    e.preventDefault();
    if (action === 'next') nextPage();
    else if (action === 'prev') prevPage();
    else if (showToc) showToc = false;
    else requestClose();
  }

  onMount(() => {
    try {
      const saved = localStorage.getItem(MODE_KEY);
      if (saved === 'scroll' || saved === 'page') viewMode = saved;
      const savedFit = localStorage.getItem(FIT_KEY);
      if (FIT_OPTIONS.some((o) => o.id === savedFit)) fitMode = savedFit;
    } catch {
      /* 隐私模式忽略 */
    }
    measureStage();
    loadToc();
    loadTier();
    window.addEventListener('keydown', onKeydown);
    window.addEventListener('pagehide', onPageHide);
    window.addEventListener('resize', onResize);
    return () => {
      window.removeEventListener('keydown', onKeydown);
      window.removeEventListener('pagehide', onPageHide);
      window.removeEventListener('resize', onResize);
    };
  });

  onDestroy(() => {
    toastCtl.clear();
    if (scrollRaf) cancelAnimationFrame(scrollRaf);
    clearPageState();
    blobCache.clear();
  });
</script>

<div class="cm-root">
  <div class="cm-top">
    <span class="cm-back" role="button" tabindex="0" on:click={requestClose} on:keydown={(e) => e.key === 'Enter' && requestClose()}>
      ‹ 返回
    </span>
    <span class="cm-title">{book.name || '漫画'} · {chapterTitle}</span>
    {#if isTemp}
      <span class="cm-temp" title="临时缓存：读到哪章缓存哪章，可能被自动清理">试读</span>
    {/if}
    {#if isTemp && !isAdmin}
      <span class="cm-temp-hint">联系管理员入馆</span>
    {/if}
    {#if isTemp && isAdmin}
      <button class="cm-mode cm-collect" on:click={collectNow} disabled={collecting}>
        {collecting ? '入馆中…' : '入馆'}
      </button>
    {/if}
    <button class="cm-mode" on:click={() => setViewMode(viewMode === 'page' ? 'scroll' : 'page')}>
      {viewMode === 'page' ? '连续' : '单页'}
    </button>
  </div>

  <div
    class="cm-stage"
    class:scroll-mode={viewMode === 'scroll'}
    class:fit-contain={viewMode === 'page' && fitMode === 'contain'}
    bind:this={stageEl}
    on:scroll={onStageScroll}
  >
    {#if tocLoading}
      <div class="cm-state">加载目录…</div>
    {:else if tocError}
      <div class="cm-state">
        <div>{tocError}</div>
        <button class="cm-btn" on:click={loadToc}>重试目录</button>
      </div>
    {:else if chapterLoading}
      <div class="cm-state">加载章节…</div>
    {:else if chapterError}
      <div class="cm-state">
        <div>{chapterError}</div>
        <button class="cm-btn" on:click={() => loadChapter(currentPos, 'first')}>重试本章</button>
      </div>
    {:else if viewMode === 'scroll'}
      <div class="cm-pages">
        {#each images as im, i}
          <div class="cm-page" data-page={i} style={`width:${zoom * 100}%`}>
            {#if pageState[im.url]?.status === 'ok'}
              <img
                class="cm-scroll-img"
                src={pageState[im.url].objectUrl}
                alt={`${chapterTitle || '漫画页'} ${i + 1}`}
                style={zoom > 1 ? 'max-width:none;' : ''}
              />
            {:else if pageState[im.url]?.status === 'error'}
              <button class="cm-page-retry" on:click={() => retryScrollPage(i)}>
                第 {i + 1} 张加载失败 · 重试
              </button>
            {:else}
              <div class="cm-page-ph" style={pageBoxStyle(im)}>
                <span>第 {i + 1} 张 · 加载中…</span>
              </div>
            {/if}
          </div>
        {/each}
        <div class="cm-end">
          <button class="cm-btn" disabled={noNextChapter} on:click={() => goChapter(1, 'first')}>
            下一章
          </button>
        </div>
      </div>
    {:else if imageLoading}
      <div class="cm-state">加载第 {imgIndex + 1}/{images.length} 张…</div>
    {:else if imageError}
      <div class="cm-state">
        <div>{imageError}</div>
        <div class="cm-hint">第 {imgIndex + 1}/{images.length} 张</div>
        <button class="cm-btn" on:click={retryImage}>重试这张</button>
        <button class="cm-btn" on:click={nextPage}>跳过这张</button>
      </div>
    {:else if currentImg}
      {#if fitMode === 'contain'}
        <div class="cm-fitbox" style={containBoxStyle}>
          <div class="cm-fitbox-cell">
            <img
              class="cm-img cm-img-contain"
              style={containStyle}
              src={currentImg.objectUrl}
              alt={chapterTitle || '漫画页'}
              on:load={onPageImgLoad}
            />
          </div>
        </div>
      {:else}
        <img
          class="cm-img"
          class:zoomed={fitMode === 'free' && freeZoom > 1}
          style={pageImgStyle || null}
          src={currentImg.objectUrl}
          alt={chapterTitle || '漫画页'}
          on:load={onPageImgLoad}
        />
      {/if}
    {:else}
      <div class="cm-state">暂无图片</div>
    {/if}

    {#if viewMode === 'page'}
      <div
        class="cm-hit cm-hit-prev"
        role="button"
        tabindex="-1"
        aria-label="上一张"
        on:click={prevPage}
      ></div>
      <div
        class="cm-hit cm-hit-next"
        role="button"
        tabindex="-1"
        aria-label="下一张"
        on:click={nextPage}
      ></div>
    {/if}
  </div>

  {#if showFit}
    <div class="cm-fit" role="group" aria-label="看图方式">
      {#each FIT_OPTIONS as opt}
        <button
          class="cm-fitbtn"
          class:active={fitMode === opt.id}
          title={opt.title}
          aria-pressed={fitMode === opt.id}
          on:click={() => setFitMode(opt.id)}>{opt.label}</button
        >
      {/each}
    </div>
  {/if}

  {#if showZoom}
    <div
      class="cm-zoom"
      title={viewMode === 'page' && fitMode === 'free'
        ? '100% = 图片原始像素'
        : '按屏幕宽度缩放'}
    >
      <button class="cm-zbtn" disabled={zoomMinusDisabled} on:click={() => zoomBy(-1)}>−</button>
      <span class="cm-zval">{zoomLabel}</span>
      <button class="cm-zbtn" disabled={zoomPlusDisabled} on:click={() => zoomBy(1)}>＋</button>
      {#if viewMode === 'page' && fitMode === 'free'}
        <button class="cm-zbtn cm-zbtn-wide" on:click={zoomOriginal} title="按图片原始像素显示">
          1:1
        </button>
      {/if}
    </div>
  {/if}

  <div class="cm-bar">
    <span class="cm-count">{pageText}</span>
    <button class="cm-btn" disabled={noPrevChapter} on:click={() => goChapter(-1, 'last')}>上一章</button>
    <button class="cm-btn" disabled={noNextChapter} on:click={() => goChapter(1, 'first')}>下一章</button>
    <button class="cm-btn" on:click={() => (showToc = !showToc)}>目录</button>
    {#if isAdmin && currentChapter}
      <button
        class="cm-btn"
        on:click={() => {
          editorSaved = false;
          showEditor = true;
        }}>编辑</button
      >
    {/if}
    <button class="cm-btn" on:click={close}>退出</button>
  </div>

  {#if showToc}
    <div class="cm-toc">
      <div class="cm-toc-head">
        <span class="cm-toc-title">{book.name || '目录'}</span>
        <button class="cm-btn" on:click={() => (showToc = false)}>关闭</button>
      </div>
      <div class="cm-toc-list">
        {#each chapters as c, i}
          <div
            class="cm-toc-row"
            class:active={i === currentPos}
            class:volume={c.is_volume}
            role="button"
            tabindex="0"
            on:click={() => !c.is_volume && jumpChapter(i)}
            on:keydown={(e) => e.key === 'Enter' && !c.is_volume && jumpChapter(i)}
          >
            {i + 1}. {c.title || c.url}
          </div>
        {/each}
      </div>
    </div>
  {/if}

  {#if toast}
    <div class="cm-toast">{toast}</div>
  {/if}

  {#if showEditor && currentChapter}
    <BookEditor
      bookUrl={book.bookUrl}
      initialTab="content"
      initialChapter={currentChapter.url}
      initialPage={currentPageHref()}
      on:close={() => {
        showEditor = false;
        if (editorSaved && currentPos >= 0) {
          // 保持当前阅读位置：按比例回到原页（换页后页数不变）。
          const ratio = images.length > 1 ? imgIndex / (images.length - 1) : 0;
          loadChapter(currentPos, { ratio });
        }
      }}
      on:saved={() => (editorSaved = true)}
    />
  {/if}
</div>

<style>
  /* 基础布局只用块级 / inline-block / float / position:fixed，
     全程不出现 flex/grid/transform/transition/animation/calc/vw/vh，
     因此 KPW3 墨水屏不会因声明被静默丢弃而错位。 */
  .cm-root { position: fixed; top: 0; right: 0; bottom: 0; left: 0; background: #111; color: #eee; }
  .cm-top {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    height: 36px;
    line-height: 36px;
    padding: 0 10px;
    background: rgba(0, 0, 0, 0.66);
    z-index: 3;
    white-space: nowrap;
    overflow: hidden;
  }
  .cm-back { display: inline-block; margin-right: 10px; padding: 0 6px; cursor: pointer; }
  .cm-title {
    display: inline-block;
    font-size: 13px;
    color: #ddd;
    max-width: 62%;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    vertical-align: top;
  }
  .cm-mode {
    position: absolute;
    right: 8px;
    top: 6px;
    height: 24px;
    line-height: 22px;
    padding: 0 8px;
    font-size: 12px;
    border: 1px solid #555;
    border-radius: 4px;
    background: #333;
    color: #eee;
    cursor: pointer;
  }
  .cm-mode:disabled { opacity: 0.5; }
  .cm-temp {
    display: inline-block;
    margin-left: 6px;
    padding: 0 6px;
    border: 1px solid #d8756b;
    border-radius: 999px;
    color: #e89b92;
    font-size: 11px;
    line-height: 16px;
    vertical-align: top;
    margin-top: 10px;
  }
  .cm-temp-hint {
    display: inline-block;
    margin-left: 6px;
    color: #999;
    font-size: 11px;
    vertical-align: top;
    margin-top: 10px;
  }
  /* 入馆按钮放在模式切换左侧，避免两个绝对定位按钮重叠。 */
  .cm-collect {
    right: 64px;
    color: #f0b3ac;
    border-color: #a3554c;
    font-weight: 600;
  }
  .cm-stage {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 48px;
    left: 0;
    overflow: auto;
    text-align: center;
    z-index: 1;
  }
  .cm-img { display: block; width: 100%; height: auto; margin: 0 auto; }
  .cm-img.zoomed {
    max-width: none;
  }
  .cm-img-contain { width: auto; height: auto; max-width: 100%; max-height: 100%; }
  .cm-fitbox { display: table; width: 100%; }
  .cm-fitbox-cell { display: table-cell; vertical-align: middle; text-align: center; }
  .cm-stage.fit-contain { padding-top: 36px; box-sizing: border-box; overflow: hidden; }
  .cm-stage.scroll-mode {
    text-align: left;
  }
  .cm-pages {
    padding: 40px 0 8px;
  }
  .cm-page { display: block; margin: 0 auto; }
  .cm-scroll-img { display: block; width: 100%; height: auto; }
  .cm-page-ph { position: relative; display: block; width: 100%; background: #1c1c1c; border-bottom: 1px solid #333; }
  .cm-page-ph span {
    position: absolute;
    top: 50%;
    left: 0;
    right: 0;
    margin-top: -9px;
    text-align: center;
    color: #888;
    font-size: 13px;
  }
  .cm-page-retry {
    display: block;
    width: 100%;
    padding: 48px 12px;
    background: #222;
    color: #e88;
    border: 0;
    border-bottom: 1px solid #333;
    font-size: 13px;
    cursor: pointer;
  }
  .cm-end { padding: 16px 0 24px; text-align: center; }
  .cm-fit {
    position: fixed;
    left: 8px;
    bottom: 56px;
    z-index: 3;
    background: rgba(0, 0, 0, 0.66);
    border: 1px solid #555;
    border-radius: 6px;
    padding: 2px;
    white-space: nowrap;
  }
  .cm-fitbtn {
    display: inline-block;
    height: 30px;
    line-height: 28px;
    padding: 0 8px;
    margin: 0 1px;
    font-size: 12px;
    border: 1px solid transparent;
    border-radius: 4px;
    background: transparent;
    color: #ddd;
    cursor: pointer;
    vertical-align: middle;
  }
  .cm-fitbtn.active { background: #eee; color: #111; border-color: #eee; }
  .cm-zoom {
    position: fixed;
    right: 8px;
    bottom: 56px;
    z-index: 3;
    background: rgba(0, 0, 0, 0.66);
    border: 1px solid #555;
    border-radius: 6px;
    padding: 2px 4px;
    white-space: nowrap;
  }
  .cm-zbtn {
    display: inline-block;
    width: 30px;
    height: 30px;
    line-height: 28px;
    padding: 0;
    font-size: 16px;
    border: 1px solid #555;
    border-radius: 4px;
    background: #333;
    color: #eee;
    cursor: pointer;
    vertical-align: middle;
  }
  .cm-zbtn:disabled { opacity: 0.45; cursor: default; }
  .cm-zbtn-wide { width: 40px; font-size: 12px; }
  .cm-zval {
    display: inline-block;
    min-width: 42px;
    text-align: center;
    font-size: 12px;
    color: #ddd;
    vertical-align: middle;
  }
  .cm-state {
    display: block;
    padding: 80px 20px 20px;
    text-align: center;
    color: #ccc;
    font-size: 14px;
    line-height: 1.7;
  }
  .cm-hint { margin: 6px 0 12px; color: #999; font-size: 13px; }
  .cm-hit { position: absolute; top: 0; bottom: 0; z-index: 2; cursor: pointer; }
  .cm-hit-prev { left: 0; width: 50%; }
  .cm-hit-next { left: 50%; right: 0; }
  .cm-bar {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    height: 48px;
    line-height: 48px;
    padding: 0 4px;
    background: rgba(0, 0, 0, 0.8);
    border-top: 1px solid #444;
    text-align: center;
    white-space: nowrap;
    overflow: hidden;
    z-index: 3;
  }
  .cm-count {
    display: inline-block;
    margin: 0 6px;
    font-size: 13px;
    color: #ddd;
    vertical-align: top;
    line-height: 48px;
  }
  .cm-btn {
    display: inline-block;
    margin: 8px 3px;
    padding: 0 8px;
    height: 32px;
    line-height: 30px;
    font-size: 13px;
    border: 1px solid #555;
    border-radius: 4px;
    background: #333;
    color: #eee;
    cursor: pointer;
    vertical-align: top;
  }
  .cm-btn:disabled { opacity: 0.45; cursor: default; }
  .cm-toc {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    left: 0;
    background: #fff;
    color: #111;
    z-index: 4;
    overflow: auto;
  }
  .cm-toc-head {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    height: 44px;
    line-height: 44px;
    padding: 0 10px;
    background: #fff;
    border-bottom: 1px solid #bbb;
    z-index: 5;
    white-space: nowrap;
  }
  .cm-toc-title {
    display: inline-block;
    width: 70%;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    vertical-align: top;
  }
  .cm-toc-list { padding-top: 48px; padding-bottom: 12px; }
  .cm-toc-row { display: block; padding: 10px 12px; border-bottom: 1px solid #ddd; font-size: 14px; cursor: pointer; }
  .cm-toc-row.active { background: #111; color: #fff; }
  .cm-toc-row.volume {
    color: #777;
  }
  .cm-toast {
    position: fixed;
    left: 18%;
    right: 18%;
    bottom: 64px;
    padding: 6px 8px;
    background: #000;
    color: #fff;
    border: 1px solid #666;
    text-align: center;
    font-size: 13px;
    z-index: 5;
  }

  /* 桌面：图片限宽居中；点击热区按 30% / 70% 分（更符合鼠标习惯） */
  :global(html[data-vp='lg']) .cm-img {
    max-width: 960px;
  }
  :global(html[data-vp='lg']) .cm-scroll-img { max-width: 960px; margin: 0 auto; }
  :global(html[data-vp='lg']) .cm-hit-prev {
    width: 30%;
  }
  :global(html[data-vp='lg']) .cm-hit-next {
    left: 30%;
  }

  /* 墨水屏主题：纯黑白（只改配色，不动布局） */
  :global(html[data-theme='eink']) .cm-root { background: #fff; color: #000; }
  :global(html[data-theme='eink']) .cm-top,
  :global(html[data-theme='eink']) .cm-bar,
  :global(html[data-theme='eink']) .cm-toast { background: #fff; color: #000; border-color: #333; }
  :global(html[data-theme='eink']) .cm-title,
  :global(html[data-theme='eink']) .cm-count,
  :global(html[data-theme='eink']) .cm-state,
  :global(html[data-theme='eink']) .cm-hint {
    color: #000;
  }
  :global(html[data-theme='eink']) .cm-mode,
  :global(html[data-theme='eink']) .cm-zbtn { background: #fff; color: #000; border-color: #333; }
  :global(html[data-theme='eink']) .cm-zoom { background: #fff; border-color: #333; }
  :global(html[data-theme='eink']) .cm-zval {
    color: #000;
  }
  :global(html[data-theme='eink']) .cm-fit { background: #fff; border-color: #333; }
  :global(html[data-theme='eink']) .cm-fitbtn {
    color: #000;
  }
  :global(html[data-theme='eink']) .cm-fitbtn.active { background: #000; color: #fff; border-color: #000; }
  :global(html[data-theme='eink']) .cm-page-ph,
  :global(html[data-theme='eink']) .cm-page-retry { background: #fff; color: #000; border-color: #999; }
  :global(html[data-theme='eink']) .cm-page-ph span {
    color: #333;
  }
</style>
