# Windows 1.3 新版本提醒：验收清单

设计：`docs/specs/2026-12-15-windows-update-reminder-design.md` §7。计划：`docs/superpowers/plans/2026-12-17-windows-update-reminder.md` 任务 7。
1.2.0 之后进入这一版的还有：无线连接步骤里的 Wi‑Fi 二维码（3d864cb）、发给 iPhone 的电池信息补充充电数据（0be1fbf）。

## 1. 自动化测试

- [x] `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings` 通过（2026-12-17，c039297）。
- [x] C# 测试 314 个全部通过（`windows/CellGlide.Tests` 下 `dotnet run`；这台机器的 .NET 10 SDK 不支持 `dotnet test` 的 VSTest）。

## 2. 新版本提醒（本机，2026-12-17）

用 `scripts/install-dev.ps1` 装开发版。本地假服务器在 `127.0.0.1:8765` 上提供 version 为 9.9.0 的 `latest.json`，用用户环境变量 `CELLGLIDE_UPDATE_BASE` 指过去。界面由用户在桌面上查看（见「测试中的发现」：自动化 shell 启动的界面会崩溃）。

- [x] 启动 60 秒后发出第一次检查：`GET /windows/latest.json`，User-Agent 为 `CellGlide-Windows/1.2.0`，结果写进 `%LOCALAPPDATA%\CellGlide\update.json`。
- [x] 用户确认：托盘面板「有新版本 9.9.0」，概览页提示条，关于页的状态和「检查更新」，更新对话框（复制命令、两个链接、忽略此版本、关闭），设置页「自动检查更新」开关（关掉后托盘和概览的提醒消失），概览页 × 忽略版本后只剩关于页。
- [x] 用户确认（c039297 重装后）：已知 9.9.0 时停掉假服务器、手动检查失败，关于页仍显示「有新版本 9.9.0」并能打开对话框。
- [x] 去掉覆盖地址、删除 `update.json` 后重启：向 `pkg.cellglide.com` 检查，记录为 1.2.0，不提醒。
- [x] `scripts/network-snapshot.ps1`：两轮安装测试前后的快照，`-Compare` 输出都是 `identical`。
- [ ] 发布后：装 1.3.0 的电脑不提醒（线上就是 1.3.0）；等下一版发布时再确认真实提醒。

## 3. 其他改动

- [x] 无线连接步骤里的二维码：iPhone 相机扫码能加入电脑的临时网络（用户 2026-12-17 确认已测过）。
- [x] 电池信息：接上 iPhone 后，手机端的充电数据正常（用户 2026-12-17 确认已测过）。

## 测试中的发现

- **自动化启动界面会崩溃**：从这边的 shell 启动 `CellGlide.exe`，一启动就在 Microsoft.UI.Xaml.dll 里崩溃（0xc000027b，E_ACCESSDENIED）；已发布的 1.2.0 同样如此，是环境限制，与 1.2 验收里「会话 0」的发现同类。改用一次性的交互式计划任务在用户会话里启动就正常，验收后已删除。

## 4. 发布前

- [x] 版本号改为 1.3.0（`Cargo.toml`）。
- [x] 发布说明 `docs/release/windows-1.3.0-notes.md`。
- [x] 网站隐私政策补上 Windows 和 Linux 客户端（CellProxy `1541f2f`，变基到 `c7614fe` 之上）。
- [x] `changelog.json` 加 Windows 1.3.0（`665f04c`）；`release-windows.json` 取自 CI 数据（`59c9adb`）。

## 发布（2026-12-17）

- **合并**：`main` 从 `0be1fbf` 快进到 `82d4a66`。
- **发布构建**：workflow_dispatch，运行 50153848508（https://github.com/kikohz/CellGlide-Desktop/actions/runs/50153848508），**提交 C** `82d4a66a4f5f635b6ce1b6003a60fd980e78b73b`，7 个任务全部通过。标签 `windows-1.3.0` 指向提交 C。
- **两个 zip 的 SHA-256**：
  - x64 `04b004d20265e14e9257ed676aee3c7dce52e15fb63d79979f67681832654d58`（41473094 字节）
  - arm64 `b30a0d5c75db8778e889c1f068eb016e4cda79acaaa838cc572bd95c4984848c`（40035445 字节，测试版）
  - `SHA256SUMS` `8fdc758d7d1296fcde7adbdb99056fa5b200b1b9baca2041ea4bfb9fb185abbb`
  - `install.ps1` `9141e6791f0772d49591bb24a1de30147806056e0e19e5af53a112157e2e418f`，`uninstall.ps1` `2052f07ae58961d182614085013521a1db1efb0587a1f237f574591689752648`（与 1.2.0 相同）
- **冒烟**：CI 的 x64 zip 用 `install.ps1 -ZipPath ... -Unattended` 装在本机，`cellglide --version` 为 1.3.0，服务在运行。
- **上传**：`publish-windows.ps1 -Dist dist\windows\1.3.0-ci -Commit <C> -Upload`（便携 Node v22.23.4），先空跑，再上传六个对象，HEAD 全部 200、大小一致；下载回来的两个 zip、`SHA256SUMS`、`latest.json`、两个脚本与本地逐字节相同；`published.sha256` 增加三行（`084880f`）。线上 `windows/latest.json` 为 1.3.0。
- **官网**：CellProxy `59c9adb`（隐私政策 `1541f2f`、更新日志 `665f04c`、`release-windows.json`），快进推送到 `main`（基于 `c7614fe`）。本机构建方式同 1.2.0（LF 工作区、ffprobe 包装脚本，`downloads/` 用 `fetch-downloads.py` 取回并校验）；`check.py` 全部 PASS，`--windows-release` PASS，`npm test` 10 项通过。部署前与线上比对，只有预期的差异（版本号、更新日志、首页 NEW 标记、隐私政策）；部署 `cellglide-site` 版本 `b9d15c1e-ee17-42e4-bf12-f6532a85df58`，缓存刷新后再比对，30 个文件全部一致。部署后 `--windows-release` 仍 PASS。
- 没有做：线上一行命令安装的冒烟、ARM64 真机。
