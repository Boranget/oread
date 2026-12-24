# KPW3 真机探测报告（v1.0.1 定稿 + 10 张照片分析）

## 一、探测代码修正（v1.0.1）

| # | 问题 | 旧实现 | 新实现 | 影响 |
| --- | --- | --- | --- | --- |
| 1 | 存在性判定假阴性 | `hasFn` 要求 `typeof x === "function"` | `exist()`：`typeof x !== "undefined" && x !== null`，返回 `OK /object`、`OK /function`；可调用者追加 `new x()` 试探，显示 `+new` / `newX` | 老 WebKit 的 host object（XHR 等 `typeof` 为 `object`）不再被误判 |
| 2 | 触摸证据不足 | 只看 `ontouchstart` + `maxTouchPoints` | 新增 `TouchEvent in window`、`ontouchstart in documentElement`、`document.createTouch`、`createEvent('TouchEvent')` 四项；再加 60×60“点我”方块，挂 `touchstart/touchmove/touchend/mousedown/click` 计数，格内显示 `TS0 TM0 TE0 MD0 CK0` | 触摸从“属性推断”升级为“真触发” |
| 3 | vw / calc / clamp 假阳 | 基线 `width:100px`，回读非空即 OK | 与期望值比对（`|px - want| <= 2` 且 `px !== 100`），输出 `OK 214px` / `NO 100px` | 照片里 D5 的黑条证明 vw 其实无效 |
| 4 | border-radius 假阴 | 直接写 `borderRadius` | 失败时回退 `WebkitBorderRadius`，成功显示 `OK /-webkit` | 解释“探测 NO、视觉有圆角”的矛盾 |
| 5 | D7 假失败 | 两格 `49.5%` + 1px 边框 | 改 `48%` | D7 堆叠是换行，不是 float 失效 |

**结论翻转（以 v1.0.1 口径重读旧照片）**

- XMLHttpRequest：旧 `MISS` → **假阴性，已确证可用**（C3 上报 `OK RHLB`、07 号照片 `/last` 里有对应文件）
- 其余 A2 / A3 的 `MISS`：一律标“假阴性，v1.0.1 已修正”——但 Promise/fetch/Map/Set 等属于引擎本身没有，修正后预计仍为 MISS，需用 v1.0.1 复测确认
- 20vw / calc / clamp：旧 `OK 100px` → **假阳，实际不支持**
- border-radius：旧 `NO` → **疑似前缀假阴，实际可用**
- 触摸：旧“不支持” → **属性缺失，待 v1.0.1 点击测试确认**

## 二、v1.0.1 排版实测（定稿）

桌面 Chrome 精确视口 1072×1231、DPR 1（只用于数值验收，不代表真机）：

| 指标 | 实测值 |
| --- | --- |
| `documentElement.scrollHeight` | **1231** |
| `body.scrollHeight` | 1149 |
| `innerHeight` | 1231 |
| 差值 / 是否滚动 | **0 / 不滚动** |
| 红色 OVERFLOW 徽标 | 无 |
| 三列高 / 视觉带高 | 747 / 188 |
| verdict / 报错数 | `JS OK` / 0 |
| “点我”方块 | 60×60，点击后 `MD1 CK1`（无触摸屏故 `TS/TM/TE` 为 0） |
| XHR | `OK /function+new` |
| 20vw / calc / clamp | `OK 214px` / `OK 20px` / `OK 20px` |
| `/plain` | script 数 0、`NO JS`、`scrollHeight 1231` |
| ES5 门禁（服务端实际输出脚本） | **ES5_GATE_PASS**，14,649 B / 413 行 |
| `py_compile` | OK |
| `/report` → `/last` | `OK FRPP`，落盘 2,931 B，`/last` 200 |

> 单文件 `kpw3_probe.py` 可直接拷走：零第三方依赖、Python 3.8 语法、无硬编码绝对路径、`--port` 默认 8000、首次运行自动建 `reports/`。

## 三、照片分析

### 3.1 对账

| id | SRV 时间 | 照片 | 对应 JSON |
| --- | --- | --- | --- |
| RHLB | 2026-11-02 22:09:38 | 02、04、06、08、09、10 | 远端 `20261102-220939-RHLB.json`（07 号 `/last` 确证），**本机没有该文件** |
| 3N99 | 2026-11-02 22:11:08 | 05 | 无（`/plain` 页不上报） |
| 不可读 | 不可读 | 01、03 | 无（照片倒置且左右被裁，id 区在画面外） |

**这批照片没有可以本地打开的对应 JSON**，逐项能力只能以页面回读值为准，无法做字段级 diff。能确认的是 RHLB 这一轮在远端成功落盘。

### 3.2 能力矩阵（只列结论，全部为真机读数）

- **A1 ES6 语法**：`const` OK，其余（`let`、箭头、模板串、class、解构、默认参数、for...of、展开）全 MISS —— 六张照片完全一致。
- **A2 运行时对象**：`JSON`、`Date.now` OK；Promise/fetch/Symbol/Map/Set/WeakMap/Object.assign/Array.from/includes/startsWith/Number.isNaN 全 MISS。（旧口径，修正后需复测；这些多数是引擎本就没有）
- **A3 存储/网络/绘图**：localStorage OK、sessionStorage OK、XHR **假阴性（实际可用）**、WebSocket MISS、canvas OK、canvas2d OK、addEventListener OK、FileReader/Blob MISS（构造器型 host object，存疑）。**唯一分歧：requestAnimationFrame —— 02 读作 OK，06/09/10 读作 MISS，以多数为准，02 视为误读。**
- **A4 触摸**：`ontouchstart` NO、`onclick` YES、`maxTouchPoints` n/a —— 六张一致。**属性缺失不等于不支持触摸**，等 v1.0.1 点击测试。
- **B1 CSS 基础**：flex NO/block、grid NO/block、fixed OK/fixed（回读）、sticky OK/回退 absolute、border-radius NO/丢弃（**存疑，D3 有圆角**）、box-shadow OK、transform OK、transition OK、opacity OK —— 六张一致。
- **B2 单位/媒体查询**：20vw/calc/clamp 均 `OK 100px`（**假阳**）；object-fit OK；monochrome、update:slow、hover:hover、pointer:coarse 全 NO —— 六张一致。
- **C1 环境**：inner `1072 × 1268`、outer `1072 × 1232`、screen `1072 × 1448`、avail `1072 × 1448`、DPR `1.7964`、colorDepth `8`、platform `Linux armv7l`、vendor `Apple Inc.`、language `zh-CN`、compatMode `CSS1Compat`、deClientWidth `1072`、body `1072 × 1167`、scroll `0/0` —— 六张一致。
- **C2 请求头**：Accept `text/html,application/xhtml+xml,…`、Encoding `gzip`、Language `zh-CN`、Remote-Addr `192.168.1.64` —— 一致。
- **C3 性能**：navigationTiming 不存在（n/a）、图片 0/失败 0、首个报错 none、XHR 上报 `OK RHLB` —— 一致。
- **UA 矛盾**：页面内 `AppleWebKit/534.26+`，请求头 `AppleWebKit/531.2+ … Kindle/3.0+`；两套不一致。

### 3.3 视觉带判读（与回读值对照）

| 带 | 实际样子 | 判读 |
| --- | --- | --- |
| D1 flex 并排 | 三块**上下堆叠** | flex 确未生效，与 B1 一致 |
| D2 fixed 角标 | 虚线框内**无角标**，整页右下角也未见 FIXED | 回读说 fixed OK，但视觉没出现 → **fixed 仍未确认**（角标可能落在视口外的 20px 区） |
| D3 border-radius | 左块**圆角可见** | radius 实际可用 → B1 的 NO 是**假阴** |
| D4 渐变 | 左块渐变明显 | `-webkit-linear-gradient` 有效 |
| D5 vw 条 | **整格宽黑条**，不是 214px | vw 无效 → B2 的 `OK 100px` 是**假阳** |
| D6 三列 | 三列正常并排 | float + 百分比宽度可用 |
| D7 两块 49.5% | **上下堆叠** | 旧代码 49.5%+1px 边框换行，v1.0.1 已改 48%，与 float 能力无关 |

### 3.4 排版实测（真机）

- 可用视口：**1072 × 1268**；screen 1072 × 1448；DPR 1.7964。
- 与设计目标 1072 × 1231 相比：**内高多 37px 余量**，页面不会被裁。
- 自检行：06/08 显示 `scrollHeight=1268 (body=1268) innerHeight=1268 无滚动 OK`；02 曾读作 1248；07 的 `/last` JSON 记 `docSH 1167 / innerH 1268`。**老引擎口径自相矛盾**，一屏结论以“无 OVERFLOW 红标 + 整页入镜”为准。
- 无横向截断；01/03 两侧被裁是拍照取景，不是页面被裁。

### 3.5 只给结论的判定

| 问题 | 结论 | 依据 |
| --- | --- | --- |
| 能否跑 ES5 | **可以** | 真机实测：verdict `JS OK`、首个报错 none |
| 有无 flexbox | **没有** | 真机实测：flex NO/block，D1 堆叠 |
| `position:fixed` | **仍未确认** | 回读 OK，但 D2 视觉未见角标 |
| `vw` | **不可用** | 真机实测：D5 黑条占满整格，回读为假阳 |
| 字体/行宽 | **仍未确认** | 无专门测试项，只能看出默认字体、行高偏松，未见截断 |
| XHR / localStorage | **可用** | 真机实测：`OK RHLB` 落盘 + `/last` 有记录；两种 storage 均 OK |
| 触摸是否只有 click | **属性缺失，待 v1.0.1 点击测试确认** | `ontouchstart` NO、`maxTouchPoints` n/a；不写“不支持” |

### 3.6 对 `/k` 的影响

**被推翻的假设**

- 不能用 flex / grid 排版；不能用 vw / calc / clamp 定尺寸；不能用 ES6 语法（`let` 也不可用，`const` 只是 ES5.1 受限版）。
- 不能用 Promise / fetch，数据层只能走 XHR 回调。
- `monochrome`、`hover:hover`、`pointer:coarse`、`update:slow` 全不命中，做不了“墨水屏专属”媒体查询分支。
- `position:sticky` 只是 absolute 回退，滚动吸顶不可用。

**被证实的假设**

- px 布局可靠：float + 百分比宽度可用（D6 三列正常）。
- localStorage / sessionStorage 可用，可存阅读进度。
- XHR 可用，能走 JSON 接口。
- canvas + 2d、box-shadow、transform、transition、opacity 可用。
- `-webkit-linear-gradient` 可用；border-radius 实际可用（需前缀写法）。
- 标准模式（CSS1Compat），`documentElement.clientWidth = 1072`。

**没想到的能力 / 新事实**

- 纵向可用高 1268，比预期 1231 多 37px。
- DPR 1.7964（非整数），位图素材按 ~1.8x 准备。
- 页面 UA（534.26+）与请求头 UA（531.2+/Kindle/3.0+）不一致，服务端若有 UA 分支须以请求头为准。
- 客户端 IP 稳定为 192.168.1.64，可用于白名单。

**仍未确认**

- `position:fixed` 是否真可用；`requestAnimationFrame`（可能只有 webkit 前缀）；触摸事件；WebSocket / FileReader / Blob；字体与行宽。

## 四、逐张明细

| # | 页面 | id | SRV | 备注 |
| --- | --- | --- | --- | --- |
| 01 | `/plain` | 不可读 | 不可读 | 倒置 180°、左右被裁，值全为 n/a |
| 02 | `/` | RHLB | 22:09:38 | 整页含地址栏，最清晰；`192.168.1.30:8000/` |
| 03 | `/plain` | 不可读 | 不可读 | 同 01 |
| 04 | `/` | RHLB | 22:09:38 | 与 02 一致的读数 |
| 05 | `/plain` | 3N99 | 22:11:08 | `192.168.1.30:8000/plain`，`NO JS` |
| 06 | `/` | RHLB | 22:09:38 | 自检行 1268，可见 rAF MISS |
| 07 | `/last` | RHLB | — | 路径 `D:\projects\read\reports`；1 条 `20261102-220939-RHLB.json`；客户端 14:09:38 GMT+0000；`overflow_px 0` |
| 08 | `/` | RHLB | 22:09:38 | 自检行 1268 |
| 09 | `/` | RHLB | 22:09:38 | 与 06 一致 |
| 10 | `/` | RHLB | 22:09:38 | 与 06 一致 |

> 原片未动，分析用副本在 `analysis/photos/01.jpg … 10.jpg`（均为有效 JPEG，头 `FF :8 FF`）。看不清项写“不可读”，未做猜测。
