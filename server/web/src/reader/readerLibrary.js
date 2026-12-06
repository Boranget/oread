// 阅读器内的馆藏状态与「入馆」动作。
//
// 试读 = 临时入馆（tier=temp）：按需缓存，随时可能被 TTL 清理。
// 入馆 = 永久保存（tier=collection）：整本下载，阅读只依赖本地书目录。
// 书源只是试读阶段的瞬态上下文，入馆后服务端会清掉 origin，前端不再传 sourceId。

import { confirmDialog, alertDialog } from '../lib/dialog.js';

/** 查询馆藏层：返回 'collection' | 'temp' | ''（未知/失败）。 */
export async function loadLibraryTier(api, bookUrl) {
  if (!bookUrl) return '';
  try {
    const res = await api.libraryStatus([bookUrl]);
    const st = res && res.items && res.items[bookUrl];
    return (st && st.tier) || '';
  } catch {
    return '';
  }
}

/** 调 collect 接口把书加入馆藏。返回 true 表示已入馆。 */
export async function collectBook(api, book, seed, describeFailure) {
  if (!book || !book.bookUrl) return false;
  try {
    await api.libraryCollect(book.bookUrl, book.sourceId || '', {
      name: (seed && seed.name) || book.name,
      author: (seed && seed.author) || book.author,
      coverUrl: (seed && seed.coverUrl) || book.coverUrl,
      intro: (seed && seed.intro) || book.intro,
      bookSourceType: book.bookType === 'image' ? 2 : undefined,
      kind: book.bookType === 'image' ? 'comic' : undefined,
    });
    return true;
  } catch (e) {
    await alertDialog({
      title: '入馆失败',
      message: describeFailure ? describeFailure(e, '入馆') : String(e),
    });
    return false;
  }
}

/** 阅读器内点「入馆」：先确认，再调用 collect。 */
export async function askCollect(api, book, seed, describeFailure) {
  const name = (seed && seed.name) || (book && book.name) || '这本书';
  const ok = await confirmDialog({
    title: '入馆',
    message: `将《${name}》加入馆藏并下载整本？入馆后阅读只依赖本地文件，不再访问书源。`,
    confirmText: '入馆',
  });
  if (!ok) return false;
  return collectBook(api, book, seed, describeFailure);
}

/**
 * 离开试读时的提示：询问是否入馆。
 * 返回 true 表示可以关闭阅读器（取消或入馆成功），false 表示入馆失败、留在阅读器。
 */
export async function confirmLeaveTemp(api, book, seed, describeFailure) {
  const ok = await confirmDialog({
    title: '离开试读',
    message: '这本书还在试读（临时缓存），离开后可能被清理。要现在入馆吗？',
    confirmText: '入馆',
    cancelText: '直接离开',
  });
  if (!ok) return true;
  return collectBook(api, book, seed, describeFailure);
}
