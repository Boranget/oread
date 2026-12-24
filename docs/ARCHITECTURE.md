# 架构速览

本文只讲「代码放在哪、请求怎么走、数据存在哪」。接口字段见 [API.md](API.md)，构建与部署见 [BUILD.md](BUILD.md) 与 [DEPLOY.md](DEPLOY.md)，墨水屏约束见 [EINK_STYLE.md](EINK_STYLE.md)。

## 1. 进程与分层

```
main.rs                 读取 Config → 校验 → 固定 tokio/req/JS/图片缓存预算 → 起服务
 ├─ db_guard            启动限流、迁移前备份、迁移失败退避重试
 ├─ db::init_shared     data_dir/shared.db（账户、书源、账本、体检语料）
 ├─ db::init_library    data_dir/library.db（馆藏：书目/目录/正文/采购单）
 ├─ auth::bootstrap     首次启动创建管理员
 ├─ routes::app_state   AppState = shared 池 + library 池 + Config + 用户池 LRU + Fetcher
 ├─ library_worker      后台整本下载（采购单）+ 每小时回收过期临时缓存
 ├─ routes::build_router_with_state  axum Router
 └─ ServeDir(web/dist)  SPA 静态资源；Kindle/Silk UA 访问 `/` 由 entry_redirect 303 到 `/k`
```

`server/src/lib.rs` 是库入口，集成测试（`tests/routes_smoke.rs`、`tests/rule_engine_fixtures.rs`）直接调用公开 API；`main.rs` 只做进程装配。

### Cargo workspace

`server/Cargo.toml` 是 workspace 根，同时也是 `boranlib` 二进制包。依赖严格单向：

```
boranlib (server)  →  boranlib-ebook    (server/crates/ebook)
                   →  boranlib-rule-core (server/crates/rule-core)
                   →  （馆藏与路由仍在 server 包内，后续继续拆出）
```

`boranlib-ebook` 的硬约束：**不出现 `sqlx`、不出现 `axum`、不碰 `data_dir` 布局**。它只认识书的数据结构
和「按章/按页读取」的 trait，存储与 HTTP 由调用方注入。这样做是为了让「格式层与存储层解耦」从注释变成编译错误。

`boranlib-rule-core` 收纳书源引擎内核：`config`（抓取/搜索限额）、`req*`（HTTP 预算、Cookie、字符集解码）、
`rule_engine*`（CSS/XPath/JSONPath/JS）、`entities`（书源与书目结构体）、`crypto`（源规则用到的加解密）。
默认构建**不含 `sqlx`/`axum`**，可以脱离服务端单独编译与测试；只有服务端显式开启 `sqlx-row` feature 时，
`entities` 才派生 `sqlx::FromRow`，避免重复定义实体。`web_book*`、`source_*`、`query_class` 因依赖馆藏库
与体检记录，暂时留在 server 包内。

## 2. 模块地图（server/src）

> `config`、`crypto`、`entities`、`req*`、`rule_engine*`、`serde_util`、`search_rank`、`title_filter`
> 已移入 `boranlib-rule-core`，这里通过 `pub use` 保留同名模块路径。

| 模块 | 职责 |
|---|---|
| `config*`（rule-core） | 启动参数环境变量（`BORANLIB_` 优先、`LEGADO_` 兼容）、生产校验、固定运行默认值 |
| `auth.rs` | 注册/登录/改密、Bearer 鉴权中间件、管理员、用户库连接池；`/opds` 前缀的 HTTP Basic 校验与 challenge |
| `db*.rs` / `db_guard*` | `shared.db`、`library.db` 与 `users/<uid>.db` 的建库、迁移、备份、可写探测、崩溃自愈 |
| `library.rs` | 馆藏分层（`collection`/`temp`）、书目读写、TTL 清理、磁盘水位、采购单任务表 |
| `library_worker.rs` | 馆藏采购单执行器：后台整本下载、断点续跑、磁盘安全阀、逐章取消；正文/漫画图片直写书目录 |
| `ebook_source.rs` | 只读书目录 + 按章正文/按页图片读取器（`LibraryReader`、`load_book_input`、`load_comic_input`）；存储实现留在服务端 |
| `boranlib-ebook` crate | `server/crates/ebook`：导出/转换领域层，**不依赖 sqlx/axum**。`model`（书视图 `BookInput` / `ComicInput` / `Format` / `WriteReport`）、`pipeline`（`ChapterReader` / `FormatWriter`）、`html`（正文 HTML → 语义块）、`xml`（共用转义）、`format/txt`、`format/cbz`、`format/epub`、`zip`（store-only ZIP）。新增格式 = 加一个 writer，路由与存储不变 |
| `image_fetch.rs` | 图片回源的共用入口：整图抓取（worker 落盘）与只取响应头的体积探测（入馆预估） |
| `routes/` | HTTP 层；每个域一个入口文件 + 按职责拆出的子模块（`books_*`、`library`、`opds`、`kindle_*`、`image_*`、`sources_*` 等） |
| `web_book*` | 书源抓取管线：搜索、详情、目录翻页、正文、图片、探索/榜单；`Fetcher` trait 可注入 |
| `req*` | HTTP 预算、按源并发槽/限流、Cookie、字符集解码、重试、SSRF 防护 |
| `rule_engine*` | 规则解释器：CSS/XPath/JSONPath/`@js:`（boa）、替换与变量；JS 资源与 DOM 桥独立文件 |
| `image_cache.rs` / `routes/image*` | 图片代理、墨水屏转码、进程内 LRU |
| `source_health*` / `source_bench*` / `source_ledger*` | 书源健康度、体检任务、导入账本 |
| `query_class.rs` / `source_query_stats.rs` / `search_priority.rs` | 搜索查询分类、按「源 × 查询类」的衰减产出证据、入队优先级（EV + UCB） |
| `k_metrics*` | `/k` 请求日志、聚合与探针 |
| `cache_metrics.rs` / `routes/health.rs` | 正文缓存命中/落库/淘汰、图片 LRU 命中率、进程 RSS 与累计写盘量（`/healthz` 暴露） |
| `search_rank.rs` | 排序/配额策略（暂未接入生产路由，模块级 `dead_code`） |
| `title_filter.rs` | 服务端书名包含过滤；`count_title_matches` 供搜索产出统计 |

## 3. 一次正文请求

```
GET /api/book/content
 → auth_middleware（Bearer；公开路径白名单）
 → UserDb（users/<uid>.db，LRU 限制同时打开的库数；只取书源登录态/个人覆盖）
 → 书目录（library_store）：Store::open_book 按 `oread:chapter-url` 读章节 XHTML
     命中 → 默认直接返回原文（阅读时不再自动套用替换规则）
     未命中 → 同用户同章节并发闸门；拿到闸门后重查目录
             → load_source(shared.db)
             → BookStore(book_key) 预载跨请求变量/cache（用户库）
             → web_book::chapter_content_book(&dyn Fetcher, ...)
                  → req：预算/并发槽/字符集解码
                  → rule_engine：目录/正文规则
             → 正文清洗（阅读时默认不套用用户替换规则；广告净化改由管理员对落库文件执行）
             → 目录已存在时 save_text_prefer_dir 写章节文件；目录不存在则本次只返回结果
 → JSON（text 源带 content；image 源带 images）
```

目录、搜索走同一条 `web_book` 管线，只是入口函数不同。`Fetcher` 注入点让路由冒烟测试用 fixture HTML 覆盖 toc/content，不依赖真实网络。

## 3.1 一次导出请求

```
GET /api/book/export/txt
 → ebook::source::load_book_input：书目 + 目录 + 缓存统计（只读书目录、不抓网）
 → ebook::source::LibraryReader：按章读章节 XHTML（占位章视为未缓存）
 → ebook::format::txt::TxtWriter：逐章流式写临时文件，未缓存章节显式占位
 → routes/export：16 KiB 分块回传，读完即删；中断由 cleanup_stale 兜底

GET /api/book/export/cbz
 → ebook::source::load_comic_input：图片章节 + 页表（只读书目录）
 → library_store::pack：目录完整时直接原样打包（ComicInfo.xml 首条、排除 oread.json）
 → ebook::zip::ZipWriter：store-only、确定性时间戳（不压缩已压缩的图片）
 → routes/export：同样的临时文件流式回传

GET /api/book/export/epub
 → ebook::source::load_book_input：正文页 + 文本章节统计（漫画章不计入）
 → library_store::pack：目录完整时直接原样打包（mimetype 首条）
 → ebook::format::epub::EpubWriter：仅在目录不完整时逐章生成
 → ebook::zip::ZipWriter：mimetype 首条 store，其余条目同样不压缩
 → routes/export：同样的临时文件流式回传
```

换格式只替换 `FormatWriter`；`Format` 枚举与 `WriteReport` 是格式间唯一共享的契约。`ebook` 层不碰 `data_dir` 布局，产物路径由路由决定。TXT/EPUB 读正文，CBZ 读图片；三者共用 `cleanup_stale` 与 16 KiB 回传通道。目录不存在或形态不符时直接 409，不再回退旧表。

## 3.2 一次 OPDS 请求

```
GET /opds/books?kind=text
 → auth_middleware：`/opds` 前缀且无 Bearer → HTTP Basic
      → users 实时校验收/禁用 → bcrypt（5 分钟进程内缓存）→ 注入 AuthUser/UserDb/LibraryDb
      失败 → 401 + WWW-Authenticate: Basic realm="oread OPDS"
 → routes/opds::books：从 `index.db` 取书目并按 `library.db` 过滤 tier=collection，keyset 分页（sort_ts DESC, book_url ASC）
      按 book_source_type 读 library_books.cached_chapters（目录写入/编辑/doctor --sync-db 维护）
      → 决定是否输出 EPUB / CBZ acquisition 链接
      标签批量查 library_tags，元数据（语言/出版/系列）来自索引（源自 OPF）
 → Atom acquisition feed（相对链接以 Host / X-Forwarded-Proto 补成绝对地址）

GET /opds/download/epub
 → export::epub_download → ebook 管线 → 临时文件 → 16 KiB 流式回传 → 读完即删
GET /opds/cover
 → 书目录里的封面文件（`OEBPS/images/cover.*` 或漫画封面）；无目录时 404
```

OPDS 与网页端共用同一套导出 writer 和图片代理，不复制第二份文件/图片逻辑；也可直接用
Bearer 访问 `/opds*`，便于调试。

## 4. 数据与缓存

> **目录即书（已完成切换）**：每本书一个解压目录 + 可重建索引，见 §4.1。
> `library_content` / `library_images` 已在迁移 `0004_drop_legacy_cache.sql` 中删除；
> `library_chapters` 已在迁移 `0008_drop_legacy_toc.sql` 中删除。
> 正文、目录与漫画图片的唯一副本都在书目录里，读写路径不再回退旧表。
> 旧设备上的正文/图片缓存直接丢弃，不迁移；书重新打开时会按目录重新抓取。

### 4.1 目标存储：目录即书

- `data_dir/library/{collection,temp,trash}/<sha256(book_url)>/`
  - 文字书：解压后的 EPUB 3（`mimetype` + `META-INF/container.xml` + `OEBPS/`）。
  - 漫画：解压后的 CBZ（扁平图片 + 标准 `ComicInfo.xml` + 目录边车 `oread.json`）。
    `oread.json` 只保存章节标题/章节 URL/卷标记/页范围与图片尺寸，不复制图片字节；
    缺失时按 `NNNN-MMM.ext` 文件名前缀反推章节，手工放入的 CBZ 也能直接读。
- **`content.opf` 是元数据权威**；`index.db` 只存可重建的派生字段（书名/作者/系列/主题/
  修订号/章页计数/封面 href），靠 `oread:revision` 判脏。`index.db` 放在
  `data_dir/library/index.db`，删掉不会丢内容：进程启动时后台全量重建，
  `boranlib doctor --rebuild-index` 可手动重建。
- 馆藏列表与搜索都走 `index.db`：列表按书名/作者 keyset 分页（不依赖访问时间），搜索匹配
  书名/作者/系列/主题/简介；`library.db` 只补充来源、占用与访问时间。写路径（TOC/正文/元数据/
  封面/漫画页/入馆/移出/删除）在落盘后增量刷新索引。索引只含有书目录的书；列表不再回退
  `library.db` 的书目列。
- 馆藏列表的「已缓存章节 / 正文 / 图片占用」仍读 `library_books` 的冗余列，但数值由目录计算
  （`library_store::usage`）：文字书逐章读文件、占位章不算，漫画逐页 `stat`。管理员编辑后
  立即重算，`doctor --sync-db` 全量重算；手工放进 `collection/` 的目录书因此也有正确进度，
  OPDS 也按这个计数决定是否给 EPUB / CBZ 下载链接。
- 保存顺序固定：正文文件 → `nav.xhtml` → `content.opf` → 索引事务；单文件同目录临时文件 + `fsync` + `rename`（Windows 退避重试）。
- 章节文件序号只增不复用、永不改名；顺序只存在于 `spine`，插入新章不需要重写任何 href。
- 章节正文是归一化后的「标题 + 段落 + 图片」XHTML；段落编辑保存时由服务端重新序列化，结构上写不出非法文件。
  导入的外部 EPUB 保留原 XHTML（含原有 CSS / 字体），读路径同样解析成语义块；列表与代码块已支持，表格留待样本。
- 文字书插图：抓正文时把 `<img>` 下载到 `OEBPS/images/<sha256>.<jpg|webp>`，按内容哈希去重，
  只收 JPEG / WebP（单图 ≤ 8 MiB、单章 ≤ 30 张 / 64 MiB）；正文里写章节相对地址
  `../images/<hash>.jpg`，OPF manifest 登记 `images/<hash>.jpg`。下载失败或超限的图保留远程地址。
  库内只存原图，墨水屏灰度/限宽在 `/k` 读图时代码生成。读路径把相对地址改写成带修订号的
  `oread-img://` 本地 URL，Web 与 `/k` 共用同一个图片代理。
- 文字书封面：拿到书源（详情页或整本下载）时把 `cover_url` 下载为 `OEBPS/images/cover.<jpg|webp>`，
  OPF 登记 `cover-image`，导出 EPUB 直接带封面；已有封面（含管理员换过的）不再被书源覆盖。
  非 JPEG/WebP、超限或下载失败只记日志，不影响目录与正文。
- `promote`（临时→馆藏）= 目录 `rename`；失败写 `.oread-promote` 标记（内容是 `book_url`），
  后台每 60 s 重试；期间读路径优先选有内容的目录，不被空馆藏骨架挡住。`demote` / `move_to_trash`
  同理，删除与 TTL 清理都把目录移进 `trash/`。
- 不再有迁移命令或启动后台补齐：`library_content` / `library_images` 已随迁移删除，
  旧设备缓存按「全新开始」直接丢弃；书重新打开时由抓取路径按需重建目录。
- 写路径（`library_store::write`）：TOC 抓取成功后 `sync_toc` 按章节 URL 合并 spine——
  旧章保留 id/href 只更新标题，新章追加新序号，目录变短只移出 spine、不删文件也不复用序号；
  正文抓取成功后 `save_text_chapter` 写归一化段落（首段等于章节标题时去掉，避免重复）；
  漫画整章所有页都拿到才 `save_comic_pages` 写页表与 `ComicInfo.xml`，部分成功不写，
  下次任务重试；页数变少时删除旧的多余页文件。漫画图片下载完直接在内存里写进
  书目录（`oread.json` 页表 + 扁平图片文件）。书目录还没建时本章失败、下次任务重下。
  所有写入先章节/图片、再 `nav.xhtml`、最后 `content.opf`，并受每本书一把写锁保护。
- 读路径：`Store::open_book` 解析 OPF，按 `oread:chapter-url` 定位章节文件；`<body>` 还原成
  段落 HTML（去掉与 OPF 重复的首行标题）。未抓取的章节写成带 `oread-pending` 标记的占位文件，
  读路径见到标记按“未缓存”处理，不会被当成正文返回或计入完成度。
- 漫画读路径：`Store::open_comic` 解析 `oread.json`（或反推 CBZ），页地址统一为
  `oread-img://<sha256(book_url)>/<文件名>`。`/api/comic/chapter` 直接返回这些本地地址，
  `/api/book/image` 在解析书源之前先识别该 scheme 并直读目录文件，因此**没有书源、源站
  下线也能读已入馆漫画**；`/api/book/images/meta`、`/k` 漫画页与 `/api/book/toc` 同样目录优先。
  图片代理的 WebP→灰度 JPEG、长条切片与 ETag 逻辑与数据库图片完全共用。
- `/k`（Kindle/Silk）与 SPA 同源：`/k` 的目录（`ensure_chapters`）先读 OPF spine / `oread.json`，
  `/k/read` 的正文先读章节文件；命中后管理员编辑与离线阅读立即生效，未命中才查缓存/回源。
  正文按语义块服务端分页：文字按行预算切页，插图单独成页并走 `/api/book/image`（`eink=1`）；
  表格按行转文本、每页重复表头，公式用回退文本。书源已失效或不存在时合成一个「馆藏」书源，
  阅读路径按目录实际形态选择正文或漫画。
- 管理员编辑（`library_store::edit` / `library_store::files` + `/api/library/book/edit*`）：
  只改已归一化的目录内容。覆盖元数据、结构化正文（TipTap 提交 HTML，服务端重新解析成语义块）、
  文字书章节新建/删除/排序、封面与漫画单页。元数据复用
  `/api/library/book/meta`，**先写 `content.opf` / `oread.json`**，再刷新派生索引与标签缓存；
  正文与图片直接写文件，
  再按「正文/图片 → `nav.xhtml` → `content.opf`」或「图片 → `oread.json` → `ComicInfo.xml`」更新。
  每本书一把写锁，所有保存用 `oread:revision` 做乐观锁（冲突 409）。图片以文件内容识别格式并
  决定扩展名（只接受 JPEG/WebP），避免把非图片写进目录。本地图片 URL 带 `?v=<revision>`：
  换页/换封面后 URL 变化，图片缓存与 ETag 自动失效。
  - 正文编辑器：TipTap 按需加载，只暴露块级格式（段落/标题/列表/代码块/分隔线/插图），内联标记关闭；
    表格/公式/注音/内嵌 SVG 等没有对应节点，后端扫描原始 XHTML 把这类章节标记为只读并引导到文件编辑器，
    保存接口再做一次白名单校验（原始 HTML 有损标签或解析出 `Table`/`Math` 时返回 `400`）。插图上传
    按内容哈希写 `OEBPS/images/` 并登记 OPF，正文模型只保存相对 `src`，预览用自定义 NodeView 解析成
    `oread-img://`，避免把浏览器 URL 写回 XHTML。
  - 章节结构：新章 ID 只增不减，重排只改 `spine` / `nav.xhtml`，旧 href 永不改名；
    删除会同时移除正文文件，且至少保留一章。新建/删除/重排返回旧→新章号映射，
    服务端据此更新每个用户库的阅读进度、书签与 `dur_chapter_index`；被删章节的进度夹到合法范围，
    指向被删章节的书签删除。单个用户库失败只记日志，不回滚已完成的目录修改。
  - 元数据补齐（`library_store::meta::ensure`）：首次触碰一本书就建骨架目录并写入 OPF /
    `oread.json`，书名缺失时统一写「未命名书籍」，**绝不拿 `book_url` 当书名**。之后只补空字段，
    已有真实值（包括管理员编辑）不覆盖。列表、采购单、临时缓存与书架因此始终显示同一书名。
    运行时没有「从 DB 修补文件」的反向逻辑；`library_books` 的元数据列已在迁移
    `0006_drop_metadata.sql` 中删除。
  - calibre 式文件编辑（`library_store::files`）：对文字书枚举目录文件树，按书内相对路径读/写
    任意文本或 JPEG/WebP，支持跨文件字面量/正则替换、语义块预览与 Check book。写入仍走同一把
    书锁与原子写；保存非 OPF 文件时只把 OPF 的 `oread:revision` / `dcterms:modified` 文本节点
    替换掉，不重建 manifest，手工加的字体/样式条目不会被覆盖。路径解析拒绝绝对路径与 `..`，
    章节图片的 `../images/...` 由专用解析器在书目录内回退。
  - 内容净化（`library_store::files::purify_all` + `/api/library/content/{scan,clean}`）：
    把替换规则从「阅读输出时」移到「落库文件维护」。管理员勾选书籍与规则，先 dry-run 扫描
    XHTML 章节里的命中并查看样例，再一次性写回。多条规则共享一次读取与一次原子写，按规则分别
    统计命中；写回后推进 OPF 修订号并刷新 `index.db`。漫画与没有 XHTML 正文的书直接返回书级错误，
    不阻塞同批其他书。单批上限 50 本，单文件/总匹配数沿用文件编辑的安全阀。
- EPUB 导入（`library_store::import` + `/api/library/import*`）：两步式。inspect 把上传包流式
  写入 `library/.import/<token>/source.epub`，解压到同目录 `book/`，校验并清理后返回摘要与
  三层查重；commit 才按用户选择搬进 `collection/`、写 `library.db`、刷新索引与占用，并跑一次
  Check book。布局以压缩包内所有内容文件的**公共父目录**为基准整棵树平移到 `OEBPS/`，OPF
  改名为 `OEBPS/content.opf`、重写 `container.xml`，只重写 manifest href（允许 `..`，不能越出
  书根），章节 / CSS / 图片之间的相对链接保持原样。原 nav 丢弃，按 OPF 重新生成；章节标题取自
  `oread:chapter-title` → nav → NCX → `<title>` → 首个标题 → 文件名。清理阶段拒绝外网资源、
  SVG 图片条目（`image/svg+xml`；章节内联 `<svg>` 允许）、脚本 / iframe / object / embed /
  事件属性 / `javascript:` / meta refresh，以及路径穿越、加密条目与压缩炸弹。查重依次为文件 SHA-256 → 正文指纹（纯文本不足 64 字符不生成）→
  书名 + 作者；覆盖只允许馆藏书，沿用原 `book_url`、书架位置与 `collected_at`，修订号递增。
  暂存目录超过 24 小时在下次上传时清理。
- CBZ 导入（`library_store::import_cbz` + `/api/library/import/cbz`）：同一套两步流程
  （inspect 解压到 `.import/<token>/book`，commit 搬入 `collection/`）。ZIP 条目先做路径
  穿越 / 加密 / 条目数 / 单条与总大小 / 压缩比检查，图片再按文件头识别格式
  （JPEG / PNG / WebP / GIF），其余条目跳过并告警。图片按自然序扁平化为
  `{章:04}-{页:03}.{ext}`，同一父目录算一章、根目录固定第 1 章；随后写 `oread.json` 与
  `ComicInfo.xml`（标准字段 `Title` / `Writer` / `Series` / `Number` / `Genre` / `ISBN` /
  `Summary` / `Publisher` / `LanguageISO` / `Year-Month-Day` / `PageCount`，`Pages` 逐页写
  `Type`（封面 `FrontCover`，其余 `Story`）与已知宽高/字节数）。`Number` → `series_index`，
  `Genre`（逗号/分号/中文标点分隔）→ `subjects`，`ISBN` → `isbn`，`Writer` 缺失时回退 `Penciller`。
  入库时 `kind='comic'`、`book_source_type=2`、`tier='collection'`，刷新索引与占用；
  查重与 EPUB 相同，内容指纹为按页顺序的「扩展名 + 图片字节」SHA-256。覆盖导入要求目标
  也是漫画；EPUB 覆盖同样拒绝漫画。CBZ 不复制独立封面文件：优先取 `ComicInfo.xml`
  的 `<Pages><Page Type="FrontCover" Image="N"/></Pages>`，缺省第一页，写进
  `oread.json` 的 `cover`（列表读成 `oread-img://` 本地图片地址），书卡与详情直接复用。
- 运维检查：`boranlib doctor` 只读比对「目录 ↔ `index.db` ↔ `library.db`」，报告解析失败的
  目录、索引滞后/残留、目录存在但 DB 没有（馆藏列表里看不到）、DB 有但目录缺失（该书当前不可读）。
  `--rebuild-index` 先重建索引再检查；`--sync-db` 隐含重建，并把孤立目录补登成书目
  （手工放进 `collection/` 的书目录因此能在列表里出现）。有需要处理的问题时退出码 1，
  便于脚本/定时任务报警。`--check-books` 再对馆藏文字书逐本跑 Check book（与编辑器同一套规则），
  汇总错误/警告与打不开的目录；漫画只计数，`temp/` 不体检。
- 导出（`library_store::pack`）：直接按 store-only ZIP 原样打包目录——EPUB 把
  `mimetype` 放第一条、随后 `META-INF/container.xml`；CBZ 把 `ComicInfo.xml` 放第一条并排除
  内部边车 `oread.json`。目录不存在或形态不符时直接 409，不再回退逐章/逐页生成；
  因此导出的字节与磁盘上的书一致（包括管理员编辑结果）。

### 4.2 数据库分工（现状）

- **`shared.db`**：账户、书源、导入账本、体检语料。全局一份。
- **`library.db`**：馆藏目录层，全局一份。`library_books`（`book_url`、`tier`、来源 `origin`/`origin_name`、`book_source_type`、查重指纹、`checked_at` 目录刷新时间、用量与访问时间等运行状态）、`library_identifiers` / `library_tags`（从书目录刷新的派生缓存，供搜索/筛选）、`library_jobs`/`library_job_items`（采购单）。书目元数据、目录、正文与漫画图片都不在库里，只存书目录。
  - `tier=collection`：馆藏，永久保存，不自动淘汰；只有管理员能移出或删除。
  - `tier=temp`：临时缓存，按 `last_accessed_at` 做 TTL 回收（默认 30 天），每小时后台清理。
  - **不设容量上限**，只做占用监控；`/api/healthz` 与 `/api/library/stats` 暴露分层占用。
  - **元数据以书目录为唯一权威**：书名、作者、系列、语言、出版社、出版日期、标识（ISBN 等）、标签都只存在 `content.opf` / `oread.json` / `ComicInfo.xml`，`library_books` 的元数据列已在迁移 `0006_drop_metadata.sql` 删除。`library_identifiers` / `library_tags` 只是供搜索与筛选的派生缓存（`library_store::meta::sync_extras` 从文件刷新），任何路径都不反向覆盖书目录；星级、私人标签留在用户库。读写接口见 [API.md](API.md) 6.12.3。
  - **详情页自动映射**：书源可选配 `seriesName` / `seriesIndex` / `tags` 详情规则（非 Legado 标准字段）；未配 `tags` 时把 `kind` 按 `,，、/;` 拆成标签。只填馆藏层空缺，管理员改过的值不会被书源覆盖；写入后同步书目录的 OPF/ComicInfo，导出直接带上。
- **`users/<uid>.db`**：书架、阅读状态（`reading_status`）、阅读进度、设置、书签、替换规则、书源登录态（`book_vars`/`book_cache`）、个人覆盖字段。物理分桶，连接池有 LRU 上限。`book_meta.total_chapter_num` 保留为馆藏权威值的副本，书架进度口径不变。
  - `reading_status`（`book_id` 主键，`status ∈ want/reading/finished`）与书架解耦。UI 只提供在读 / 已读；`want` 保留在数据层兼容旧数据，并在「未读」筛选里与无状态同组。阅读进度写入会自动把未标记/想读推进到在读，已读不回退。
- **正文读取**：先按书目录读章节文件，命中直接返回；未命中才抓取，目录存在时写入章节文件，否则本次结果不落盘。
  - `tier=collection` 的书**不按 TTL 过期**：正文、目录、漫画图片都直接读书目录，书源失效后已入馆的书仍可打开。
  - 回源失败时不再有旧缓存可回退，正文/目录直接返回错误；已落盘的章节不受影响。
- **采购单**：入馆时排队，`library_worker` 在服务端整本下载（默认 1 任务 × 3 章并发），进程重启后把 `running` 放回队列断点续跑；剩余磁盘低于 `LIBRARY_DISK_FLOOR_MB`（默认 1 GiB）时暂停，交互阅读不受影响。
- **冷却与来源回填**：任务开始前查 `source_health.cooldown_until`，冷却中的书源把任务推迟到冷却结束（`library_jobs.updated_at` 即「下次可执行时间」），先跑别的书；worker 加载到真实书源后回填馆藏书目缺失的 `origin` / `origin_name` / `book_source_type`。
- **漫画图片**：馆藏漫画由 worker 把解密后的原始字节下载到内存，整章直接写进书目录（`oread.json` 页表 + 扁平图片文件）；单张 > 2 MiB 只留清单不落盘，整章 > 256 MiB 放弃。`/api/book/image` 直接读目录里的 `oread-img://` 文件，不再有 BLOB 回退；墨水屏灰度/WebP 转码变体仍运行时生成，不落盘。
- **体积预估**：`POST /api/library/comic/estimate` 抽 3 章 × 2 图，只探测响应头（`Range: bytes=0-0` 优先），按 `book_url + source + uid` 缓存 30 分钟；估算只警告不硬拦，前端展示区间与「抽样估算，以实际下载为准」。
- **图片缓存**：进程内 LRU（`image_cache::stats()`），与正文分开预算。
- **规则缓存**：`<data_dir>/cache/rule/`，仅 `cache.getFile/putFile` 可写。
- **搜索任务（`shared.db`.`search_jobs`）**：两段式搜索的元数据与最终快照。运行期进度以进程内注册表（`books_search_job`）为准；任务收尾时把 `books/errors` 写入 `snapshot_json`。内存只保留运行中 + 最近 20 个已完成任务（完成后再留 10 分钟），数据库保留每用户最近 50 个。`/api/search/result` 内存未命中时回退数据库快照，游标翻页继续复用 `rank_bucket/rank_seq`。进程启动时把上次遗留的 `running` 行标为 `interrupted`，避免前端永远轮询一个不会动的任务。
- **搜索取消语义**：`/api/search/jobs/cancel` 置取消标志并 `notify_one()` 唤醒调度循环；立即停止取新源、丢弃在飞请求，未完成的源计入 `cancelled`（不写源健康、不算站点失败），已完成结果保留。运行中的任务必须先取消才能移除。

## 5. 前端（SPA）

- Svelte 4 + Vite，产物 `server/web/dist`，由 `ServeDir` 托管。
- **信息架构**：一级导航为「图书馆 / 书架 / 我的」，管理员额外看到「管理」；阅读统计在「我的」页内以卡片直接展示 KPI（7/30/90 天可在卡片内切换），不再需要跳转；`#/stats` 只保留为历史深链。采购不占任何菜单，只保留图书馆页头入口（`#/acquire`）。登录后默认落在书架（`/` 与 `/shelf` 等价）。阅读器全屏覆盖，不占一级导航。顶部没有全局搜索/退出通栏：搜索留在图书馆与书架页内，退出在侧栏底部（手机在底部导航最右）。管理员侧栏与「我的」都有「管理视图」开关（`localStorage.oread_admin_view`，默认开启）：关闭后前端按普通读者渲染，仅保留开关；服务端权限始终按真实角色判定。
- **三种角色**：`admin`（管理图书馆、用户、书源）、`user`（浏览馆藏、自行借阅）、`readonly`（只看书架，书籍由管理员分配，不能借阅/归还）。只读账号的导航没有「图书馆」，目录接口强制 `shelf=1`，详情 / 正文只放行已分配的书；借阅、归还、批量书架写操作返回 403。家庭账号由管理员在「管理 → 用户」新建（指定角色）、改角色、停用/启用、分配/收回书籍；自助注册默认关闭（仅 `BORANLIB_ALLOW_REGISTRATION=1` 时供开发/测试使用）。
  - `pages/Catalog.svelte`：图书馆（全局馆藏）与书架（当前账号已借阅 + 个人阅读状态）共用同一目录组件；状态 tabs 为 全部 / 未读 / 在读 / 已读（「未读」= 无状态或历史 `want`；`want` 仍保留在数据层但 UI 不再提供）、搜索、排序、网格/列表、维度筛选、分页与多选（状态 / 加入书架 / 移出书架）。URL query 是唯一状态源。管理员在图书馆页头看到「采购」；管理视图下每本书直接带「编辑」与「移出馆藏」，不再需要单独的馆藏维护页。
  - `pages/BookDetail.svelte`：`#/book?url=...`，元数据、标签、标识、目录、简介、阅读状态与书架操作。
  - `pages/Browse.svelte`：作者 / 系列 / 标签 / 出版社 / 语言索引，点击跳到带筛选的图书馆。
  - `pages/Acquire.svelte`：`#/acquire?tab=local|online`，采购的唯一入口。本地导入用 `lib/LocalImport.svelte`，同页展示永久馆藏 / 临时缓存 / 磁盘 / 搜索任务统计与入馆规则；在线书源下再分「发现搜书 / 书源管理 / 采购单 / 临时缓存 / 内容净化」。在线搜索结果卡对管理员提供「入馆」，直接调用 `POST /api/library/collect` 并排队整本下载；阅读产生的临时缓存统一在「在线书源 → 临时缓存」里补入馆或删除。采购单（后台整本下载队列）独立为 `admin/PurchaseOrders.svelte`。
  - `pages/Account.svelte`（我的）：个人账户与改密、阅读排版、阅读模式与主题、内联阅读统计卡片（KPI 复用 `lib/StatsKpi.svelte`，卡片内直接切换 7/30/90 天，区间与 `#/stats` 共用 `oread_stats_days`）以及书架状态（在读 / 未读 / 已读 / 在书架）。阅读排版与阅读器 Aa 面板共用 `lib/ReadingLayout.svelte`（字号、行距、页宽、字体族、主题同一套选项与边界）；「我的」用滑块并在保存时提交，阅读器用步进按钮即时生效。桌面布局是显式的「统计整行 + 左右两栏 + 底部操作条」，左右栏各自连续堆叠卡片（`.settings-cols` / `.settings-col`），不靠自动网格排布，避免一张高卡片把另一列撑出大段空白。管理员额外看到「管理视图」开关。正文净化属于内容生产流程，全局缓存占用/清理属于管理端运维，均不在这里。
  - `pages/admin/Admin.svelte`：`#/admin?tab=overview|users`，只保留总览、用户与只读「系统状态」（`admin/SystemHealth.svelte`）；不再有「系统入口」卡片，用户入口只在 tabs 里。系统状态对管理员额外显示数据根目录、馆藏目录、索引库、共享库、用户库与导出目录的真实路径（`/api/healthz` 的 `storage`，仅管理员返回）。用户页支持新建用户（指定角色）、改角色、停用/启用、分配/收回书籍。采购、书源、发现与内容净化都移到 `/acquire`，避免两套入口。
  - **二级页面导航**：`#/book`、`#/browse`、`#/acquire`、`#/admin`、`#/stats` 统一在页头左侧用 `lib/BackLink.svelte`（文字 + 箭头，无边框/无底色，桌面 32px、移动端 44px 触控高度）返回上一级，不再用页面各自实现的文字链接。
  - `pages/admin/CollectionAdmin.svelte`：现在只承担临时缓存列表（`TempCache.svelte` 的包装入口），标注来源、下载进度与占用，管理员可「入馆」或删除。永久馆藏的编辑与移出已回到图书馆首页，不再有单独的馆藏维护页。采购单队列拆到 `admin/PurchaseOrders.svelte`。
  - Kindle / 老设备入口固定在桌面侧栏「主导航」下方，不再占「我的」卡片。
- **路由是 hash 路由**（`lib/router.js`，无第三方依赖）：`ServeDir` 没有 SPA 回退，hash 刷新 / 分享 / 后退都可用；阅读器仍是 overlay 状态，不进路由。
- 首屏只静态引入 Login / Catalog；Browse、BookDetail、Stats、Account、Admin、Acquire 与 Reader、ComicReader 均 `import()` 懒加载，失败有可见错误与重试。
- **阅读器独立目录 `src/reader/`**：`Reader.svelte`、`ComicReader.svelte`、`Reader*.svelte`、`reader*.js` 与其单测都在这里。硬规则：`reader/` 只能 import `./` 与 `../lib/`，**不许 import `pages/`**——管理端组件里的 `object-fit`/`transform`/`vw` 会让 KPW3 阅读页白屏，而故障现场在别处。门禁 `node scripts/check-reader-boundary.mjs`（CI 的 web job 已接入）。
- **PC 与移动端共用同一阅读器**：不按 UA 分叉，只按视口/触控/键盘调整页宽、手势与控制栏；`/k` 是唯一的第二套前端（服务端渲染，无业务 JS）。
- **跨页与仿真翻页**：分页/仿真模式下，窗口宽度 ≥1080px 自动双页（本机 `oread_spread` 可强制单页/双页），桌面正文栏最大 1560px、两栏各约 780px；窄屏保持单页。仿真翻页用当前正文 DOM 快照做 3D 纸张：前进时旧右页绕书脊翻到左半、背面是新左页，后退反向；左右半各有静态垫层，翻页结束与真实滚动位置无缝衔接。每次翻页都递增 `turn.id` 并用 key 重建覆盖层，否则连续快翻会复用同一个 DOM 而跳过 CSS animation。翻页层先以暂停态（`run=false`，停在 0° / 180°）挂载，等两帧确认旧页已经绘制后才滚动底层并加 `run` 启动动画；快速连翻时按逻辑页号计算旧页偏移，所以每次按键都会重新播动画，也不会先露出目标页。章节边界同样走这一层纸：先用旧页盖住视口，预取新章并按首页 / 末页排版，把新页贴到纸背（前进 / 跨页后退）或正面（单页后退）后再启动动画；非仿真模式或加载失败回退 `openChapter`。`reader/` 内的 `transform` 只作用于阅读器覆盖层，不影响 `/k`。
- **阅读器视口稳定性**：顶部控制栏与分页底栏都是覆盖层（绝对定位），显示/隐藏不改变正文视口尺寸，因此**不会重新分页**，当前页文字保持不动。只有真实视口变化（全屏、窗口缩放、横竖屏）或用户改字号/行距/页宽/跨页时才重排；重排先抓「当前视口开始处的段落」作为锚点，重排后把该段放回页首，而不是按章内比例漂移。重排只改布局，不重新请求正文。
- **阅读器与书架的功能边界**：阅读器不再提供「换源」与 VIP/付费角标——馆藏是导入后固定的一份内容，坏了由管理员重新导入；书架不再有分组、自动刷新目录与「新章节」角标，批量操作只保留借阅与归还。前后端相关接口、字段与测试已一并删除。
- **正文长期模型是语义块**（标题 / 段落 / 列表 / 代码块 / 分隔线 / 图片 / 表格 / 公式）：Web 与 `/k` 从同一份块数据各自渲染，不把书源 HTML 直接注入 DOM——插值天然防注入，分页与墨水屏布局也可预测。真表格保留表头与 `colspan` / `rowspan`，单格公式包装表与 1 行 2 图版式表仍走段落 / 图片；独立公式保留清理后的 MathML，`/k`、TXT 导出与搜索使用回退文本。Ruby 只保留底字（`rt` / `rp` 注音丢弃），`<hr>` 成为分隔块，`<sub>` / `<sup>` 的数字与运算符降级为 Unicode 上下标。`/api/book/content` 同时下发 `content`（HTML，给 `/k` 与旧客户端）和 `blocks`（Web 阅读器优先使用）；旧数据没有 `blocks` 时前端回退解析 HTML。
- 临时缓存页（`pages/admin/CollectionAdmin.svelte`，由 `TempCache.svelte` 包装）挂在 `/acquire?tab=online&sub=temp`，`#/acquire` 仅管理员可进入；入馆/删除/回收临时缓存按 `getRole() === 'admin'` 收口。管理页只是前端归类，后端每个管理接口的权限校验保持原样：`POST /api/book/cache-all`、`POST /api/book/cache/clear` 与 `/api/book/cache/trim` 同样要求管理员。
- 书卡统一用 `lib/BookCard.svelte`；封面统一走 `lib/BookCover.svelte`：`oread-img://` 本地封面用带 Bearer 的图片代理取 Blob 后渲染，在线书源的 http(s) 封面直连。页面只向上抛 `read`（或发现页的 `open`），由 `App.svelte` 的 `openReader(book)` 统一打开阅读器。
- 纯逻辑下沉在 `src/lib/`：`api.js`（请求封装，错误/URL 拆到 `apiErrors.js`、`apiUrl.js`）、`searchJobsModel`（任务状态/进度/时间纯函数）、`readingPrefs`、`theme` 等，均有 `node --test` 单测；阅读器相关的 `readerHtml/images/stats/auto/progress/gestures/math` 已随阅读器移入 `src/reader/`。
- 搜索任务共享状态在 `lib/searchJobsStore.js`：App 登录后轮询 `/api/search/jobs`（有运行中任务 2.5s、空闲 15s），退出时停止并清空；Discover 的 `SearchJobsPanel` 只读取 store，支持取消、移除与「查看结果」重新挂载（运行中继续轮询，已结束直接读快照）。
- 组件间共享 DOM 引用或双向状态用 Svelte 原生 `bind:`（如 `bind:scrollEl`），**不要**用函数 prop 在子组件 `$:` 里回传：函数 prop 每次 `$set` 都会被判定为“已变化”，容易形成「子更新 → 回传 → 父更新 → 重新 `$set` → 子更新」的更新回环；`bind:` 由编译器生成 `updating_*` 标志，结构上阻断反向回写。
- 渲染期异常兜底：`App.svelte` 监听 `error` / `unhandledrejection`，用原生 DOM 挂出可关闭的提示条与「重新加载」按钮。Svelte 的 `flush()` 抛错后调度器不会复位，之后所有状态更新都不再执行，因此不能依赖 Svelte 自身状态来提示错误。
- **不使用浏览器原生 `confirm` / `alert`**：`lib/dialog.js` 提供 `confirmDialog` / `alertDialog`（返回 Promise），`lib/DialogHost.svelte` 在 App 根部统一渲染。Esc 取消、Enter 确认都在捕获阶段处理并截断，避免对话框关闭后页面自己的快捷键又被触发一次。
- 阅读偏好与 eink 主题走 CSS 变量；墨水屏样式门禁见 [EINK_STYLE.md](EINK_STYLE.md)。

### 5.1 页面骨架与控件规范

- **层级**：一级导航（侧栏/底栏）→ `.tabs`（页面分区）→ `.subtabs`（页内子分区，下划线式）→ `.seg`（表单分段控件，只用于主题/模式等选项，不是导航）。
- **页头**：所有页面用 `lib/PageHead.svelte`，结构固定为「返回行（可选）+ 标题行」。返回行独立在上，用 `lib/BackLink.svelte`；标题行是 `<h2>` + `.page-count` meta + `.page-actions`。顶级页（图书馆、书架、我的）不传 `backTo`，因此不渲染返回行。
- **嵌入页**：`Users`、`Sources`、`ReplaceRules`、`CollectionAdmin`、`Discover` 嵌在 `Admin` / `Acquire` 内时不渲染页头或重复 `<h2>`；数量/筛选/刷新等操作放进 `.toolbar`，卡片内标题用 `<h3>` 或 `.section-head`。
- **纵向节奏**：页面主体统一包 `.page-stack`（`display: grid; gap: 12px`），其直接子元素 margin 归零，间距只由 gap 负责；不要在每个卡片上另写 `margin-bottom`。
- **指标卡**：统一 `.stat-grid / .stat-card / .stat-label / .stat-num / .stat-note`；嵌在已有卡片内时加 `.flat` 去掉第二层边框。Stats 与 Account 共用 `lib/StatsKpi.svelte`。
- **控件尺寸**：卡片圆角 12、输入/按钮 8、badge/chip 999；控件高度桌面 36、移动 44，mini 控件 32/36。链接形式的按钮用全局 `.btn-link`（主操作）与 `.ghost-link`（次操作），不再各页复制样式。
- **移动端**：`.page-actions` 不再强制整行，单操作保持自然宽度、多操作自然换行；`.tabs` 铺满并可横向滚动；`.stat-grid` 固定两列；`.subtabs` 保持下划线式以区分一级 tabs。

## 6. `/k` 与 SPA 的边界

- `/k`、`/k/toc`、`/k/read`、`/k/search`、`/k/login`、`/k/logout`、`/k/_selftest` 是服务端渲染的 HTML（`table` 布局、ES5 友好），**不含业务 JS**。
- `/k/search?key=...` 只创建后台搜索任务并 303 到 `/k/search?job=...`：运行中渲染带 `<meta http-equiv="refresh">` 的进度页（2 秒），完成后从任务快照本地分页。翻页链接只带 `job`，与 SPA 共用同一套 `search_jobs` 元数据、调度和证据；离开页面任务继续跑，进程重启后仍可读数据库快照。
- 仅有三类诊断脚本按需注入：错误兜底 `K_GUARD_JS`、视口标定 `K_VP_JS`、自报探针 `K_PROBE_JS`；它们只打点，不改变阅读行为。
- Kindle/Silk UA 访问 `/` 会被 303 到 `/k`；`/k` 埋点写 `DATA_DIR/logs/k-metrics-*.jsonl`。

## 7. 工程门禁

| 范畴 | 命令 |
|---|---|
| Rust | `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`（工具链固定 `rust-toolchain.toml`） |
| 前端 | `npm test`（`node --test`）、`npm run build`、`npm run check`（svelte-check） |
| 阅读器边界 | `node scripts/check-reader-boundary.mjs` |
| 预算 | `node scripts/check-budget.mjs`（`scripts/budget.json` 为唯一阈值来源） |
| 墨水屏 | `node scripts/eink-lint.mjs` |
| 快照 | `powershell -File scripts\golden-check.ps1`（只读接口 + 临时空库） |

CI（`.github/workflows/ci.yml`）分层为 `rust` / `web` / `eink` / `migrations`；三平台 release 构建只在 tag 或手动触发时跑。
