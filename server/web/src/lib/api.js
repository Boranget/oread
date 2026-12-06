// 轻量 API 封装：所有请求走同源 /api/*（由 Rust 后端提供）
import { errorText } from './apiErrors.js';
import { buildQuery } from './apiUrl.js';

export { describeFailure, describeSourceError } from './apiErrors.js';

const TOKEN_KEY = 'legado_token';
const ROLE_KEY = 'legado_role';

export function getToken() {
  return localStorage.getItem(TOKEN_KEY) || '';
}
export function getRole() {
  return localStorage.getItem(ROLE_KEY) || 'user';
}
export function setSession(token, role) {
  localStorage.setItem(TOKEN_KEY, token);
  if (role) localStorage.setItem(ROLE_KEY, role);
}
export function clearToken() {
  localStorage.removeItem(TOKEN_KEY);
  localStorage.removeItem(ROLE_KEY);
}

// 解码 JWT payload（非加密，仅签名），用于读取 role 等声明
export function parseJwt(token) {
  try {
    const part = token.split('.')[1];
    const json = decodeURIComponent(
      atob(part.replace(/-/g, '+').replace(/_/g, '/'))
        .split('')
        .map((c) => '%' + ('00' + c.charCodeAt(0).toString(16)).slice(-2))
        .join('')
    );
    return JSON.parse(json);
  } catch {
    return {};
  }
}

function apiError(message, status, data) {
  const err = new Error(message);
  err.status = status;
  err.data = data;
  return err;
}

// 统一处理响应：401 清会话，非 2xx 抛错，空响应返回 null
// opts.noAuthReload=true 时不刷新页面（导出弹窗需要把 401 就地展示给用户）
function finish(status, text, path, opts = {}) {
  let data = null;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      data = text;
    }
  }
  if (status >= 200 && status < 300) return data;

  if (status === 401) {
    const isLogin = path === '/auth/login' || path === '/auth/register';
    if (isLogin) throw apiError('用户名或密码不正确', status, data);
    if (opts.noAuthReload) throw apiError('登录已失效，请重新登录', status, data);
    clearToken();
    location.reload();
    throw apiError('登录已失效，请重新登录', status, data);
  }
  throw apiError(errorText(status, data), status, data);
}

async function request(method, path, body, opts = {}) {
  const headers = { 'Content-Type': 'application/json' };
  const token = getToken();
  if (token) headers.Authorization = 'Bearer ' + token;
  const timeout = opts.timeout || 45000;
  const ctrl = typeof AbortController !== 'undefined' ? new AbortController() : null;
  const timer = ctrl ? setTimeout(() => ctrl.abort(), timeout) : null;
  // 外部 signal（搜索轮询换 job/换页时取消旧请求）；取消时标记 aborted，调用方据此静默丢弃
  const external = opts.signal;
  let onAbort = null;
  if (ctrl && external) {
    if (external.aborted) ctrl.abort();
    else {
      onAbort = () => ctrl.abort();
      external.addEventListener('abort', onAbort, { once: true });
    }
  }
  let res;
  try {
    res = await fetch('/api' + path, {
      method,
      headers,
      body: body ? JSON.stringify(body) : undefined,
      signal: ctrl ? ctrl.signal : undefined,
      keepalive: !!opts.keepalive,
    });
  } catch (e) {
    if (e && e.name === 'AbortError') {
      if (external && external.aborted) {
        const err = apiError('请求已取消', 0, e);
        err.aborted = true;
        throw err;
      }
      throw apiError(`请求超时（${Math.round(timeout / 1000)}s），请稍后重试`, 0, e);
    }
    throw apiError('网络连接失败，请确认后端服务已启动', 0, e);
  } finally {
    if (timer) clearTimeout(timer);
    if (onAbort && external) external.removeEventListener('abort', onAbort);
  }
  return finish(res.status, await res.text(), path, opts);
}

// 上传单个文件（multipart）：浏览器负责生成本地边界，XHR 用于回报上传进度。
// 后端会流式落盘，不会把整本书读进内存。
function uploadFile(path, file, onProgress, opts = {}) {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open('POST', '/api' + path);
    xhr.timeout = opts.timeout || 10 * 60 * 1000;
    const token = getToken();
    if (token) xhr.setRequestHeader('Authorization', 'Bearer ' + token);
    if (xhr.upload && onProgress) {
      xhr.upload.onprogress = (e) => {
        if (e.lengthComputable) onProgress(e.loaded, e.total);
      };
    }
    xhr.onload = () => {
      try {
        resolve(finish(xhr.status, xhr.responseText, path, opts));
      } catch (e) {
        reject(e);
      }
    };
    xhr.onerror = () => reject(apiError('网络连接失败，请确认后端服务已启动', 0, null));
    xhr.ontimeout = () => reject(apiError('上传超时，请稍后重试', 0, null));
    xhr.onabort = () => {
      const e = apiError('已取消上传', 0, null);
      e.aborted = true;
      reject(e);
    };
    const form = new FormData();
    form.append('file', file, file.name || 'import.epub');
    xhr.send(form);
  });
}

// 解析 Content-Disposition：优先 RFC 5987 的 filename*（中文书名），回退 ASCII 名
function filenameFromDisposition(v) {
  const s = String(v || '');
  const m = /filename\*=UTF-8''([^;]+)/i.exec(s);
  if (m) {
    try {
      return decodeURIComponent(m[1]);
    } catch {
      /* 编码损坏时走下面的 ASCII 兜底 */
    }
  }
  const q = /filename="?([^";]+)"?/i.exec(s);
  return q ? q[1] : '';
}

// 附件下载：不能走 <a download> 直链（带不上 Bearer），必须 fetch + Blob。
// 返回 { blob, bytes, headers }，文件名由调用方按「书名.txt」决定，
// objectURL 的创建与释放也在调用方完成，避免这里泄漏。
async function downloadTxt(bookUrl, opts = {}) {
  return downloadExport(`/book/export/txt?${buildQuery({ book_url: bookUrl })}`, opts);
}

async function downloadCbz(bookUrl, opts = {}) {
  return downloadExport(`/book/export/cbz?${buildQuery({ book_url: bookUrl })}`, opts);
}

async function downloadEpub(bookUrl, opts = {}) {
  return downloadExport(`/book/export/epub?${buildQuery({ book_url: bookUrl })}`, opts);
}

async function downloadExport(path, opts = {}) {
  const headers = {};
  const token = getToken();
  if (token) headers.Authorization = 'Bearer ' + token;

  // 整本是逐章流式写盘，章数多时会跑几十秒，单独放宽超时
  const timeout = opts.timeout || 180000;
  const ctrl = typeof AbortController !== 'undefined' ? new AbortController() : null;
  const timer = ctrl ? setTimeout(() => ctrl.abort(), timeout) : null;

  let res;
  try {
    res = await fetch('/api' + path, {
      method: 'GET',
      headers,
      signal: ctrl ? ctrl.signal : undefined,
      cache: 'no-store',
    });
  } catch (e) {
    if (e && e.name === 'AbortError') {
      throw apiError(`导出超时（${Math.round(timeout / 1000)}s），章节较多时请稍后重试`, 0, e);
    }
    throw apiError('网络中断，导出请求没有完成', 0, e);
  } finally {
    if (timer) clearTimeout(timer);
  }

  if (!res.ok) {
    const text = await res.text().catch(() => '');
    let data = null;
    if (text) {
      try {
        data = JSON.parse(text);
      } catch {
        data = text;
      }
    }
    if (res.status === 401) throw apiError('登录已失效，请重新登录后再导出', 401, data);
    throw apiError(errorText(res.status, data), res.status, data);
  }

  let blob;
  try {
    blob = await res.blob();
  } catch (e) {
    throw apiError('导出中断，文件数据只下载到一部分', 0, e);
  }
  const h = (name) => Number(res.headers.get(name)) || 0;
  const fileBytes = h('x-file-bytes');
  return {
    blob,
    // 与响应头 x-file-bytes 对账；头部缺失时退回 Blob 实际大小
    bytes: fileBytes || blob.size,
    headers: {
      total: h('x-total-chapters'),
      cached: h('x-cached-chapters'),
      missing: h('x-missing-chapters'),
      written: h('x-written-chapters'),
      totalPages: h('x-total-pages'),
      availablePages: h('x-available-pages'),
      missingPages: h('x-missing-pages'),
      writtenPages: h('x-written-pages'),
      fileBytes,
    },
    filename: filenameFromDisposition(res.headers.get('content-disposition')),
  };
}

// 漫画单图：<img src> 带不上 Bearer，必须 fetch + Blob + objectURL。
// 后端 /api/book/image 已做 SSRF、Referer、大小/超时限制与内存 LRU 缓存。
async function fetchComicImage(source, url, chapterUrl = '', bookUrl = '') {
  const path = `/book/image?${buildQuery({ source, book_url: bookUrl, url, chapter_url: chapterUrl })}`;
  const headers = {};
  const token = getToken();
  if (token) headers.Authorization = 'Bearer ' + token;

  const ctrl = typeof AbortController !== 'undefined' ? new AbortController() : null;
  const timer = ctrl ? setTimeout(() => ctrl.abort(), 30000) : null;
  let res;
  try {
    res = await fetch('/api' + path, {
      method: 'GET',
      headers,
      cache: 'no-store',
      signal: ctrl ? ctrl.signal : undefined,
    });
  } catch (e) {
    if (e && e.name === 'AbortError') throw apiError('图片加载超时，请重试这张图', 0, e);
    throw apiError('图片请求失败，请检查网络后重试这张图', 0, e);
  } finally {
    if (timer) clearTimeout(timer);
  }

  if (!res.ok) {
    const text = await res.text().catch(() => '');
    let data = null;
    if (text) {
      try {
        data = JSON.parse(text);
      } catch {
        data = text;
      }
    }
    if (res.status === 401) throw apiError('登录已失效，请重新登录', 401, data);
    // 后端图片错误自带中文 message（404/非图片/超大/防盗链/WebP）
    const msg =
      data && typeof data === 'object' && (data.message || data.error)
        ? String(data.message || data.error)
        : errorText(res.status, data);
    const err = apiError(msg, res.status, data);
    err.code = data && typeof data === 'object' ? data.error : '';
    throw err;
  }

  const ct = String(res.headers.get('content-type') || '');
  if (!ct.toLowerCase().startsWith('image/')) {
    throw apiError('源站返回的不是图片（已拦截 HTML 错误页）', 415, { content_type: ct });
  }
  let blob;
  try {
    blob = await res.blob();
  } catch (e) {
    throw apiError('图片只下载到一部分，请重试这张图', 0, e);
  }
  const h = (name) => Number(res.headers.get(name)) || 0;
  return {
    objectUrl: URL.createObjectURL(blob),
    bytes: h('x-image-bytes') || blob.size,
    cache: res.headers.get('x-image-cache') || '',
    contentType: ct.split(';')[0],
    width: h('x-image-width'),
    height: h('x-image-height'),
  };
}


export const api = {
  // ---- auth ----
  login: (username, password) => request('POST', '/auth/login', { username, password }),
  register: (username, password) => request('POST', '/auth/register', { username, password }),
  // 自助改密：成功即递增 token_version，当前 token 立即失效，需要重新登录
  changePassword: (old_password, new_password) =>
    request('POST', '/auth/password', { old_password, new_password }),
  // ---- 用户管理（仅管理员）----
  adminUsers: () => request('GET', '/admin/users'),
  adminSetUserStatus: (userId, disabled) =>
    request('POST', '/admin/users/status', { user_id: userId, disabled: !!disabled }),
  adminCreateUser: (u) => request('POST', '/admin/users', u),
  adminSetUserRole: (userId, role) =>
    request('POST', '/admin/users/role', { user_id: userId, role }),
  adminUserShelf: (userId) =>
    request('GET', `/admin/users/shelf?user_id=${encodeURIComponent(userId)}`),
  adminAssignShelf: (userId, add = [], remove = []) =>
    request('POST', '/admin/users/shelf', { user_id: userId, add, remove }),

  // ---- 整机数据导出 / 导入（仅管理员）----
  // 导出包可能几十 GB：生成要读整份书库，超时单独放宽。
  adminCreateExport: () => request('POST', '/admin/data/export', {}, { timeout: 3600000 }),
  // 下载走短时 token 直链（鉴权中间件白名单），浏览器可流式写盘，不占标签页内存。
  // 返回的 download_url 已经是 `/api/...` 绝对路径，直接给 <a href>。
  adminImportStatus: () => request('GET', '/admin/data/import'),
  adminImport: (file, onProgress) =>
    uploadFile('/admin/data/import', file, onProgress, { timeout: 3600000 }),
  adminCancelImport: () => request('DELETE', '/admin/data/import'),

  // ---- sources (admin) ----
  sources: () => request('GET', '/sources'),
  sourceDetail: (url) => request('GET', `/sources/detail?url=${encodeURIComponent(url)}`),
  saveSource: (s) => request('POST', '/sources', s),
  importSources: (list) => request('POST', '/sources/import', list),
  // 从书源 JSON 直链导入：后端抓取后走同一条导入流水线
  importSourcesFromUrl: (url, opts = {}) =>
    request('POST', '/sources/import-url', { url, probe: !!opts.probe }, { timeout: 120000 }),
  exportSources: (tier = 'all') => request('GET', `/sources/export?tier=${encodeURIComponent(tier)}`),
  deleteSource: (url) => request('DELETE', `/sources/delete?url=${encodeURIComponent(url)}`),
  setSourcesEnabled: (urls, enabled) =>
    request('POST', '/sources/enabled', {
      urls: Array.isArray(urls) ? urls : [urls],
      enabled: !!enabled,
    }),
  validateSource: (source, checkUrl = false) =>
    request('POST', '/sources/validate', { source, check_url: !!checkUrl }),
  // 只读比对：入参为 Legado 书源数组（或 {sources:[]}），返回 updated/new/local_newer/same
  checkSourceUpdates: (list) =>
    request('POST', '/sources/check-updates', list, { timeout: 60000 }),

  // ---- 体检语料 / 精选书源 ----
  benchCorpus: () => request('GET', '/sources/bench/corpus'),
  addBenchCorpus: (item) =>
    request('POST', '/sources/bench/corpus', {
      title: item.title,
      expected_author: item.expectedAuthor || null,
      category: item.category,
      type: item.type,
      enabled: item.enabled !== false,
    }),
  updateBenchCorpus: (id, item) =>
    request('POST', '/sources/bench/corpus/update', {
      id,
      title: item.title,
      expected_author: item.expectedAuthor || null,
      category: item.category,
      type: item.type,
      enabled: item.enabled !== false,
    }),
  toggleBenchCorpus: (id, enabled) =>
    request('POST', '/sources/bench/corpus/toggle', { id, enabled: !!enabled }),
  deleteBenchCorpus: (id) =>
    request('DELETE', `/sources/bench/corpus?id=${encodeURIComponent(id)}`),
  // 体检改为异步：POST 立即返回 {run_id}，用 benchRunStatus 轮询进度
  runBench: (sourceIds = 'all', limit = 5) =>
    request('POST', '/sources/bench/run', { source_ids: sourceIds, limit }),
  benchRunStatus: (runId) =>
    request('GET', `/sources/bench/run/${encodeURIComponent(runId)}`),
  curatedSources: () => request('GET', '/sources/bench/curated'),

  // ---- discovery / reading ----
  search: (key, page = 1, pageSize = 30) =>
    request('GET', `/search?${buildQuery({ key, page, page_size: pageSize })}`),
  // 两段式搜索：job 轮询，books 先到先渲染
  // result 轮询已完成源；后端只读 key（不是 q），翻页复用同一 job_id
  // sourceIds 可传 book_source_url 或 /api/sources 排序后的 1-based 序号（逗号分隔）
  // scope 必须显式传：all（默认）/ curated；调用方不能依赖后端默认值。
  searchStart: (key, sourceIds = [], scope = 'all') =>
    request(
      'GET',
      `/search/start?${buildQuery({
        key,
        source_ids: Array.isArray(sourceIds) && sourceIds.length ? sourceIds.join(',') : undefined,
        scope,
      })}`,
      undefined,
      { timeout: 20000 }
    ),
  // 翻页用 keyset 游标：`cursor` 来自上一页的 `next_cursor`，不要自己拼 OFFSET。
  // 只有第一页（首屏）不传 cursor，轮询时持续读实时结果。
  searchResult: (jobId, { page = 1, pageSize = 30, cursor, signal } = {}) =>
    request(
      'GET',
      `/search/result?${buildQuery({
        job_id: jobId,
        page,
        page_size: pageSize,
        cursor: cursor || undefined,
      })}`,
      undefined,
      { timeout: 15000, signal }
    ),
  // 搜索任务管理：列表（内存实时进度 + 数据库历史）/ 取消 / 移除
  searchJobs: (signal) =>
    request('GET', '/search/jobs', undefined, { timeout: 15000, signal }),
  searchJobCancel: (jobId) =>
    request('POST', `/search/jobs/cancel?${buildQuery({ job_id: jobId })}`, undefined, {
      timeout: 15000,
    }),
  searchJobDelete: (jobId) =>
    request('DELETE', `/search/jobs?${buildQuery({ job_id: jobId })}`, undefined, {
      timeout: 15000,
    }),
  // 发现分类：source 传书源 ID（book_source_url）
  exploreCategories: (source, page = 1) =>
    request('GET', `/explore/categories?${buildQuery({ source, page })}`),
  // 发现列表：url 必须是 exploreCategories 返回的分类 URL
  explore: (url, page = 1) => request('GET', `/explore?${buildQuery({ url, page })}`),
  // 详情/目录都接受搜索结果的 seed：详情规则为空时由后端沿用，避免“错层”源全空
  bookInfo: (source, bookUrl, seed = {}) =>
    request(
      'GET',
      `/book/info?${buildQuery({
        source,
        book_url: bookUrl,
        name: seed.name,
        author: seed.author,
        intro: seed.intro,
        cover_url: seed.coverUrl,
      })}`,
      // 详情只用于书名/作者等装饰信息：阅读器已改为不阻塞正文，
      // 这里再用更短超时释放连接，避免域名链路抖动时占着浏览器连接 45s。
      { timeout: 15000 }
    ),
  // 按链接打开：粘贴书源可匿名访问的详情页 URL，导入后返回 book_url 可直接进阅读页
  importByUrl: (sourceId, url) =>
    request('POST', '/book/import-url', { source_id: sourceId, url }, { timeout: 45000 }),
  // 目录标题同样支持替换规则开关（缺省沿用账号设置）
  toc: (source, bookUrl, seed = {}, useReplace = null) =>
    request(
      'GET',
      `/book/toc?${buildQuery({
        source,
        book_url: bookUrl,
        name: seed.name,
        author: seed.author,
        intro: seed.intro,
        cover_url: seed.coverUrl,
        use_replace: useReplace === null || useReplace === undefined ? undefined : useReplace ? '1' : '0',
      })}`
    ),
  // 正文：正常总带 book_url（书名圈定的替换规则才生效）；缺失时直接 400 {"error":"missing_book_url"}
  // useReplace: true/false 显式覆盖账号的替换规则开关；null/undefined 沿用账号设置
  content: (source, chapterUrl, bookUrl = '', title = '', useReplace = null) =>
    request(
      'GET',
      `/book/content?${buildQuery({
        source,
        chapter_url: chapterUrl,
        book_url: bookUrl,
        title,
        use_replace: useReplace === null || useReplace === undefined ? undefined : useReplace ? '1' : '0',
      })}`
    ),
  // ---- 漫画 ----
  // 轻量探测书源类型：comic=true 时进入漫画阅读器
  comicSource: (source, bookUrl = '') =>
    request('GET', `/comic/source?${buildQuery({ source, book_url: bookUrl })}`),
  // 章节图片列表：chapterUrl 优先；index 为 1-based 目录序号（与 /book/toc 数组一致）
  comicChapter: (source, bookUrl, chapterUrl = '', index) =>
    request(
      'GET',
      `/comic/chapter?${buildQuery({ source, book_url: bookUrl, chapter_url: chapterUrl, index })}`,
      undefined,
      { timeout: 60000 }
    ),
  // 单图代理（Bearer + Blob），返回 objectUrl/bytes/cache(width,height)
  comicImage: (source, url, chapterUrl = '', bookUrl = '') =>
    fetchComicImage(source, url, chapterUrl, bookUrl),
  // 书签：position 与阅读进度同一套 0..1 章内比例
  bookmarks: (bookId) => request('GET', `/bookmarks?${buildQuery({ book_id: bookId })}`),
  addBookmark: (b) => request('POST', '/bookmarks', b),
  deleteBookmark: (id) => request('DELETE', `/bookmarks/delete?id=${encodeURIComponent(id)}`),
  // 书内搜索：后端只检索已缓存正文，5s 预算，超时返回 504
  bookSearch: (bookId, q, limit = 20) =>
    request('GET', `/book/search?${buildQuery({ book_id: bookId, q, limit })}`, undefined, { timeout: 30000 }),
  // 整本缓存可能跑几十秒，单独放宽超时；limited=true 表示还有章节未处理
  cacheAll: (bookUrl, limit = 200, source = '') =>
    request(
      'POST',
      '/book/cache-all',
      { book_url: bookUrl, ...(source ? { source } : {}), limit },
      { timeout: 180000 }
    ),
  // 传空表示清理该用户全部正文缓存
  cacheClear: (bookId = '') =>
    request('POST', '/book/cache/clear', bookId ? { book_id: bookId } : {}),
  // 清理到当前账号生效上限（LRU 淘汰最久未读章节），不影响书架与进度
  cacheTrim: () => request('POST', '/book/cache/trim', {}),

  // ---- 导出 TXT（只读缓存，不发起抓取）----
  // 导出前计划：total/cached/missing/cached_bytes/complete/export_url
  exportInfo: (bookUrl) =>
    request(
      'GET',
      `/book/export/info?${buildQuery({ book_url: bookUrl })}`,
      undefined,
      { timeout: 20000, noAuthReload: true }
    ),
  // 导出正文：fetch + Bearer + Blob，返回响应头供对账（见 downloadTxt）
  exportTxt: (bookUrl) => downloadTxt(bookUrl),

  // ---- 导出 CBZ（漫画页原样打包；同样只读缓存）----
  exportCbzInfo: (bookUrl) =>
    request(
      'GET',
      `/book/export/cbz/info?${buildQuery({ book_url: bookUrl })}`,
      undefined,
      { timeout: 20000, noAuthReload: true }
    ),
  exportCbz: (bookUrl) => downloadCbz(bookUrl),

  // ---- 导出 EPUB（正文章节 → XHTML；同样只读缓存）----
  exportEpubInfo: (bookUrl) =>
    request(
      'GET',
      `/book/export/epub/info?${buildQuery({ book_url: bookUrl })}`,
      undefined,
      { timeout: 20000, noAuthReload: true }
    ),
  exportEpub: (bookUrl) => downloadEpub(bookUrl),

  // ---- bookshelf ----
  bookshelf: () => request('GET', '/bookshelf'),
  addToShelf: (b) => request('POST', '/bookshelf', b),
  removeFromShelf: (bookId) => request('DELETE', `/bookshelf?book_id=${encodeURIComponent(bookId)}`),
  // 批量归还：返回逐项结果与 updated/failed
  shelfBatch: (bookIds) =>
    request('POST', '/bookshelf/batch', {
      book_ids: Array.isArray(bookIds) ? bookIds : [bookIds],
    }),
  // 进度是纯本地库查询；短超时即可，失败时阅读器会回退 localStorage。
  progress: (bookId) =>
    request('GET', `/bookshelf/progress?book_id=${encodeURIComponent(bookId)}`, undefined, {
      timeout: 10000,
    }),
  // keepalive=true 用于 pagehide / visibilitychange 时的兜底上报
  setProgress: (p, keepalive = false) => request('POST', '/bookshelf/progress', p, { keepalive }),

  // ---- replace rules + settings ----
  replaceRules: () => request('GET', '/replace-rules'),
  saveReplaceRule: (r) => request('POST', '/replace-rules', r),
  deleteReplaceRule: (id) => request('DELETE', `/replace-rules/delete?id=${id}`),
  // Legado 规则包导入（裸数组 / {name,rules} / 单条对象），返回 {ok,inserted,skipped}
  importReplaceRules: (body) => request('POST', '/replace-rules/import', body),
  // 导出 Legado 原生 camelCase：缺省全部（数组），id 指定时单条（对象）
  exportReplaceRules: (id) =>
    request('GET', `/replace-rules/export${id ? `?id=${id}` : ''}`),
  // 试跑预览：返回 {final, steps[{index,hits,applied,skipped_reason,output}]}
  previewReplaceRules: (body) =>
    request('POST', '/replace-rules/preview', body, { timeout: 30000 }),
  settings: () => request('GET', '/settings'),
  saveSettings: (s) => request('POST', '/settings', s),

  // ---- stats ----
  recordReading: (p, keepalive = false) => request('POST', '/stats/reading', p, { keepalive }),
  statsOverview: (days = 7) => request('GET', `/stats/overview?${buildQuery({ days })}`),
  // /api/healthz：进程指标 + 馆藏/临时缓存占用（只读）
  healthz: () => request('GET', '/healthz'),

  // ---- 个人图书馆读接口（目录 / 详情 / 分面 / 管理总览统计）----
  // 目录：status=all|want|reading|finished|none，
  // 维度 author/series/tag/publisher/language 为精确匹配，q 为模糊搜索。
  libraryCatalog: (opts = {}) =>
    request(
      'GET',
      `/library/catalog?${buildQuery({
        status: opts.status,
        author: opts.author,
        series: opts.series,
        tag: opts.tag,
        publisher: opts.publisher,
        language: opts.language,
        q: opts.q,
        shelf: opts.shelf,
        sort: opts.sort,
        page: opts.page,
        limit: opts.limit,
      })}`
    ),
  libraryBook: (bookUrl) =>
    request('GET', `/library/book?${buildQuery({ book_url: bookUrl })}`),
  libraryFacets: () => request('GET', '/library/facets'),
  libraryHome: () => request('GET', '/library/home'),
  // 阅读状态：want / reading / finished；传空串清除
  setReadingStatus: (bookIds, status) =>
    request('POST', '/bookshelf/status', {
      book_ids: Array.isArray(bookIds) ? bookIds : [bookIds],
      status: status || '',
    }),

  // ---- library（馆藏：全局共享内容层）----
  libraryStats: () => request('GET', '/library/stats'),
  // tier=collection|temp|all；cursor 为 keyset 游标（原样回传 next_cursor）
  libraryBooks: (opts = {}) =>
    request(
      'GET',
      `/library/books?${buildQuery({
        tier: opts.tier,
        sort: opts.sort,
        q: opts.q,
        cursor: opts.cursor,
        limit: opts.limit,
      })}`
    ),
  // 漫画入馆前的体积预估（管理员）：抽样探测，结果缓存 30 分钟
  libraryComicEstimate: (bookUrl, source = '') =>
    request('POST', '/library/comic/estimate', {
      book_url: bookUrl,
      ...(source ? { source } : {}),
    }),
  // 批量查询馆藏状态：返回 { items: { [book_url]: { tier, collected_at } } }
  libraryStatus: (bookUrls) =>
    request('POST', '/library/status', { book_urls: Array.isArray(bookUrls) ? bookUrls : [bookUrls] }),
  // 入馆（管理员）：置为永久保存并排队后台整本下载；
  // seed 可带书名/作者/封面/简介，后端只补空字段。
  libraryCollect: (bookUrl, source = '', seed = {}) =>
    request('POST', '/library/collect', {
      book_url: bookUrl,
      ...(source ? { source } : {}),
      name: seed.name,
      author: seed.author,
      cover_url: seed.coverUrl,
      intro: seed.intro,
      book_source_type: seed.bookSourceType,
      kind: seed.kind,
      ...(seed.allowDuplicate ? { allow_duplicate: true } : {}),
    }),
  // 试读：临时入馆（tier=temp），不排整本任务，正文按需缓存，按 TTL 回收。
  libraryPreview: (bookUrl, source = '', seed = {}) =>
    request('POST', '/library/preview', {
      book_url: bookUrl,
      ...(source ? { source } : {}),
      name: seed.name,
      author: seed.author,
      cover_url: seed.coverUrl,
      intro: seed.intro,
      book_source_type: seed.bookSourceType,
      kind: seed.kind,
    }),
  // 入馆前查重：只返回疑似已有的书，不落库、不排队。
  libraryCollectCheck: (bookUrl, seed = {}) =>
    request('POST', '/library/collect/check', {
      book_url: bookUrl,
      name: seed.name,
      author: seed.author,
    }),
  // 移出馆藏（管理员）：降级为临时缓存
  libraryRelease: (bookUrl) => request('POST', '/library/release', { book_url: bookUrl }),
  // 整本删除（管理员）：馆藏需先移出
  libraryDelete: (bookUrl) => request('POST', '/library/delete', { book_url: bookUrl }),
  // 立即回收过期临时缓存（管理员）
  libraryCleanTemp: () => request('POST', '/library/temp/clean'),
  libraryJobs: (opts = {}) =>
    request('GET', `/library/jobs?${buildQuery({ status: opts.status, limit: opts.limit })}`),
  libraryJobCancel: (id) => request('POST', '/library/jobs/cancel', { id }),
  // 馆藏正文体检 / 净化：对已落库的 XHTML 章节执行替换规则（管理员）
  libraryContentScan: (body) =>
    request('POST', '/library/content/scan', body, { timeout: 180000 }),
  libraryContentClean: (body) =>
    request('POST', '/library/content/clean', body, { timeout: 180000 }),
  // 本地 EPUB / CBZ 导入（管理员）：先 inspect 解压/查重，再按用户选择 commit。
  libraryImportEpub: (file, onProgress) =>
    uploadFile('/library/import/epub', file, onProgress),
  libraryImportCbz: (file, onProgress) =>
    uploadFile('/library/import/cbz', file, onProgress),
  libraryImportCommit: (payload) =>
    request('POST', '/library/import/commit', payload, { timeout: 120000 }),
  // ---- 管理员编辑（目录即书）----
  // 编辑视图：目录里的权威元数据 + 章节目录（漫画带页表）
  bookEdit: (bookUrl) =>
    request('GET', `/library/book/edit?${buildQuery({ book_url: bookUrl })}`),
  // 单章段落：未缓存时返回 404，前端提示先打开一次或整本下载
  bookEditChapter: (bookUrl, chapterUrl) =>
    request(
      'GET',
      `/library/book/edit/chapter?${buildQuery({ book_url: bookUrl, chapter_url: chapterUrl })}`
    ),
  // 元数据写库 + 写 content.opf / oread.json（与 /library/book/meta 同一契约）
  saveLibraryBookMeta: (body) => request('POST', '/library/book/meta', body),
  // 正文保存：带 revision，冲突时 409；body.html（TipTap）或 paragraphs（旧版）
  saveBookChapter: (body) =>
    request('POST', '/library/book/edit/chapter', body, { timeout: 60000 }),
  // 章节结构：新建 / 删除 / 重排（仅文字书）
  createBookChapter: (body) => request('POST', '/library/book/edit/chapter/create', body),
  deleteBookChapter: (body) => request('POST', '/library/book/edit/chapter/delete', body),
  orderBookChapters: (body) => request('POST', '/library/book/edit/chapter/order', body),
  // 正文插图：写 OEBPS/images + 登记 OPF，返回相对章节的 src
  addBookChapterImage: (body) =>
    request('POST', '/library/book/edit/chapter/image', body, { timeout: 60000 }),
  // 换封面 / 换漫画单页：data 为 base64（可带 data URL 前缀）
  saveBookCover: (body) =>
    request('POST', '/library/book/edit/cover', body, { timeout: 60000 }),
  // 漫画封面：从已有页 / 独立封面页里选，href 必须是书目录里真实存在的文件
  saveComicCover: (body) =>
    request('POST', '/library/book/edit/comic/cover', body, { timeout: 60000 }),
  replaceComicPage: (body) =>
    request('POST', '/library/book/edit/page', body, { timeout: 60000 }),

  // ---- calibre 式目录编辑：文件树 / 源码 / 替换 / 预览 / Check book ----
  bookEditFiles: (bookUrl) =>
    request('GET', `/library/book/edit/files?${buildQuery({ book_url: bookUrl })}`),
  bookEditFile: (bookUrl, path) =>
    request(
      'GET',
      `/library/book/edit/file?${buildQuery({ book_url: bookUrl, path })}`
    ),
  saveBookFile: (body) =>
    request('POST', '/library/book/edit/file', body, { timeout: 60000 }),
  saveBookFileImage: (body) =>
    request('POST', '/library/book/edit/file/image', body, { timeout: 60000 }),
  deleteBookFile: (body) => request('POST', '/library/book/edit/file/delete', body),
  replaceBookFiles: (body) =>
    request('POST', '/library/book/edit/replace', body, { timeout: 60000 }),
  checkBook: (bookUrl) =>
    request('GET', `/library/book/edit/check?${buildQuery({ book_url: bookUrl })}`, undefined, {
      timeout: 60000,
    }),
  previewBookFile: (body) =>
    request('POST', '/library/book/edit/preview', body, { timeout: 30000 }),
};
