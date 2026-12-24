# KPW3 真机照片分析（中间稿）

> 说明：原片已复制为 ASCII 名 `analysis/photos/01.jpg … 10.jpg`（原件未动）。10 个文件均为有效 JPEG（头 `FF :8 FF`）。
> 本稿先记录已读的 01、02，其余照片继续补入；最终版见 `report.md` / `capabilities.json`。

## 已读照片与对账

| 序号 | 原文件名 | 内容 | id | SRV 时间 | 对账结果 |
| --- | --- | --- | --- | --- | --- |
| 01 | AWTZ2}~8_ZJGH3RBM{C{GV5_tmb.jpg | `/plain` 页（无 JS），**倒置 180°**，左右两侧被裁，值全为 n/a | 不可读（id 区被裁到画面外） | 不可读 | 无对应 JSON |
| 02 | IQ0_4JDBO[WK]J[DM2C]A26_tmb.jpg | `/` 完整整页（含浏览器地址栏），清晰 | RHLB | 2026-11-02 22:09:38 | **无对应 JSON**（本机 reports 仅 4 条 Chrome 记录：9SD5/CLT9/SN86/LDZF） |

- 01 页面可见服务端头：Accept `text/html,application/xhtml+xml,xm...`、Accept-Encoding `gzip`、Accept-Language `zh-CN`、Remote-Addr `192.168.1.64`；底部自检行为 `(无JS, 未自检)`。
- 02 地址栏 `192.168.1.30:8000/`，页面 `JS OK`；AF 指向的服务端与照片拍摄端为同一台内网机器（非本机 192.168.1.55），其 `reports/` 不在本机，因此 **这批照片没有对应 JSON**，不能做 JSON 逐项比对。

## 02 页读数（逐项）

顶部：`KPW3 PROBE v1.0.0` | `SRV 2026-11-02 22:09:38` | `JS OK` | id `RHLB`；无红色 OVERFLOW。

- A1：let **MISS**、const **OK**、箭头 **MISS**、模板串 **MISS**、class **MISS**、解构 **MISS**、默认参数 **MISS**、for...of **MISS**、展开 **MISS**
- A2：Promise/fetch/Symbol/Map/Set/WeakMap/Object.assign/Array.from/Array#includes/String#startsWith/Number.isNaN 全 **MISS**；JSON **OK**、Date.now **OK**
- A3：localStorage **OK**、sessionStorage **OK**、XMLHttpRequest **MISS（假阴性：C3 显示上报 OK RHLB）**、WebSocket **MISS**、canvas **OK**、canvas2d **OK**、requestAnimationFrame **OK**、addEventListener **OK**、FileReader **MISS**、Blob **MISS**
- A4：ontouchstart **NO**、onclick **YES**、maxTouchPoints **n/a**
- B1：flex **NO /block**、grid **NO /block**、fixed **OK /fixed**、sticky **OK /absolute**、border-radius **NO /丢弃**、box-shadow **OK**、transform **OK**、transition **OK**、opacity **OK**
- B2：20vw/calc/clamp 均显示 `OK 10?px`（右侧被屏幕边缘裁切，数值待核）；object-fit **OK**；monochrome **NO**；update:slow **NO**；hover:hover **NO**；pointer:coarse **NO**
- C1：inner `1072 × 1268?`、outer `1072 × 1232?`、screen `1072 × 1448`、avail `1072 × 1448`、DPR **≈1.7964**、colorDepth 疑为 `8`（待核）、platform **Linux armv7l**、vendor **Apple Inc.**、language **zh-CN**、compatMode **CSS1Compat**、clientWidth **1072**
- C2：Accept `text/html,application/xhtml+xml,xm...`、Encoding `gzip`、Language `zh-CN`、Remote-Addr `192.168.1.64`
- C3：navStart→DOM ready **n/a**、navStart→load **n/a**（无 navigationTiming）、图片 0 张/失败 0、首个 JS 报错 **none**、XHR 上报 **OK RHLB**
- 自检行：`scrollHeight=1248 (body=1248) innerHeight=1248 无滚动 OK`
- 视觉带：D3 左块**看得到圆角**（与 B1 的 `NO /丢弃` 冲突，疑似前缀判定假阴性）；D4 左块**呈渐变**、右块纯色；D6 三列正常；D7 两列正常；D1/D2/D5 外观待逐张确认

## 初步暴露的探测缺陷（已在 v1.0.1 修）

1. `hasFn` 用 `typeof === "function"` → 老 WebKit 的 host object（XHR 等）被判 MISS；XHR 上报成功即为反证。
2. 触摸只看 `ontouchstart in window` 与 `maxTouchPoints` → 两项都缺时报“无触摸”，证据不足。
3. `cssTest` 的基线是 `width:100px`；`20vw` 被接受但计算仍回落到 100px 时会被判 `OK 100px`（假阳，待 v1.0.1 用基线与期望值双重判定）。
