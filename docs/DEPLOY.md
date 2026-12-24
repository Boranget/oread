# OpenStick 一键部署

> 适用：Windows 本机 → OpenStick（Debian 11 / aarch64 / systemd）。
> 脚本：`scripts\deploy.ps1`（PowerShell 5.1+）。仓库内不写入设备地址与任何凭据，
> 地址用 `-Device` 或 `OREAD_DEVICE` 传入，认证走 ssh-agent / `~/.ssh/config` / `-SshKey`。
> 正式发版流程见 `docs/RELEASE.md`；本脚本是“构建 + 上传 + 安装 + 回滚”的自动化封装。

## 0. 一条命令

```powershell
# 在仓库根目录执行
.\scripts\deploy.ps1 -Device 192.168.1.191
```

脚本会依次完成：

1. `scripts\build-release.ps1` 交叉编译 `aarch64-unknown-linux-musl`（Zig linker，静态链接）
2. `npm --prefix server/web run build` 生成 `server\web\dist`
3. 打包 `dist/` 并计算二进制、前端包、`index.html` 的 SHA-256
4. **单次** SSH 探测（失败立即停止：不重试、不扫网段）
5. `scp` 上传到安装目录（`/opt/boranlib/.upload-<stamp>.*`），远端先核对 SHA-256；通过后备份旧二进制 / 旧 `dist`
6. 新二进制先写 `boranlib.new.<stamp>` 再 `mv` 原子替换（避免覆盖运行中文件的 `Text file busy`）
7. `systemctl restart boranlib`，轮询 `http://127.0.0.1:3000/healthz`
8. 健康检查失败：先停服务再恢复旧二进制与旧 `dist` 并重启，打印 `journalctl`，退出码非 0

设备地址也可以放进环境变量，避免每次输入：

```powershell
$env:OREAD_DEVICE = '192.168.1.191'
.\scripts\deploy.ps1
```

需要非 root 用户、非默认端口或指定私钥时：

```powershell
.\scripts\deploy.ps1 -Device 192.168.1.191 -User admin -Port 2222 `
    -SshKey "$env:USERPROFILE\.ssh\id_ed25519"
```

### 认证方式

- 默认用户 `root`；`-Device` 写成 `user@host` 或传 `-User` 可覆盖。
- **推荐密钥登录**：本机 `~/.ssh/config` 建 Host 条目（`IdentityFile` 指向 OpenStick 私钥），
  或每次传 `-SshKey`。仓库不保存任何私钥。
- 用密码登录也能部署，但脚本会建立多次连接（1 次探测 + 3 次上传 + 1 次执行），
  密码模式下可能提示多次；密钥模式无提示。

## 1. 设备不可达时：离线预演

设备换网络、当前连不上时，用 `-DryRun` 只做本机构建、打包与校验：

```powershell
.\scripts\deploy.ps1 -DryRun                              # 完整构建 + 打包
.\scripts\deploy.ps1 -SkipBuild -SkipWebBuild -DryRun     # 复用已有产物，最快
```

- 不会执行任何 `ssh` / `scp`。
- 产物在 `%TEMP%\boranlib-deploy\<UTC时间戳>\`：`dist-<stamp>.tar.gz`、`deploy-<stamp>.sh`。
- 可用 Git Bash / WSL 离线检查远端脚本语法（脚本生成的远端脚本是纯 LF）：

```powershell
& 'C:\Program Files\Git\bin\bash.exe' -n "$env:TEMP\boranlib-deploy\<stamp>\deploy-<stamp>.sh"
```

## 2. 参数

| 参数 | 默认值 | 说明 |
|---|---|---|
| `-Device` | `$env:OREAD_DEVICE` | 设备 IP 或 `user@host`；`-DryRun` 时可为空 |
| `-User` | `root` | `-Device` 不含 `@` 时拼接为 `user@host` |
| `-Port` | `22` | SSH 端口 |
| `-SshKey` | 无 | 私钥路径；默认走 ssh-agent / `~/.ssh/config` |
| `-Binary` | 交叉编译产物 | 直接指定现成的 aarch64 静态二进制（常用于部署已核对过的 Release 产物） |
| `-TargetDir` | `<repo>\cache\targets\target-musl` | 交叉编译输出目录（兼容 `OREAD_TARGET_MUSL`） |
| `-SkipBuild` | 关 | 跳过 cargo 交叉编译 |
| `-SkipWebBuild` | 关 | 跳过 `npm run build`，直接用现有 `server\web\dist` |
| `-DryRun` | 关 | 只构建打包，不连接设备 |
| `-RemoteRoot` | `/opt/boranlib` | 设备安装目录 |
| `-Service` | `boranlib` | systemd 服务名 |
| `-HealthUrl` | `http://127.0.0.1:3000/healthz` | 远端健康检查地址 |
| `-ConnectTimeoutSec` | `8` | SSH 连接超时 |
| `-HealthTimeoutSec` | `60` | 重启后等待 healthz 200 的秒数 |

## 3. 设备侧布局

脚本只动这三处：

```
/opt/boranlib/boranlib                       # 静态二进制（755 root:root）
/opt/boranlib/web/dist/                      # 前端静态文件
/opt/boranlib/data/                          # 数据库，脚本不读写
```

不改 `boranlib.env`、不重装系统、不动 nginx 配置、不改网络接口。

> **换服务器/重建部署**：管理员在「管理 → 数据迁移」页可导出整站 zip（共享库、
> 馆藏库、所有用户库与书目录），在新服务器上传导入后重启即可；导入前的旧数据会
> 整体移动到 `backups/pre-restore-<时间>/`。仍建议在升级前后各自保留一份手工备份。

### 3.1 反向代理 gzip（手动，部署脚本不覆盖）

设备上的 nginx 站点配置（如 `/etc/nginx/sites-available/boranlib`）建议开启 gzip。
应用本身只给 `/k` 挂压缩层，网页端的 JS/CSS/JSON 由 nginx 压缩；Funnel 或慢链路下收益最大：

```nginx
gzip on;
gzip_vary on;
gzip_proxied any;
gzip_comp_level 5;
gzip_min_length 1024;
gzip_types text/plain text/css text/javascript application/javascript
           application/json application/xml text/xml image/svg+xml application/manifest+json;
```

改完先 `nginx -t`，再 `systemctl reload nginx`。验收：

```bash
curl -sI -H 'Accept-Encoding: gzip' http://127.0.0.1:8080/assets/<主 JS> \
  | grep -Ei 'content-encoding|vary|content-length'
```

应看到 `Content-Encoding: gzip` 与 `Vary: Accept-Encoding`。设备实测：
主 JS 149KB → 49.8KB、Reader chunk 99.9KB → 37.9KB、Reader CSS 21.5KB → 3.5KB。

## 4. 回滚

### 自动回滚

以下任一情况会触发，脚本会恢复旧二进制 / 旧 `dist` 并重启：

- 二进制安装失败
- 前端包结构异常或解压失败
- `systemctl restart` 失败
- `HealthTimeoutSec` 内 healthz 未返回 200

自动回滚后仍会再轮询一次 healthz；若仍失败，日志明确提示“请人工介入”。
回滚前会先 `systemctl stop`，避免覆盖运行中的二进制导致 `Text file busy`。
脚本以远端输出的 `REMOTE_RESULT=ok` 作为成功标记，不只依赖 SSH 退出码。

### 手动回滚

```bash
TS=<部署输出的 STAMP>
systemctl stop boranlib
cp -a /opt/boranlib/boranlib.bak.$TS /opt/boranlib/boranlib
rm -rf /opt/boranlib/web/dist
tar xzf /opt/boranlib/web/dist.bak.$TS.tar.gz -C /opt/boranlib/web
chown -R root:root /opt/boranlib/web/dist
systemctl start boranlib
journalctl -u boranlib -n 50 --no-pager
```

### 数据库不在自动回滚范围内

脚本只回滚程序与前端。**跨迁移版本升级前**，按 `docs/BUILD.md` §11.1 手工备份
`/opt/boranlib/data/`（至少 `shared.db`、`users/*.db`、`library.db` 与 `library/` 书目录）；
若新版本已执行迁移、必须回退数据库，用那份备份覆盖后再启动。

### 元数据删列升级（`0006_drop_metadata.sql`）

`library_books` 的书目列已删除，元数据只以书目录里的 `content.opf` / `oread.json` /
`ComicInfo.xml` 为准。升级前按顺序做：

1. 停服务，整套备份 `data/`（含 `library.db`、`library/` 与 `users/`）。
2. 用旧版本确认每个书目都有对应书目录与 `content.opf` / `oread.json`；缺失的先用旧版本打开
   一次或在旧库补齐，不要把 `book_url` 当书名。
3. 运行 `boranlib doctor --rebuild-index`，确认输出「扫描 N 个目录，写入 N 行」且没有解析失败。
4. 启动新二进制；迁移会自动删除 `library_books` 的 10 个元数据列。之后 `doctor --check-books`
   与列表、采购单、临时缓存应显示同一份书名。

迁移后若需回退，只能用第 1 步的整库备份覆盖，不能只回滚二进制。

### 整机数据迁移（导出 / 导入）

换服务器时不必手工拷库：管理页「数据迁移」会打包 `manifest.json`、三个库
（`shared.db`、`library.db`、`users/*.db`）与 `library/` 书目录，**不含** `backups/`、
`logs/`、`cache/`、`exports/` 和可重建的 `library/index.db`。

- 导出：管理员点「生成导出包」，服务端先 `VACUUM INTO` 快照再写 zip。下载链接 2 小时内
  有效；几十 GB 的包走浏览器原生下载，不经过 Blob 内存。
- 导入：上传后只做**解压 + 校验 + 暂存**（`.restore/`），**不会当场替换数据**。确认管理页
  显示「等待重启」后重启 `boranlib`；启动时会在打开任何数据库之前把现有 `shared.db`、
  `library.db`、`users/`、`library/` 整体移到
  `data/backups/pre-restore-<UTC 时间>/`，再放入导入包。
- 导入失败或想放弃：在管理页点「取消导入」，或删除 `data/.restore/pending.json` 后重启；
  当前数据不受影响。若标记损坏或暂存目录丢失，启动日志会报错并把标记改名为
  `pending.failed-<时间>.json`，服务照常使用旧数据启动。旧数据备份不会自动删除，
  确认无误后再手工清理。
- 导入要求目标服务版本不低于导出包 `manifest.version`；包内只允许
  `shared.db`、`library.db`、`users/*.db`、`library/{collection,temp}/**`，含 `..`、
  绝对路径或符号链接的包会被整体拒绝。

## 5. 部署后验收

```bash
systemctl is-active boranlib
systemctl is-enabled boranlib
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:3000/healthz
journalctl -u boranlib -n 50 --no-pager
sha256sum /opt/boranlib/boranlib
sha256sum /opt/boranlib/web/dist/index.html
```

- 二进制 / `index.html` 的 SHA-256 应与脚本输出一致。
- `healthz` 连续多次 200。

## 6. 常见问题

| 现象 | 原因 / 处理 |
|---|---|
| `无法连接 <device>` | 设备不在同一网络。属正常现象：停止流程，不要反复重试、不要扫网段。网络恢复后再执行 |
| `PATH 中找不到 ssh/scp` | 安装 Windows OpenSSH 客户端（设置 → 应用 → 可选功能） |
| `npm run build` 失败 | 先 `npm --prefix server/web ci`；或已有可用 `dist` 时加 `-SkipWebBuild` |
| `找不到 aarch64 二进制` | 去掉 `-SkipBuild` 重新编译，或用 `-Binary` 指向现成产物 |
| healthz 一直非 200 | 看脚本打印的 `journalctl`；常见为迁移失败（`VersionMismatch`）、端口占用、`boranlib.env` 配置（弱口令 / JWT secret） |
| 前端 404 / 白屏 | 检查 `/opt/boranlib/web/dist/index.html` 是否存在、nginx root 是否指向 `web/dist` |
| 上传很慢 | 静态二进制约 10 MB，属正常；避免在设备上编译 |
| `上传文件缺失` / `校验失败` | 远端没收到 `/opt/boranlib/.upload-<stamp>.*` 或哈希不符；脚本会在改动任何文件前中止。检查设备磁盘空间、目录权限、网络后重跑 |
| `Text file busy` | 旧版脚本直接覆盖运行中的二进制。新版先写 `boranlib.new.<stamp>` 再 rename，回滚也会先停服务；直接重跑即可 |
| 迁移校验和失败 | 说明产物内嵌迁移换行或内容与库不一致。不要改库绕过，先按 `docs/BUILD.md` §11.2 闸门核验 |

### 关于“只装 Release 产物”

默认约束是优先装 GitHub Release 产物。需要严格遵循时，先下载并复算
`SHA256SUMS.txt`，再用 `-SkipBuild -Binary <release>\boranlib-linux-aarch64` 部署。
本脚本默认从当前仓库构建，适合“本地修复后尽快上机验证”；正式发版仍走 tag + CI。

## 7. 收尾

```bash
# 部署成功后可清理旧备份（确认新版本稳定后再删）
rm -f /opt/boranlib/boranlib.bak.*
rm -f /opt/boranlib/web/dist.bak.*.tar.gz
rm -f /opt/boranlib/.upload-*
rm -f /tmp/deploy-*.sh
```

本机暂存目录也可整体删除：`Remove-Item -Recurse "$env:TEMP\boranlib-deploy"`。
