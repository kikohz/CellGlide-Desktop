# CellGlide for Windows：新版本提醒设计

日期：2026-12-15　状态：用户已确认（2026-12-17）

## 1. 为什么做

Windows 版靠官网 zip 或 `irm https://pkg.cellglide.com/install.ps1 | iex` 安装和升级，应用里不会告诉用户出了新版本。用户说要解决的问题是：**用户根本不知道有新版本**。所以只做提醒，不做应用内更新。

## 2. 目标、非目标、反目标

**目标**
- 有新版本时，在应用内显眼但不打扰地告诉用户，并告诉他怎么升级（复制安装命令或去下载页）。
- 用户能关掉自动检查；关掉后仍能手动检查。

**非目标**
- 一键更新、后台下载、校验 zip、调用 `install.ps1`（1.0 设计 §2 的「应用内自动更新」仍不做）。
- Windows 系统通知（toast）、托盘图标角标。
- ~~Linux：靠 apt / dnf 更新，不加这个功能。~~ 用户 2026-12-21 决定 Linux 也做，见 §9。

**反目标**（能用也算失败）
- 改动任何网络设置（AGENTS.md）。检查只是界面进程发出的一个普通 HTTPS GET 请求。
- 弹窗打断用户，或者每次启动都提醒同一个已经被忽略的版本。
- 请求里带设备标识、序列号或任何用户数据。
- 在 C# 里写一遍版本比较、检查间隔或文案（沿用 1.0 设计的反目标）。
- 检查失败时打扰用户：自动检查失败不显示任何东西。

## 3. 方案

| 方案 | 取舍 | 结论 |
|---|---|---|
| A. 只在应用内提醒：托盘面板一行、概览页一条提示、关于页显示状态并提供「检查更新」 | 用户要打开面板或窗口才能看到；CellGlide 常驻托盘，用户经常会点开 | **用户选定** |
| B. A 再加一次 Windows 系统通知 | 更显眼；未打包的 zip 应用要注册 AUMID，工作量大，常驻后台的应用弹通知也容易被嫌打扰 | 不做 |

实现方式只有一种合理做法：检查放在 Rust（cg-ffi）里，照 destination map 拉取 GeoIP 的写法。C# 里用 HttpClient 检查会违反「不在 C# 重复写逻辑」；由服务（LocalSystem）检查则是为界面功能扩大服务的职责，两者都不采用。

## 4. 行为

### 4.1 数据来源
- `GET https://pkg.cellglide.com/windows/latest.json`，格式由 `scripts/release-windows-json.py` 生成：`{"version", "x64": {url, sha256, size, test_build}, "arm64": {...}}`。
- 只读 `version`，以及本机架构那一项里的 `test_build`。`url`、`sha256`、`size` 不使用。
- 走 `cg_tools::https::get_limited`；User-Agent 用 `cg_ipc::user_agent()`（`CellGlide-Windows/<版本>`），和 GeoIP 请求相同。上限 64 KiB，超时 15 秒。只接受 HTTP 200 和能解析的 JSON，否则就算这次检查失败。

### 4.2 什么时候检查
- 「自动检查更新」开着时（默认开）：应用启动后约 1 分钟检查一次，之后应用运行期间每 24 小时检查一次（与 Mac 的 Sparkle 相同）。
- 如果上次成功检查还不到 24 小时，启动时不发请求，直接用缓存的结果；只有成功的检查才会记录时间。检查失败后，下一次间隔缩短为 1 小时（**实现者自定**）。
- 关于页的「检查更新」按钮：开关关着也能用，随时立刻检查，并显示结果，包括「已是最新版本」和「检查失败」。

### 4.3 什么算新版本
- 按 semver 比较 `version` 和本机的 `CARGO_PKG_VERSION`：先比数字部分；数字相同时，带预发布后缀的版本更旧（**实现者自定**，规则同 semver）。
- 本机版本比服务器上的新（开发构建），或者无法解析时，都不提醒。
- ARM64：本机是 ARM64、对应那一项 `test_build: true` 时同样提醒，版本号后标「（测试版）」。

### 4.4 显示在哪里
1. **托盘面板**：「打开 CellGlide」按钮上方多一行「有新版本 1.3.0」。点它会打开主窗口并弹出更新对话框。
2. **概览页顶部**：一条 InfoBar，写着「CellGlide 1.3.0 已发布」，带「查看」按钮。点关闭（×）就是**忽略这个版本**：概览页和托盘面板都不再显示它，直到出现更新的版本。
3. **关于页**：版本号那一行之后显示状态，有以下几种：有新版本 → 「有新版本 1.3.0」，可以点开对话框，忽略了的版本也照样显示；已是最新 → 「已是最新版本」；检查失败 → 「无法检查更新」。同一行还有「检查更新」按钮。
4. **设置页**：「登录后在后台启动」所在那一组里加一个开关「自动检查更新」，说明文字写「每天向 pkg.cellglide.com 查询一次最新版本号，不发送其他信息。」。

**更新对话框**（ContentDialog）：
```
有新版本：CellGlide 1.3.0（测试版）
当前版本 1.2.0。在 PowerShell 中重新运行安装命令即可升级，设置和配对都会保留。
安装时会暂时断开当前连接。

  irm https://pkg.cellglide.com/install.ps1 | iex      [复制]

[查看更新内容]  [打开下载页]                        [关闭]
```
- 「查看更新内容」打开 `https://cellglide.com/changelog/#windows`，「打开下载页」打开 `https://cellglide.com/download/#windows`；中文界面用 `/zh/changelog/#windows`、`/zh/download/#windows`。这两个页面都已有 `#windows` 一节。URL 由 Rust 按当前语言给出。
- 不自动弹出；只有用户点了才打开。

### 4.5 关闭开关时
- 停止定时检查，托盘面板和概览页的提醒立即消失。关于页仍显示缓存的状态，也仍可手动检查。
- 开关关着时手动检查到新版本：结果只显示在关于页，并直接打开更新对话框；概览页和托盘面板不显示（**实现者自定**：用户已经说了不要自动提醒，他手动查看时当场就能看到）。

### 4.6 忽略与边界情况（**实现者自定**）
- 「忽略这个版本」只记录版本号，不记 `test_build`。所以同一个版本号的 ARM64 测试版即使后来转成正式版，也不会再提醒。
- 本机升级到不低于被忽略的版本后，`skipped_update` 自然失效（只在 `latest > 本机` 且 `latest != skipped` 时提醒），不需要专门清除。
- 只看 `version` 和本机架构那一项的 `test_build`。如果本机架构那一项不存在，就当作没有新版本。

## 5. 结构

**Rust**
- `cg-tools`（或新模块）：`latest.json` 解析、semver 比较、检查是否到期。纯函数，带单元测试。
- `cg-tools::prefs::Prefs` 只新增 `check_updates: bool`（默认 true），加 `#[serde(default)]`，旧 prefs.json 照样能读。Linux 的 cg-gui 共用这个结构体和这个字段（§9）。
- 检查记录和忽略的版本都放在 `%LOCALAPPDATA%\CellGlide\update.json`：`{checked_at, latest, skipped}`。`skipped` 不放进 Prefs，因为 C# 的 `SetPrefs` 会整份写回 prefs，可能把刚记下的忽略冲掉。写入方式和 GeoIP 的 `mark_checked` 一样，写坏了或读不出来就当作从没检查过。
- `cg-ffi/src/update.rs`：
  - 命令：`UpdateWatch`（开始后台定时检查）、`UpdateCheck`（手动检查）→ 回复 `ReplyValue::Update { view }`；`UpdateSkip { version }`。
  - `Event::Update { view }`：有变化（新结果、忽略、开关变化）时发出；回复前 DLL 先发出同一份 view，C# 只以事件为准。
  - `UpdateView { phase: unknown|checking|current|available|failed, version, banner, tray, about, check_label, view_label, dialog }`，`dialog` 为 `{title, body, command, changelog_url, download_url, …}`。所有文案都在 Rust 里由 `tr!` 生成。
  - `UpdateSkip` 把版本写入 `update.json` 的 `skipped`，再发出 `Event::Update`。
  - 定时器挂在 Runtime 的 cancel token 上；DLL 卸载时随之停止。
  - 覆盖用的环境变量 `CELLGLIDE_UPDATE_BASE`：只接受回环地址，release 构建也读取。
  - `Config` 加 `update_target`（生产环境为 `pkg.cellglide.com:443` TLS）和 `update_path`，测试时换成本地假服务器，做法同 GeoIP 的测试。
- 文案放进 `cg-i18n/locales/{zh-CN,en}.yml` 的 `update.*`。

**C#**
- `Models/Commands.cs`、`Events.cs`、`Views.cs`、`CoreJsonContext.cs`：新增对应类型。
- `EventHub`：转发 `UpdateEvent`。
- 新增 `UpdateViewModel`（Core）：保存当前的 `UpdateView`，概览页、面板、关于页共用这一份。
- `OverviewPage`、`PanelWindow`、`AboutPage`、`SettingsPage`（开关走现有的 `SetPrefs`）以及一个新的 `UpdateDialog`。
- 测试：ViewModel 测试、合约（JSON）测试、XBind 测试，按现有的 `CellGlide.Tests` 做法写。

## 6. 隐私政策（用户决定：把 Windows / Linux 客户端整体补进去）

官网 `CellProxy/Website/build.py` 的隐私政策现在只覆盖 iPhone App、Mac 客户端和网站，没有提到 Windows 和 Linux 客户端。这次整体补齐，中、英、西三种语言都改：
- **简介**：适用范围加上 CellGlide Windows 和 Linux 客户端。
- **新增一节「Windows 和 Linux 客户端」**，照代码逐项核对后写，内容包括：
  - 只改 CellGlide 自己网卡（cellglide0）的 DNS，停止时撤销；Windows 连接期间用 WFP 临时阻止物理网卡的 53 端口（严格 DNS）；无线连接时开一个临时的 Wi‑Fi Direct 热点。
  - 连通性和健康检测会访问 captive.apple.com、www.apple.com、www.google.com、www.cloudflare.com，以代码为准。
  - 测速访问 speed.cloudflare.com。
  - DNS 泄漏检测访问 leak.cellglide.com 和 leakcheck.cellglide.com。
  - 访问地图从 geoip.cellglide.com 下载数据库，每周最多检查一次；目标地址只保存在内存里。
  - 诊断只在用户点「发送」时上传到 diag.cellglide.com。
  - 没有使用统计。
  - 设置和测速历史只保存在本机。
- **「版本更新与评分」一节加一句**：
  > Windows 客户端开启「自动检查更新」时（默认开启），大约每天向 pkg.cellglide.com 查询一次最新版本号，用来提示更新；请求只带 App 版本（User-Agent），经过 Cloudflare，会带有你的 IP 地址，我们不保存这些请求。可在设置里关闭。
- **「你的选择」一节**：加上「卸载 Windows / Linux 客户端」和「关闭自动检查更新」。
- 更新生效日期。按网站现有流程跑 `check.py`。

写稿时每一项都要在代码里找到对应的请求，不写代码里没有的东西。改完先给用户看稿；推送和发布网站都要用户点头。

## 7. 验收
- `cargo test`（cg-tools、cg-ffi）和 `dotnet test`（CellGlide.Tests）都通过。
- 用 `scripts/network-snapshot.ps1` 在安装和测试前后各拍一次快照，确认没有变化。
- 本机安装后，用环境变量 `CELLGLIDE_UPDATE_BASE` 把来源改到本地假服务器，比如 `http://127.0.0.1:8765`，上面放 version 为 9.9.0 的 latest.json，然后让用户在界面上确认以下几点：托盘面板、概览 InfoBar、关于页、对话框、忽略后消失、关闭开关后消失。**实现者自定**：这个环境变量会随正式版一起发布，但只接受 `http://127.0.0.1:<端口>` 和 `http://localhost:<端口>`，和 `install.ps1` 的 `-BaseUrl` 规则一样，其他值一律忽略，所以不能借它把更新来源改到外部服务器。

## 8. 发布顺序
网站上的隐私政策改动要在带更新检查的 Windows 版本（1.3.0）发布之前或同时上线，因为这项检查默认开启。

## 9. Linux（2026-12-21 用户决定加入）

行为与 §4 相同，不同之处：
- 数据来源是 `https://pkg.cellglide.com/linux/latest.json`，由 `scripts/sign-and-publish.sh` 生成，排在所有文件之后上传，这样 apt / dnf 还装不到的版本不会先提醒。在第一次用新脚本发布之前，这个文件不存在：自动检查不显示任何东西，手动检查显示「无法检查更新」。
- 对话框按系统给出命令：已配置软件源的 Debian / Ubuntu 用 `sudo apt update && sudo apt install cellglide`；没有配置的用 `setup-apt.sh` 一行命令；其他系统（Fedora）用 `sudo dnf upgrade --refresh cellglide`。链接指向 `#linux`。
- 包管理器不会重启正在运行的界面，所以说明里请用户升级后退出 CellGlide 再重新打开。
- 概览页提示条上是「忽略此版本」按钮，不是 ×。
- 界面每 60 秒看一次是否到了该检查的时间，按系统时钟算，睡眠的时间也算在内。
- 结构：清单、版本比较、请求和文案在 `cg-tools::update`，两个应用共用；Linux 的状态和对话框在 `cg-gui/src/update.rs`，记录在 `~/.config/cellglide/update.json`。

**发布前必须做**：官网隐私政策现在写着「Linux 客户端不自己检查更新，通过 apt 或 dnf 更新」。带这个功能的 Linux 版本发布之前或同时，要把这句改掉（中、英、西），并把 Linux 加进「自动检查更新」那一段和「你的选择」一节。
