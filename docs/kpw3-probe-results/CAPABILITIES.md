# KPW3 真机能力速查（探针工具目录版）

> 数据源：`reports/20261103-172026-B4YFGB.json`（探针 **v2.1.0**，run `B4YFGB`，2026-11-03 17:20:26，总耗时 **7,564ms**；10 块全到、`js_errors=0`、`post_failures=0`）。
> 用途：在改 `/k`、SPA 或漫画阅读器之前，先查这张表；**未测项一律不写成结论**。
> 仓库文档版：`D:\boraget\oread\docs\KPW3.md`（同口径，以仓库文档为评审口径）。
>
> **旧口径勘误（勿引用）**：v2.0 run `KHMQCT` 的「32KB 76.92KB/s」和「PNG/GIF ≈1.8s（JPEG 2s 超时）」是**探针缺陷/污染**——G 块 2.8s 截断后，中断的 256KB 响应仍在途，拖慢了随后的 H 图片请求。它们不代表设备能力，v2.1 复测已作废。

## 1. 设备基线

| 项 | 实测值 | 备注 |
|---|---|---|
| 可用视口 `innerWidth × innerHeight` | **1072 × 1268** | 一屏按 1072 宽、1268 高设计 |
| `outerWidth × outerHeight` | 1072 × 1232 | 含浏览器外壳，不能当内容高度 |
| `screenWidth × screenHeight` | **1072 × 1448** | `availWidth/availHeight` 同为 1072 × 1448 |
| devicePixelRatio | **≈1.7964** | 非整数；位图按约 1.8x 准备，但受体积约束 |
| 亚像素 | **不支持**：0.5px → 0 | 布局只用整数 px |
| colorDepth / pixelDepth | 8 / 8 | 与旧 WebKit 一致 |
| 插件 / MIME | 0 / 0 | 无 PDF/Flash 等插件 |
| platform / vendor | `Linux armv7l` / `Apple Inc.` | vendor 为 WebKit 自报，不代表硬件厂 |
| language / languages | `zh-cn` / 空 | 不能依赖 `navigator.languages` |
| compatMode | `CSS1Compat` | 标准模式 |
| JavaScript UA | `AppleWebKit/534.26+` | 页面内 `navigator.userAgent` |
| HTTP UA | `AppleWebKit/531.2+ ... Kindle/3.0+` | 服务端实收请求头 |
| **UA 一致性** | **不一致** | `ua_mismatch=true`（534.26 vs 531.2）；**UA 不能判能力**，一律以实测为准 |
| 时区 | **UTC，offset_minutes=0** | 日期/时间必须服务端格式化，客户端不要用本地 `Date` |
| cookie / localStorage | enabled=true；localStorage 100KB 可写 | cookie 本次验证可用，见 §4 |

## 2. CSS 布局与视觉（16 项）

| 能力 | 结论 | 证据数值 |
|---|---|---|
| `display:flex` | **不可用** | `computed_display=block`；三子块 `top=[0,20,40]`、`left=[0,0,0]`、`is_row=false` |
| `display:grid` | **不可用** | `computed_display=block`、`computed_columns=""`、`two_columns=false`；坐标已相对宿主：`child_lefts=[0,0]`、`child_tops=[0,20]`、`coords_relative_to=host` |
| `display:-webkit-box` | **可用** | `computed_display=-webkit-box`、`is_row=true`、`left=[0,60]` |
| `float` | **可用** | `left=0/100`、`same_top=true`；可做多列 |
| `vw` | **不可用（宿主回落）** | `declared_accepted=false`、`style_readback=""`；`20vw` → **320px**（期望 214.4px），320px 等于宿主宽度，`fallback_used=true` |
| `vh` | **不可用（宿主回落）** | `declared_accepted=false`、`style_readback=""`；`20vh` → **0px**（期望 253.6px），`fallback_used=true` |
| `calc()` | **不可用（宿主回落）** | `declared_accepted=false`、`style_readback=""`；`calc(100px + 20px)` → **320px**（期望 120px），`fallback_used=true` |
| `clamp()` | **不可用（宿主回落）** | `declared_accepted=false`、`style_readback=""`；`clamp(40px,50px,60px)` → **320px**（期望 50px），`fallback_used=true` |
| `position:fixed` | **可用（仅回读）** | `computed_position=fixed`、`rect=(0,0)`；未做二次视觉核验 |
| `position:sticky` | **不可用** | `computed_position=static`、声明回读为空 |
| `border-radius` | **可用** | `computed_radius=10px`；`-webkit-border-radius` 同样 10px |
| `box-shadow` | **可用** | `rgb(0,0,0) 2px 2px 2px 0px` |
| `transform` | **不可用** | `computed_transform=""`；30×30 元素 rect 未变化 |
| `transition` | **不可用** | `computed_duration=""`、`computed_property=""` |
| `opacity` | **可用** | `computed_opacity=0.5` |
| `object-fit` | **不可用** | `computed_object_fit=""` |

补充：`matchMedia` 可用，但 `(monochrome)`、`(hover:hover)`、`(pointer:coarse)`、`(update:slow)` 全为 `false`，不能做“墨水屏专属”媒体查询分支。

## 3. JavaScript 运行时与网络（16 项）

| 能力 | 结论 | 证据数值 |
|---|---|---|
| `XMLHttpRequest` | **可用** | `typeof=object`；GET 8B 返回 200/8B（`xhr.elapsed_ms=193`，证据已并入 `xmlhttprequest` 记录） |
| `WebSocket` | **部分：可构造** | `constructed, readyState=0`；**握手/连通性未验证** |
| `FileReader` | **部分：可构造** | `constructed, readAsText present`；**实际读取未验证** |
| `FormData` | **可用** | construct+append ok |
| `Promise` | **不可用** | `typeof=undefined` |
| `fetch` | **不可用** | `typeof=undefined` |
| `Map` / `Set` / `WeakMap` | **不可用** | 均 `undefined` |
| `Symbol` | **不可用** | `undefined` |
| `Object.assign` | **不可用** | `undefined` |
| `Array.from` | **不可用** | `undefined` |
| `Array.prototype.includes` | **不可用** | `undefined` |
| `String.prototype.startsWith` | **不可用** | `undefined` |
| `navigator.sendBeacon` | **不可用** | `undefined` |
| `CSS.supports` | **不可用** | `undefined` |
| 其它可用 | `JSON`、`Date.now`（**分辨率 1ms**）、数组 forEach/map/filter/indexOf/sort、字符串 split/trim/replace、`matchMedia`、`getComputedStyle`、`querySelector`、`addEventListener` | C 块 23 PASS / 14 FAIL |
| `Blob` | **不可用** | `'[object BlobConstructor]' is not a constructor` |

## 4. 存储、绘图与媒体（8 项）

| 能力 | 结论 | 证据数值 |
|---|---|---|
| canvas 2: / `getImageData` | **可用** | fill+getImageData ok，1ms |
| canvas `toDataURL` | **不可用** | PNG/JPEG 均返回 `data:,`，长度 6 |
| WebSQL | **部分：仅构造器** | `openDatabase` 为 function；`html5_databases=undefined`；未验证建库/事务 |
| IndexedDB | **不可用** | `indexedDB/webkitIndexedDB=undefined` |
| Service Worker | **不可用** | `serviceWorker=undefined` |
| Cache API | **不可用** | `caches=undefined`（`applicationCache` 仍为 object，不建议依赖） |
| localStorage | **可用（100KB）** | 请求 102400B，`write_ok=true`，回读 102400，6ms |
| cookie | **可用（本次验证）** | `write_ok=true`、`delete_ok=true`、`raw_cookie_after_write="kpw3probe=1"`；`/latest` 判定后续请求 Cookie 头含 `kpw3persist=1`（**YES**） |

## 5. 图片格式

| 格式 | 结论 | 证据数值 |
|---|---|---|
| JPEG | **可用** | 解码 640×480：**267ms**、draw **245ms**；H 块加载 **425ms**（`status=loaded`） |
| PNG | **可用** | 64×64，**440ms** |
| GIF | **可用** | 1×1，**439ms**；1×1 GIF data URI **208ms** |
| WebP | **不可用** | `onerror`，438ms，width/height=0 |

`slow_load` 分支本次未触发（所有图片均在 5s 内 `loaded` 或 `onerror`）。

## 6. 语法边界

只有 `const` 能解析（语义未验证）；其余 15 类 ES6 语法全部 `SyntaxError: Parse error`。

| 语法 | 结果 | 语法 | 结果 |
|---|---|---|---|
| `const` | 可解析（语义未验证） | `let` | SyntaxError |
| 箭头函数 | SyntaxError | 模板字符串 | SyntaxError |
| 默认参数 | SyntaxError | 数组解构 | SyntaxError |
| 对象解构 | SyntaxError | `for...of` | SyntaxError |
| `class` | SyntaxError | 数组展开 | SyntaxError |
| 对象简写 | SyntaxError | 计算属性名 | SyntaxError |
| generator | SyntaxError | async 函数 | SyntaxError |
| 可选链 `?.` | SyntaxError | 空值合并 `??` | SyntaxError |

**可行基线**：纯 ES5 + XHR + JSON + DOM + localStorage；单页脚本/资源体积 ≤100KB。

## 7. 性能与网络

| 场景 | 实测 | 解读 |
|---|---|---|
| 32KB 下载 | **328ms，97.56KB/s**（`got_bytes=32768`，complete） | 其中 **TTFB 323ms**，实际传输约 4ms；小文件由延迟主导，约 **0.3s/请求** |
| 256KB 下载 | **816ms，313.73KB/s**（`got_bytes=262144`，complete） | **下完了，不是超时**；TTFB 171ms，body 约 645ms（约 397KB/s） |
| DOM 插入 1000 节点 | **51ms**（移除 22ms） | 200 节点插入 12ms |
| 两万字正文排版 | **68ms**（5000 字 17ms） | 超长章节仍需分页/分段 |
| JPEG 解码 | 267ms（draw 245ms） | 图片页切换要预取 |
| PNG / GIF 加载 | **440ms / 439ms** | 本次单张约 0.44s；仍建议预取 2–3 页 |

## 8. 三条设计红线

| # | 红线 | 要求 |
|---|---|---|
| 1 | 布局与视觉 | 不用 flex、grid、vw、vh、calc、clamp、transform、transition、object-fit；用 px + float/百分比 +（必要时）-webkit-box；圆角/阴影/透明度可用 |
| 2 | 不做动画 | rAF 与 transition 都不存在；交互反馈只做静态样式或整页刷新 |
| 3 | 图片预算 | 单张 ≤100KB，预取 2–3 页，优先 JPEG；PNG/GIF 本次约 0.44s（仍预取）；WebP 不可用 |

另：设备时区 UTC，所有日期文本由服务端格式化。

## 9. 未测项（任何报告都不得据此下结论）

| 项 | 状态 | 说明 |
|---|---|---|
| 触摸 / 多点触控 | **未验证** | 数据为 `touch:"not_tested"`、`maxTouchPoints=undefined`、`ontouchstart=false`；本 run 未做 touchstart/touchmove/touchend，`(pointer:coarse)=false` 也不能反推“不支持触摸” |
| 触控目标尺寸 | **未验证** | 没有命中区域/最小点击尺寸测试 |
| 图片内存上限 | **未验证** | 只测 640×480 JPEG 与 64×64 PNG，无大图/OOM 压力样本 |
| `display:table` | **未验证** | 探针没有 table 用例 |
| `box-sizing` | **未验证** | 未测 content-box/border-box 差异 |
| `em` / `rem` | **未验证** | 只测 px 与 0.5px；vw/vh/calc/clamp 的失败不能外推到 em/rem |
| 字体族 / 字形 | **未验证** | 没有字体枚举与字宽/行高度量；`plugins=0` 不代表 serif/sans-serif 可用性 |
| 横竖屏切换 | **未验证** | 只确认当前竖屏媒体查询，没有旋转后重测 |

## 10. 版本与复测口径

- 本表全部数值来自 **v2.1.0 真机 run `B4YFGB`**（`D:\tools\oread\tools\kpw3-probe\reports\20261103-172026-B4YFGB.json`）：10 块全到、`completed=true`、`js_errors=0`、`post_failures=0`、总耗时 **7,564ms**。
- v2.1 的采集口径（本表已按此更新）：
  - 吞吐只按 `got_bytes`（实收字节）计算；未完成时 `kb_per_s=null` 且 `incomplete=true`；下载超时 6.5s。
  - `vw/vh/calc/clamp` 带 `declared_accepted` 与 `fallback_used`，320px 明确标注为宿主宽度回落。
  - grid 子块坐标相对宿主（`coords_relative_to=host`），不再给屏幕绝对坐标。
  - 图片超时 5s；拿到尺寸但未触发 onload 记 `slow_load`，不算 FAIL。
  - cookie 记 `raw_cookie_after_write`、`delete_ok`，持久化由 `/latest` 对照后续请求的 `Cookie` 头。
  - `Date.now` 分辨率忙等 ≥20ms 取最小正差值：**1ms**（`samples=14`、`span_ms=20`、`loops=3185`）。
  - A 块输出 `ua_mismatch/ua_note`，C 块 XHR 真下载证据并入 `xmlhttprequest` 记录。
  - `/plain` 与 `/latest` 直接展示 §9 未测项清单。
- **不要引用 v2.0 `KHMQCT` 的 76.92KB/s 与 1.8s 图片加载**：那是探针 2.8s 截断与在途响应污染的结果。
- 探针端点：`GET /`（自动采集）、`GET /latest`、`GET /plain`、`POST /api/report`、`GET /assets/*`。
