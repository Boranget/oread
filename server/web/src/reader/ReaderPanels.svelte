<script>
  import { createEventDispatcher } from 'svelte';
  import ExportDialog from '../lib/ExportDialog.svelte';
  import BookEditor from '../lib/BookEditor.svelte';
  import ReaderToc from './ReaderToc.svelte';
  import ReaderSettings from './ReaderSettings.svelte';
  import ReaderBookmarks from './ReaderBookmarks.svelte';
  import ReaderSearch from './ReaderSearch.svelte';
  import ReaderJump from './ReaderJump.svelte';

  // 侧栏与弹层的容器：只负责把状态与回调映射到各面板，不持有任何阅读状态。
  export let state = {};
  export let handlers = {};

  const dispatch = createEventDispatcher();
</script>

<ReaderToc
  show={state.showToc}
  chapters={state.chapters}
  currentPos={state.currentPos}
  on:close={() => dispatch('close', 'toc')}
  on:choose={(e) => handlers.choose(e.detail)}
/>

<ReaderSettings
  show={state.showPanel}
  readMode={state.readMode}
  spreadMode={state.spreadMode}
  effFont={state.effFont}
  effLine={state.effLine}
  fontFamily={state.fontFamily}
  theme={state.theme}
  zhMode={state.zhMode}
  isPaged={state.isPaged}
  width={state.width}
  brightness={state.brightness}
  autoOn={state.autoOn}
  autoSpeed={state.autoSpeed}
  canEdit={state.canEdit}
  on:close={() => dispatch('close', 'panel')}
  on:mode={(e) => handlers.mode(e.detail)}
  on:spread={(e) => handlers.spread(e.detail)}
  on:font-step={(e) => handlers.fontStep(e.detail)}
  on:line-step={(e) => handlers.lineStep(e.detail)}
  on:font-family={(e) => handlers.fontFamily(e.detail)}
  on:jump={handlers.jump}
  on:theme={(e) => handlers.theme(e.detail)}
  on:zh={(e) => handlers.zh(e.detail)}
  on:width={(e) => handlers.width(e.detail)}
  on:brightness={(e) => handlers.brightness(e.detail)}
  on:toggle-auto={handlers.toggleAuto}
  on:speed={(e) => handlers.speed(e.detail)}
  on:bookmarks={handlers.bookmarks}
  on:search={handlers.search}
  on:edit={handlers.edit}
/>

<ReaderBookmarks
  bookUrl={state.bookUrl}
  show={state.showBookmarks}
  currentPos={state.currentPos}
  chapterTitle={state.chapterTitle}
  hasContent={state.hasContent}
  getRatio={state.getRatio}
  on:close={() => dispatch('close', 'bookmarks')}
  on:goto={(e) => handlers.gotoBookmark(e.detail)}
  on:toast={(e) => handlers.toast(e.detail)}
/>

<ReaderSearch
  bookUrl={state.bookUrl}
  show={state.showSearch}
  on:close={() => dispatch('close', 'search')}
  on:goto={(e) => handlers.gotoSearch(e.detail)}
/>

<ReaderJump
  show={state.showJump}
  chapters={state.chapters}
  currentPos={state.currentPos}
  getRatio={state.getRatio}
  pageIndex={state.pageIndex}
  pageCount={state.pageCount}
  isPaged={state.isPaged}
  parasCount={state.parasCount}
  on:close={() => dispatch('close', 'jump')}
  on:jump={(e) => handlers.jumpDetail(e.detail)}
/>

{#if state.showExport}
  <ExportDialog
    bookUrl={state.bookUrl}
    name={state.exportName}
    on:close={() => dispatch('close-export')}
  />
{/if}

{#if state.showEditor}
  <BookEditor
    bookUrl={state.bookUrl}
    initialTab="content"
    initialChapter={state.editorChapter}
    on:close={() => dispatch('close-editor')}
    on:saved={() => dispatch('saved')}
  />
{/if}
