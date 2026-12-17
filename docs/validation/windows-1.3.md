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
- [x] 网站隐私政策补上 Windows 和 Linux 客户端（CellProxy `c2e38c2`，本地提交，未推送）。
- [ ] `changelog.json` 加 Windows 1.3.0；`release-windows.json` 取自 CI 数据。
