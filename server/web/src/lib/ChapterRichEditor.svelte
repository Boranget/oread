<script>
  import { createEventDispatcher, onMount, onDestroy } from 'svelte';
  import { Editor } from '@tiptap/core';
  import StarterKit from '@tiptap/starter-kit';
  import Image from '@tiptap/extension-image';
  import Placeholder from '@tiptap/extension-placeholder';

  /** 初始 HTML 片段。切换章节时由父组件用 keyed block 重建。 */
  export let html = '';
  export let disabled = false;

  const dispatch = createEventDispatcher();

  let host = null;
  let editor = null;
  let ready = false;
  let active = {};

  onMount(() => {
    if (!host) return;
    editor = new Editor({
      element: host,
      editable: !disabled,
      content: html || '<p></p>',
      extensions: [
        StarterKit.configure({
          // 保留原书所有标题层级；工具栏只暴露 H2/H3，避免打开旧书再保存时把 H1 拍平。
          heading: { levels: [1, 2, 3, 4, 5, 6] },
          // 书籍正文模型目前是“块级语义”，内联标记会在服务端被拍平；
          // 这里直接关掉，避免用户做了加粗/斜体却看不到落盘效果。
          bold: false,
          italic: false,
          strike: false,
          underline: false,
          code: false,
          link: false,
          blockquote: false,
          // 归一化模型没有“段内换行”：<br> 会被服务端折叠成空格，直接关掉避免误导。
          hardBreak: false,
        }),
        Image.configure({ inline: false, allowBase64: false }),
        Placeholder.configure({ placeholder: '开始写作，或从左侧选择章节…' }),
      ],
      editorProps: {
        attributes: { class: 'be-prose', spellcheck: 'true' },
      },
      onUpdate: ({ editor: e }) => {
        syncActive(e);
        dispatch('change', e.getHTML());
      },
      onSelectionUpdate: ({ editor: e }) => syncActive(e),
      onTransaction: ({ editor: e }) => syncActive(e),
    });
    ready = true;
    syncActive(editor);
  });

  onDestroy(() => {
    if (editor) editor.destroy();
    editor = null;
  });

  $: if (editor && editor.isEditable === disabled) {
    editor.setEditable(!disabled);
  }

  function syncActive(e) {
    if (!e) return;
    active = {
      paragraph: e.isActive('paragraph'),
      h2: e.isActive('heading', { level: 2 }),
      h3: e.isActive('heading', { level: 3 }),
      bullet: e.isActive('bulletList'),
      ordered: e.isActive('orderedList'),
      code: e.isActive('codeBlock'),
    };
  }

  function run(fn) {
    if (!editor || disabled) return;
    fn(editor.chain().focus()).run();
    syncActive(editor);
  }

  function setParagraph() {
    run((c) => c.setParagraph());
  }
  function setHeading(level) {
    run((c) => c.toggleHeading({ level }));
  }
  function toggleBullet() {
    run((c) => c.toggleBulletList());
  }
  function toggleOrdered() {
    run((c) => c.toggleOrderedList());
  }
  function toggleCode() {
    run((c) => c.toggleCodeBlock());
  }
  function insertRule() {
    run((c) => c.setHorizontalRule());
  }
  function undo() {
    run((c) => c.undo());
  }
  function redo() {
    run((c) => c.redo());
  }
</script>

<div class="rt">
  <div class="rt-bar" role="toolbar" aria-label="正文格式">
    <button type="button" class:on={active.paragraph} on:click={setParagraph} disabled={disabled}>
      正文
    </button>
    <button type="button" class:on={active.h2} on:click={() => setHeading(2)} disabled={disabled}>
      标题 2
    </button>
    <button type="button" class:on={active.h3} on:click={() => setHeading(3)} disabled={disabled}>
      标题 3
    </button>
    <span class="rt-sep"></span>
    <button type="button" class:on={active.bullet} on:click={toggleBullet} disabled={disabled}>
      项目符号
    </button>
    <button type="button" class:on={active.ordered} on:click={toggleOrdered} disabled={disabled}>
      编号
    </button>
    <button type="button" class:on={active.code} on:click={toggleCode} disabled={disabled}>
      代码块
    </button>
    <button type="button" on:click={insertRule} disabled={disabled}>分隔线</button>
    <div class="spacer"></div>
    <button type="button" class="ghost" on:click={undo} disabled={disabled}>撤销</button>
    <button type="button" class="ghost" on:click={redo} disabled={disabled}>重做</button>
  </div>
  <div class="rt-host" bind:this={host} class:rt-disabled={disabled}></div>
  {#if !ready}<p class="muted tiny-note">编辑器加载中…</p>{/if}
</div>

<style>
  .rt {
    display: grid;
    gap: 6px;
    min-width: 0;
  }
  .rt-bar {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
    padding: 4px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel-2, rgba(127, 127, 127, 0.06));
  }
  .rt-bar button {
    padding: 3px 8px;
    font-size: 12px;
  }
  .rt-bar button.on {
    border-color: var(--accent, #3b82f6);
    background: rgba(59, 130, 246, 0.16);
  }
  .rt-sep {
    width: 1px;
    height: 18px;
    margin: 0 4px;
    background: var(--border);
  }
  .rt-host {
    min-height: 360px;
    max-height: 62vh;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 12px 14px;
    background: var(--card, #fff);
  }
  .rt-disabled {
    opacity: 0.65;
  }
  .rt-host :global(.ProseMirror) {
    min-height: 330px;
    outline: none;
    line-height: 1.75;
    font-size: 15px;
  }
  .rt-host :global(.ProseMirror p) {
    margin: 0.5em 0;
  }
  .rt-host :global(.ProseMirror h2) {
    font-size: 1.35em;
    margin: 0.9em 0 0.4em;
  }
  .rt-host :global(.ProseMirror h3) {
    font-size: 1.15em;
    margin: 0.8em 0 0.35em;
  }
  .rt-host :global(.ProseMirror ul),
  .rt-host :global(.ProseMirror ol) {
    padding-left: 1.6em;
    margin: 0.5em 0;
  }
  .rt-host :global(.ProseMirror pre) {
    padding: 8px 10px;
    overflow: auto;
    background: var(--panel-2, #f5f5f5);
    border-radius: 4px;
    font-size: 13px;
  }
  .rt-host :global(.ProseMirror hr) {
    border: none;
    border-top: 1px solid var(--border);
    margin: 1em 0;
  }
  .rt-host :global(.ProseMirror img) {
    max-width: 100%;
    display: block;
    margin: 0.6em auto;
  }
  .rt-host :global(.ProseMirror p.is-editor-empty:first-child::before) {
    content: attr(data-placeholder);
    color: var(--muted);
    float: left;
    height: 0;
    pointer-events: none;
  }
</style>
