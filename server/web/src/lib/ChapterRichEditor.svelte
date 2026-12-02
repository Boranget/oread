<script>
  import { createEventDispatcher, onMount, onDestroy } from 'svelte';
  import { Editor } from '@tiptap/core';
  import StarterKit from '@tiptap/starter-kit';
  import Image from '@tiptap/extension-image';
  import Placeholder from '@tiptap/extension-placeholder';

  /** 初始 HTML 片段。切换章节时由父组件用 keyed block 重建。 */
  export let html = '';
  export let disabled = false;
  /** 把章节内相对图片地址解析成可预览的 blob URL；失败返回空串。 */
  export let resolveImage = null;
  /** 上传图片：接收 base64 data URL，返回 `{ src }`（相对章节的地址）。 */
  export let uploadImage = null;

  const dispatch = createEventDispatcher();

  let host = null;
  let fileInput = null;
  let editor = null;
  let ready = false;
  let active = {};
  let uploading = false;
  let imageErr = '';

  // 自定义图片节点视图：模型里保存相对 src，DOM 只用解析后的 blob URL 预览。
  // 这样既不会把 oread-img:// / blob: 写进 XHTML，也不会因 ProseMirror 的
  // DOM 同步把浏览器地址误当成正文数据。
  const LocalImage = Image.extend({
    addNodeView() {
      return ({ node }) => {
        const dom = document.createElement('div');
        dom.className = 'be-img';
        const img = document.createElement('img');
        img.draggable = false;
        dom.appendChild(img);
        let current = '';
        let destroyed = false;

        const paint = (n) => {
          const src = String(n.attrs.src || '');
          img.alt = String(n.attrs.alt || '');
          if (src === current) return;
          current = src;
          img.classList.add('be-img-pending');
          Promise.resolve(resolveImage ? resolveImage(src) : src)
            .then((url) => {
              if (destroyed || current !== src) return;
              img.classList.remove('be-img-pending');
              if (url) img.src = url;
              else img.removeAttribute('src');
            })
            .catch(() => {
              if (!destroyed && current === src) img.classList.remove('be-img-pending');
            });
        };

        paint(node);
        return {
          dom,
          update(updated) {
            if (updated.type.name !== 'image') return false;
            paint(updated);
            return true;
          },
          destroy() {
            destroyed = true;
          },
        };
      };
    },
  }).configure({ inline: false, allowBase64: false });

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
        LocalImage,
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

  function readAsDataUrl(file) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result || ''));
      reader.onerror = () => reject(reader.error || new Error('读取图片失败'));
      reader.readAsDataURL(file);
    });
  }

  async function onImageFile(e) {
    const file = e.currentTarget.files && e.currentTarget.files[0];
    e.currentTarget.value = '';
    if (!file || !uploadImage) return;
    imageErr = '';
    uploading = true;
    try {
      const dataUrl = await readAsDataUrl(file);
      const res = await uploadImage({ dataUrl, name: file.name, mime: file.type });
      if (res && res.src) {
        const alt = String(file.name || '').replace(/\.[^.]+$/, '');
        editor.chain().focus().setImage({ src: res.src, alt: res.alt || alt }).run();
      }
    } catch (err) {
      imageErr =
        (err && (err.message || err.error || err.code)) || '图片上传失败，请确认是 JPEG / WebP';
    } finally {
      uploading = false;
    }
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
    <span class="rt-sep"></span>
    <button
      type="button"
      on:click={() => fileInput && fileInput.click()}
      disabled={disabled || uploading || !uploadImage}
    >
      {uploading ? '上传中…' : '插入图片'}
    </button>
    <input
      class="rt-file"
      type="file"
      accept="image/jpeg,image/webp"
      bind:this={fileInput}
      on:change={onImageFile}
    />
    <div class="spacer"></div>
    <button type="button" class="ghost" on:click={undo} disabled={disabled}>撤销</button>
    <button type="button" class="ghost" on:click={redo} disabled={disabled}>重做</button>
  </div>
  {#if imageErr}<p class="rt-err">{imageErr}</p>{/if}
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
  .rt-file {
    display: none;
  }
  .rt-err {
    margin: 0;
    color: var(--danger, #b91c1c);
    font-size: 12px;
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
  .rt-host :global(.ProseMirror .be-img) {
    margin: 0.6em 0;
    text-align: center;
  }
  .rt-host :global(.ProseMirror .be-img img) {
    max-width: 100%;
    display: block;
    margin: 0 auto;
  }
  .rt-host :global(.ProseMirror .be-img-pending) {
    min-width: 120px;
    min-height: 80px;
    background: var(--panel-2, rgba(127, 127, 127, 0.08));
  }
  .rt-host :global(.ProseMirror .be-img.ProseMirror-selectednode) {
    outline: 2px solid var(--accent, #3b82f6);
  }
  .rt-host :global(.ProseMirror p.is-editor-empty:first-child::before) {
    content: attr(data-placeholder);
    color: var(--muted);
    float: left;
    height: 0;
    pointer-events: none;
  }
</style>
