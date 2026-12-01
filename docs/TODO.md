# Boranlib 待办（精简版）

> 只记录**尚未完成的工作**和**已经定下的决策**。接口字段看 [API.md](API.md)，代码与数据流看
> [ARCHITECTURE.md](ARCHITECTURE.md)，构建看 [BUILD.md](BUILD.md)，部署看 [DEPLOY.md](DEPLOY.md)。
>
> **部署策略**：不做旧设备数据迁移。上线或大版本升级时直接删除旧 `data/` 重新初始化，
> 不再为旧库保留兼容代码、迁移脚本或验证任务。

## 一、已确定不做（勿再排期）

- 音频 / 视频 / 音乐 / 游戏 / 正版音频内容。
- RSS、用户侧备份与恢复（WebDAV）、词典与翻译。
- 平台原生特性（通知栏、桌面组件、音量键等）、边角页面。
- WebView / `java.webView*` 桥、人机验证绕过、客户端签名算法。
- **可点击脚注 / 行内链接**：正文模型是块级的标题 / 段落 / 列表 / 代码 / 分隔线 / 图片 /
  表格 / 公式，不做行内锚点跳转；书源里的脚注标记与注释文本已按普通段落保留。要支持就得引入
  行内富文本，与「防注入、可预测分页、`/k` 复用」的取舍冲突。
- **书源编辑的服务端乐观锁**：书源由管理员单人维护；前端保存前会读回比对并二次确认，
  不做版本号 / 冲突接口。
- **移除 `library_chapters`**：目录与正文已以书目录为准，但该表仍承担章节级 `is_vip` /
  `is_pay`、`chapter_url → book_url` 反查与临时书 TOC 缓存；删表需要另建反查索引与付费标记
  存储，收益不足，保留。

## 二、当前优先

1. KPW3 真机回归：文字书与漫画各走一遍离线阅读（设备 `192.168.1.191` 恢复可达后）。
2. `/k` 分页计划缓存：按（章节修订 + 字号 + 视口 + 替换规则指纹）缓存，先用真机确认是否必要。
3. 移动端次级入口：桌面侧栏的图书馆快捷链接（未读 / 在读 / 已读 / 浏览维度）在手机上隐藏，
   目前由图书馆页内 tabs 与「浏览维度」入口承担；若后续入口变多再加抽屉。
4. 真实馆藏界面目视验收：接口级验收已覆盖导入 / 目录 / 正文 / 详情 / 分面 / 总览 / 状态、
   图片代理实际出图，以及 SVG 正文 / 封面、真表格、独立公式的块级断言；剩余
   `data/library/collection` 的界面目视验收，导入 2–3 本后在真实馆藏上走一遍。
5. 暂不排期：导出产物缓存、AZW3 生成/推送、PDF 导入（理由见第五节）。

## 三、已完成（保留记录，避免重复设计）

- **入馆入口与阅读器翻页**：在线搜索结果卡直接「入馆」（管理员，`POST /api/library/collect` 带种子元数据并排队整本下载），无需先产生临时缓存；临时缓存入口移到「在线书源 → 临时缓存」，馆藏维护只保留永久层。书源管理新增 JSON 直链导入（`POST /api/sources/import-url`，逐跳 SSRF 校验）。管理页移除「返回图书馆 / 去图书馆」。阅读器新增宽屏双页（`oread_spread` 自动/双页/单页）与 3D 仿真翻页（旧右页绕书脊翻出、背面接新左页，后退反向）。

- **阅读器 / 书架功能减法**：移除阅读器「换源」（`ReaderSwitch.svelte`）、目录 VIP/付费角标与提示条；移除书架分组、自动刷新目录、新章节角标及对应批量操作；`api.js` 同步删除死接口封装，失败文案改为「联系管理员重新导入」。后端路由、handler、字段与测试已删；旧 SQLite 物理列不再引用，不做迁移。

- **统一页面骨架与控件规范**：新增 `lib/PageHead.svelte`（返回行 + 标题行），所有二级页改用 `lib/BackLink.svelte` 文字返回；全局收敛 `.tabs / .subtabs / .seg / .page-stack / .section-head / .stat-* / .field*`，删除各页复制的 `.small`、`.ghost-link`、`.field*` 与局部 tabs/指标卡样式。`Admin`、`Users`、`CollectionAdmin`、`SystemHealth`、`Sources`、`ReplaceRules`、`Discover` 去掉嵌入时的重复页头；馆藏维护的档位切换改为 `.subtabs`，统计区间 `.seg` 不再折行；移动端页头、tabs、指标卡与用户行统一断点规则。

- EPUB 归一化收尾：`<sub>` / `<sup>` 的数字与运算符降级为 Unicode 上下标（字母保持原样，
  避免 `1st` 变成 `1ˢᵗ` 破坏搜索）；`epub:type="pagebreak"` **不整块跳过**——HTML 解析器
  不认非空元素的自闭合写法，整块跳过会把后续文字一起吞掉，页码标记按空内容保留。
  `/healthz` 补进程累计写盘量（Linux）与图片 LRU 命中率。
- CBZ 导入：与 EPUB 共用两步 inspect / commit（新增 `/api/library/import/cbz`）。
  安全解压后按自然序扁平化为 `{章:04}-{页:03}.{ext}`，同一父目录分章、根目录固定第 1 章，
  写 `oread.json` + `ComicInfo.xml`（含出版社与日期），入库 `kind='comic'` /
  `book_source_type=2` / `tier='collection'` 并刷新索引与占用。接受 JPEG / PNG / WebP /
  GIF，坏图与非图片条目跳过并告警；查重复用文件 SHA-256 + 按页内容指纹 + 书名/作者。
  真实 CBZ 验收已改为走导入接口：4 本 / 81 页全部导入、页表与章节图片一致、首图经代理
  出图，重复上传命中文件查重；管理端上传同时接受 `.epub` / `.cbz` 并显示漫画页数。

- 表格 / MathML / SVG 正文（P0/P1/P2）：新增 `Block::Table`（`caption` / 行 / 单元格
  `colspan` / `rowspan` / 表头）、`Block::Math { mathml, text }` 与 `Block::Divider`；
  只把多行多列、无图片的真表格转成 `Table`，单格公式包装表与 1 行 2 图版式表继续按段落 /
  图片走。固定版式 EPUB 的 `<svg><text><tspan>` 按 `transform` 与文档顺序还原行并分组为
  段落，`<svg><image>` 还原为图片块。Ruby 只保留底字（`rt` / `rp` 注音丢弃），`<hr>` 成为
  分隔块，`figure` / `figcaption` / `details` / `summary` 等补齐块边界。Web 阅读器用真
  `<table>`、`<hr>` 与浏览器 MathML 排版；`/k` 表格按行分页并重复表头、公式用回退文本、
  分隔线用文本行；EPUB / TXT 导出与搜索走同一套降级。真实书验收：`Sous le vent` 13 个 SVG
  页恢复 10 页文字 + 2 页图片（仅 1 页真空白），`诡秘之主` SVG 封面出图，`EPUB 3.0
  Specification` 识别 34 个表格块，线性代数 1264 个公式块且 505 个单格公式表未变成数据表，
  绘本版式表未变成数据表。导入清理也覆盖独立 `.svg` 文件（脚本 / 事件属性 / 远程资源）。

- 真实 EPUB 兼容性：解析 XML 前清理 UTF-8 BOM 与 `<!DOCTYPE>`（含单引号 PUBLIC/SYSTEM
  与内部子集）；非 UTF-8 的 XHTML / CSS（真实书里常见 Shift_JIS 注释）不再让整次导入失败；
  纯 SVG 封面 / 空页返回空正文而不是 404；详情页目录在 `library_chapters` 为空时回退书目录；
  排版过的 XHTML / MathML 不再按源码换行拆段。23 本真实 EPUB 验收：全部导入、正文失败 0、
  详情目录与 `/api/book/toc` 一致。

- 个人图书馆信息架构：一级导航为图书馆 / 书架 / 我的，管理员额外看到「管理」；统计入口
  收进「我的」（路由仍为 `#/stats`）。入馆 / 采购不占菜单，只保留图书馆页头入口（`#/acquire`），
  入馆、书源、发现与替换规则统一收在这里，管理页只保留总览、用户与系统状态。书架是独立页面
  （已借阅 + 个人状态），状态 tabs 为 全部 / 未读 / 在读 / 已读；`want` 只保留在数据层兼容旧数据。
  首页已移除，登录默认落在书架；顶部全局搜索/退出通栏也已移除，搜索留在图书馆与书架页内。
  前端为 hash 路由（`#/library`、`#/shelf`、`#/book?url=...`、`#/acquire?tab=...`、`#/admin?tab=...`），
  书卡统一进详情页，阅读器仍为全屏 overlay。后端只读聚合
  `GET /api/library/{catalog,book,facets,home}` 与 `POST /api/bookshelf/status`；个人状态落独立表
  `reading_status`，不改动馆藏落盘结构。
- 三种角色与管理视图：`admin` / `user` / `readonly`。只读账号只看书架，不能借阅/归还，
  书籍由管理员分配；目录、详情与正文接口都按书架收口。管理员可新建用户（指定角色）、改角色、
  停用/启用、分配/收回书籍。侧栏与「我的」提供「管理视图」开关（localStorage 记忆，默认开启），
  关闭后前端按普通读者渲染，仅保留开关；服务端权限仍按真实角色。
- 信息架构收尾：「我的」内联阅读统计卡片（KPI 抽到 `lib/StatsKpi.svelte`，格式函数在
  `lib/statsFormat.js`，与 `#/stats` 共用 7/30/90 天偏好），保留「完整统计」入口；管理页
  移除「系统入口 → 用户」卡片，用户入口只保留在 tabs；`#/book`、`#/browse`、`#/acquire`、
  `#/admin`、`#/stats` 统一用 `lib/BackLink.svelte` 返回上一级，修掉入馆页返回按钮无样式
  的问题，移动端按 44px 触控高度显示。
- 封面显示：馆藏 EPUB / CBZ 的封面是 `oread-img://` 本地地址，统一由 `lib/BookCover.svelte`
  走带 Bearer 的图片代理取 Blob 后渲染；CBZ 入库时优先 ComicInfo FrontCover、缺省第一页写入
  `cover_url`；在线书源的 http(s) 封面继续直连。- 替换规则作用域：归一化后只服务在线书源正文（站点广告 / 水印 / 反爬提示）；本地导入的
  EPUB / CBZ 没有 `origin`，不再经过替换规则，避免误伤正文。

- 正文语义块（标题 / 段落 / 列表 / 代码块 / 图片 / 表格 / 公式）：服务端解析、章节 XHTML
  读写、`/api/book/content` 的 `blocks`、Web 阅读器按块渲染、`/k` 按行预算分页且插图单独
  成页。列表保留层级与有序/无序样式；代码块用 `<pre>` 保留换行与缩进，`/k` 单独成页；
  表格保留表头与合并单元格，`/k` 按行分页并重复表头；独立公式保留清理后的 MathML。
- 插图原图入目录：按内容哈希写入 `OEBPS/images/`，只收 JPEG / WebP；读路径改写成
  `oread-img://`，墨水屏转码只在读取时生成。
- 漫画阅读：单页 / 连续滚动切换、100%–300% 缩放、邻近页预取与 objectURL 回收。
- 馆藏列表：排序 / 分页改用 `index.db`（书名 / 作者），搜索覆盖书名、作者、系列、标签；
  索引不可用时回退 `library.db`。
- 元数据：EPUB 导出带书源封面；详情页自动映射系列、系列序号、标签（只补空缺）。
- 管理员编辑 v1：改正文段落、改元数据、换封面、换漫画单页；含图片块的章节暂不支持整章覆盖。
- calibre 式文件编辑：文字书的文件树、源码编辑、跨文件字面量/正则替换、语义块预览、
  `Check book` 校验；写入仍以书目录为唯一权威，OPF 只推进修订号不重建。
  `Check book` 还会检查目录一致性：spine 缺 nav 项、nav 项不在 spine、spine 重复引用、
  manifest 孤立 XHTML、章节来源 URL 重复。
- EPUB 导入 v1：管理员上传 DRM-free EPUB，流式落盘后解压到 `.import/<token>/`，以内容文件
  公共父目录为基准整体平移进 `OEBPS/`（保留章节 / CSS / 字体 / 图片原结构），OPF 改名为
  `content.opf` 并只重写 manifest href；注入 `book-url` / 修订号 / 章节标题，重新生成 nav。
  文件 SHA-256 → 正文指纹 → 书名+作者 三层查重，命中后可选覆盖 / 新增 / 取消；覆盖只限
  馆藏书，保留书架位置与 `collected_at`，修订号递增。表格 / 列表 / 公式按语义块读写。
- 馆藏体检 `boranlib doctor --check-books`：对 `collection/` 下所有文字书跑一次只读 Check book，
  汇总错误/警告与打不开的书目录；warning 不影响退出码。
- 前端入口：书源校验 / 检查更新、规则导入导出 / 试跑、用户管理、书架批量操作均已可用。
- 文档：README、CHANGELOG 与部署 / 构建 / 架构 / API 文档已收敛。

## 四、后续可做（非阻塞）

- 章节增删 / 拆分 / 合并、漫画页数量调整：需要同时维护 OPF spine、nav 与页表，
  目前交给管理员直接改文件树 + `Check book` 兜底。
- 文件树里的二进制资源（字体/音频）只读，替换需自行下载后覆盖。
- 编辑视图的实时预览只渲染语义块（标题 / 段落 / 列表 / 代码 / 图片 / 表格 / 公式），
  不执行书内 CSS/JS；这是有意的安全边界。

## 五、工程改进（可选）

- 拆 Rust workspace：`rule_engine` / `entities` 独立 crate，减少整包重编。
- 进程 RSS、图片 LRU 命中率、累计写盘量（Linux）已接入 `/healthz`。
- 明确不排期：
  - AZW3 生成 / 推送：需要 kindlegen / calibre，不符合纯 Rust 单二进制约束。
  - PDF 导入：需要 MuPDF / Poppler 等 C 依赖，与 musl 交叉编译和无 C 工具链约束冲突。
  - 导出产物缓存：EPUB / CBZ 已是目录原样打包，命中缓存需处理修订失效与磁盘占用，收益不足。

## 六、环境事实（不是本项目 bug）

- 部分真实书源自身配置错误、已失效或触发风控；不因此改解析器。
- 多数站点校验 `Referer`，封面直链返回 403；前端用占位图。
- 首次启动偶发 SQLite `disk I/O error (4618)`，清理 WAL/SHM 后恢复，根因未复现。
- musl 产物在 `AAAA=NXDOMAIN` 误答的 DNS 后面会把解析直接判失败；
  现象像“所有书源都连不上”，换网络即恢复。
- KPW3 的硬约束见 [KPW3.md](KPW3.md) 与 [EINK_STYLE.md](EINK_STYLE.md)。
