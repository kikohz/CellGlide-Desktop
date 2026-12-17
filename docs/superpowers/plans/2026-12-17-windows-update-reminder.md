# Windows 新版本提醒：实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal：** 有新的 Windows 版本时，在托盘面板、概览页和关于页里提醒用户，并告诉他怎么升级。

**Architecture：** 由 cg-ffi（Rust）读取 `pkg.cellglide.com/windows/latest.json`，比较版本、安排检查时间、记录检查结果，再把整理好的 `UpdateView` 用事件发给 C#。C# 只负责显示和转发用户操作。具体做法照搬 destination map 拉 GeoIP 的写法。

**Tech Stack：** Rust（cg-tools、cg-ffi、cg-i18n，tokio）；C# / WinUI 3（CellGlide.Core、CellGlide.App、CellGlide.Tests，xUnit）。

**Spec：** `docs/specs/2026-12-15-windows-update-reminder-design.md`

## Global Constraints

- 不改任何网络设置（AGENTS.md）。只在界面进程里发一个 HTTPS GET 请求。
- 请求地址：生产环境为 `https://pkg.cellglide.com/windows/latest.json`，User-Agent 用 `cg_ipc::user_agent()`。上限 64 KiB，超时 15 秒；只接受 HTTP 200 和能解析的 JSON。
- 检查时机：启动后 60 秒查一次，之后每 24 小时一次，失败后 1 小时重试。上次成功检查不到 24 小时，就不发请求。
- 只读 `version` 和本机架构那一项的 `test_build`。本机架构那一项不存在，就当作没有新版本。
- 版本按 semver 比较，带预发布后缀的版本更旧。服务器上的版本不比本机新，或者解析不了，都不提醒。
- 「自动检查更新」放在 `Prefs.check_updates`，默认 `true`。开关关掉后，概览页和托盘面板不显示提醒，关于页照常显示，「检查更新」按钮也照常能用。
- 「忽略这个版本」只记版本号。
- **与 spec §5 不同之处：** 被忽略的版本记在 `update.json` 的 `skipped` 字段，而不是 `Prefs.skipped_update`。原因是 C# 的 `SetPrefs` 会把整份 prefs 写回去，可能把 Rust 刚记下的忽略冲掉。
- 本地验收用的覆盖地址是环境变量 `CELLGLIDE_UPDATE_BASE`，只接受 `http://127.0.0.1:<端口>` 和 `http://localhost:<端口>`，正式版也读这个变量，其他值一律忽略。
- 对话框的链接：英文是 `https://cellglide.com/changelog/#windows` 和 `https://cellglide.com/download/#windows`，中文把路径换成 `/zh/changelog/#windows` 和 `/zh/download/#windows`。安装命令是 `irm https://pkg.cellglide.com/install.ps1 | iex`。
- 所有文案都在 `cg-i18n/locales/{zh-CN,en}.yml` 的 `update.*` 下，C# 里不写文案。
- 提交用 `git -c user.name=kikohz -c user.email=1294534+kikohz@users.noreply.github.com`，在 `windows` 分支上提交。

## Review Focus

1. **`update.json` 损坏、为空或时间戳在未来**：都当作从没检查过，马上到期，不能崩溃，也不能永远不检查。归 Task 1。
2. **`latest.json` 里的版本号写成 `v1.3.0`、`1.3`、空字符串，或者是 `1.3.0-beta.1`**：前三种不提醒，`1.3.0-beta.1` 在本机是 `1.2.0` 时要提醒。归 Task 1。
3. **自动检查进行中，用户又手动点了「检查更新」**：两次请求互不干扰，最后显示的是后完成那次的结果；手动检查失败不能把已经知道的新版本清掉。归 Task 3。
4. **检查期间切换了界面语言**：下一次发出的 `UpdateView` 用新语言，不需要重新检查。归 Task 3。
5. **离线或请求超时**：自动检查失败不发 `Event::Update`，缓存里的提醒保持原样；手动检查失败时关于页显示「无法检查更新」。归 Task 3。

---

### Task 1：cg-tools 里的纯逻辑（解析、比较、记录）

**Files：**
- Create：`crates/cg-tools/src/update.rs`（在 `lib.rs` 里加 `pub mod update;`）
- Test：同一文件里的 `#[cfg(test)] mod tests`

**Interfaces：**
- Produces：
  - `pub const MANIFEST_PATH: &str = "/windows/latest.json";`
  - `pub const INTERVAL: Duration = 24h; pub const RETRY: Duration = 1h; pub const FIRST_DELAY: Duration = 60s;`
  - `#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)] pub struct Latest { pub version: String, pub test_build: bool }`
  - `pub fn this_arch() -> &'static str`：`target_arch = "aarch64"` 时返回 `"arm64"`，否则返回 `"x64"`。
  - `pub fn parse(json: &[u8], arch: &str) -> Option<Latest>`
  - `pub fn is_newer(candidate: &str, installed: &str) -> bool`：任一边解析失败都返回 `false`。
  - `#[derive(Default, …)] pub struct Record { pub checked_at: Option<u64> /* unix 秒 */, pub latest: Option<Latest>, pub skipped: Option<String> }`，所有字段都加 `#[serde(default)]`。
  - `pub fn record_path() -> PathBuf`：返回 `paths::app_dir().join("update.json")`。
  - `pub fn load(path: &Path) -> Record`：读不到或解析失败时返回 `Record::default()`。
  - `pub fn save(path: &Path, record: &Record) -> io::Result<()>`：照 `prefs::save` 的写法，先写临时文件再重命名。
  - `pub fn wait(record: &Record, now: SystemTime) -> Duration`：下次检查前还要等多久。`checked_at` 为空、比 `now` 晚、或者距今已满 `INTERVAL` 时返回 `0`；否则返回到满 `INTERVAL` 为止剩下的时间。

- [ ] **Step 1：写失败的测试**
  - `parse_reads_this_arch`：对 spec 里 1.2.0 那份 JSON，`parse(json, "arm64")` 等于 `Latest{version:"1.2.0", test_build:true}`，x64 那一项的 `test_build` 为 `false`。
  - `parse_rejects_missing_arch_and_junk`：去掉 `arm64` 那一项后，`parse(.., "arm64")` 为 `None`；`b"not json"`、`b"{}"` 也都为 `None`。
  - `is_newer_compares_semver`：`("1.3.0","1.2.0")` 为 true；`("1.10.0","1.9.9")` 为 true；`("1.2.0","1.2.0")` 为 false；`("1.2.0","1.3.0")` 为 false；`("1.3.0-beta.1","1.2.0")` 为 true；`("1.3.0-beta.1","1.3.0")` 为 false；`("1.3.0","1.3.0-beta.1")` 为 true；`("v1.3.0","1.2.0")`、`("1.3","1.2.0")`、`("","1.2.0")` 都为 false。
  - `load_treats_damage_as_never_checked`：文件不存在、内容为空、内容是 `"{"` 时，`load` 都返回 `Record::default()`。
  - `save_then_load_round_trips`，以及 `save_creates_the_directory`。
  - `wait_is_zero_without_a_record_or_in_the_future`。
  - `wait_counts_down_from_the_last_check`：`checked_at` 是 `now - 23h` 时，`wait` 返回 `1h`。

- [ ] **Step 2：运行测试，确认失败**
  运行 `cargo test -p cg-tools update::`，预期编译失败。

- [ ] **Step 3：实现上面列出的函数**
  semver 自己写，不引入新的 crate：按 `-` 拆出预发布部分，数字部分必须恰好是三段十进制整数。预发布标识符按 semver 第 11 条比较：纯数字的按数值比，其他按 ASCII 比，纯数字的小于非数字的，在前面都相等时，标识符更短的那个更旧。

- [ ] **Step 4：运行测试，确认通过**
  运行 `cargo test -p cg-tools update::` 和 `cargo clippy -p cg-tools --all-targets -- -D warnings`，预期都通过。

- [ ] **Step 5：提交**，消息写 `feat(cg-tools): update manifest, version order and check record`。

### Task 2：Prefs 开关、UpdateView 和文案

**Files：**
- Modify：`crates/cg-tools/src/prefs.rs`（`Prefs`、`Default`、`PrefChange`、`apply`）
- Create：`crates/cg-ffi/src/views/update.rs`；在 `views/mod.rs` 里导出
- Modify：`crates/cg-i18n/locales/zh-CN.yml`、`crates/cg-i18n/locales/en.yml`（新增 `update:` 一节）

**Interfaces：**
- Consumes：Task 1 的 `Latest`、`Record`、`is_newer`。
- Produces：
  - `Prefs.check_updates: bool`（默认 `true`）；`PrefChange::CheckUpdates(bool)`。
  - `#[serde(rename_all = "snake_case")] pub enum UpdatePhase { Unknown, Checking, Current, Available, Failed }`
  - `pub struct UpdateView { pub phase: UpdatePhase, pub version: Option<String>, pub banner: Option<String>, pub tray: Option<String>, pub about: String, pub check_label: String, pub dialog: Option<UpdateDialogView> }`
  - `pub struct UpdateDialogView { pub title: String, pub body: String, pub note: String, pub command: String, pub copy: String, pub changelog_label: String, pub changelog_url: String, pub download_label: String, pub download_url: String, pub close: String, pub skip: String }`
  - `pub fn update(phase: UpdatePhase, latest: Option<&Latest>, installed: &str, skipped: Option<&str>, auto: bool) -> UpdateView`：纯函数，语言取当前的 `cg_i18n`。

文案（zh-CN / en），`%{v}` 是带标记的版本号，测试版时 `%{v}` 为 `1.3.0（测试版）` / `1.3.0 (test build)`：

| key | zh-CN | en |
|---|---|---|
| `update.test_build` | `%{version}（测试版）` | `%{version} (test build)` |
| `update.banner` | `CellGlide %{v} 已发布` | `CellGlide %{v} is available` |
| `update.tray` | `有新版本 %{v}` | `New version %{v}` |
| `update.about_available` | `有新版本 %{v}` | `New version %{v}` |
| `update.about_current` | `已是最新版本` | `You’re up to date` |
| `update.about_failed` | `无法检查更新` | `Couldn’t check for updates` |
| `update.about_checking` | `正在检查更新…` | `Checking for updates…` |
| `update.check` | `检查更新` | `Check for Updates` |
| `update.dialog_title` | `有新版本：CellGlide %{v}` | `New version: CellGlide %{v}` |
| `update.dialog_body` | `当前版本 %{installed}。在 PowerShell 中重新运行安装命令即可升级，设置和配对都会保留。` | `You have %{installed}. Run the install command again in PowerShell to update; your settings and pairings are kept.` |
| `update.dialog_note` | `安装时会暂时断开当前连接。` | `Installing briefly disconnects CellGlide.` |
| `update.copy` | `复制` | `Copy` |
| `update.changelog` | `查看更新内容` | `What’s New` |
| `update.download` | `打开下载页` | `Download Page` |
| `update.close` | `关闭` | `Close` |
| `update.skip` | `忽略此版本` | `Skip This Version` |
| `update.view` | `查看` | `View` |
| `settings.check_updates` | `自动检查更新` | `Check for updates automatically` |
| `settings.check_updates_note` | `每天向 pkg.cellglide.com 查询一次最新版本号，不发送其他信息。` | `Once a day, asks pkg.cellglide.com for the latest version number and sends nothing else.` |

（`update.view` 用在横幅按钮上，`UpdateView` 再加一个字段 `view_label: String`。）

- [ ] **Step 1：写失败的测试**，放在 `views/update.rs` 的 tests 里，用 `cg_i18n::lock_for_tests` 固定语言：
  - `available_shows_everywhere_when_auto`：传入 `Available`、`1.3.0`、本机 `1.2.0`、`skipped=None`、`auto=true`，`banner == Some("CellGlide 1.3.0 is available")`，`tray == Some("New version 1.3.0")`，`dialog` 不为空，`download_url == "https://cellglide.com/download/#windows"`。
  - `chinese_links_use_zh`：中文下 `changelog_url == "https://cellglide.com/zh/changelog/#windows"`。
  - `skipped_version_only_in_about`：`skipped=Some("1.3.0")` 时 `banner` 和 `tray` 都为 `None`，`about == "New version 1.3.0"`。
  - `auto_off_hides_banner_and_tray`。
  - `test_build_is_marked`：`tray == Some("New version 1.3.0 (test build)")`。
  - `not_newer_is_current`：`Available` 但 latest 等于本机版本时，`phase == Current`，`dialog` 为 `None`。
  - `failed_and_checking_texts`。
  - Prefs 部分：在 `prefs.rs` 里加测试 `old_prefs_file_turns_checks_on`，确认 `{"open_on_plug":true}` 读出来 `check_updates == true`。
- [ ] **Step 2：运行测试，确认失败。** 运行 `cargo test -p cg-ffi views::update` 和 `cargo test -p cg-tools prefs`。
- [ ] **Step 3：实现 `update()`、Prefs 字段和文案。** 当前语言是不是中文用 `cg_i18n::current()` 判断（具体名字以 crate 里现有的 API 为准），然后选 `/zh` 前缀。
- [ ] **Step 4：运行测试，确认通过。** 再跑一遍 `cargo test -p cg-i18n`，有缺 key 的检查就会在这里报出来。
- [ ] **Step 5：提交**，消息写 `feat(cg-ffi): update view and copy`。

### Task 3：cg-ffi 运行时（命令、事件、定时检查）

**Files：**
- Create：`crates/cg-ffi/src/update.rs`（在 `lib.rs` 里加 `mod update;`）
- Modify：`crates/cg-ffi/src/api.rs`（新增 Command、Event、ReplyValue，以及 `command_samples` / `event_samples` 的样例）
- Modify：`crates/cg-ffi/src/runtime.rs`（`Config` 加字段，`Config::production`，`Context.update`，`handle` 和 `dispatch`）
- Modify：`crates/cg-ffi/tests/fixtures/`（用 `CG_FFI_BLESS=1` 重新生成；提交消息里写明新增的字段）

**Interfaces：**
- Consumes：Task 1、Task 2。
- Produces（C# 照这些 JSON 名字来写）：
  - `Command::UpdateWatch`，JSON 为 `{"type":"update_watch"}`：开始自动检查，重复调用不会重复启动。
  - `Command::UpdateCheck`，JSON 为 `{"type":"update_check"}`：立刻手动检查，回复 `ReplyValue::Update { view }`，同时发出 `Event::Update`。
  - `Command::UpdateSkip { version: String }`：把 `skipped` 写进 `update.json`，然后发出 `Event::Update`。
  - `Event::Update { view: UpdateView }`。
  - `Config` 新增：`update_target: Target`、`update_record: PathBuf`、`update_delay: Duration`、`update_interval: Duration`、`update_retry: Duration`、`installed_version: String`（生产环境用 `env!("CARGO_PKG_VERSION")`，测试里可以改）。
  - `pub(crate) fn update_target(over: Option<&str>) -> Target`：参数是 loopback 地址时返回对应的 `Target { tls:false, .. }`，否则返回 `pkg.cellglide.com:443` TLS。`over` 来自 `std::env::var("CELLGLIDE_UPDATE_BASE")`，**正式版和调试版都读**。

行为：
- `Context.update: Arc<UpdateState>`，里面用 `Mutex` 保存：`watch: Option<CancellationToken>`、`phase`、`latest`、`skipped`。启动时由 `update::load` 从记录里恢复 `latest` 和 `skipped`；有 `latest` 时 `phase` 为 `Available`，否则为 `Unknown`。
- `UpdateWatch` 收到后：先发一次当前的 `Event::Update`（缓存结果马上显示），再在 `context.cancel` 的 child token 上 spawn 一个循环：`sleep(max(update_delay, wait(record, now)))` → 如果 `prefs.check_updates` 为 true 就检查 → 成功后写记录，`sleep(update_interval)`；失败后 `sleep(update_retry)`，不发事件。
- 手动检查：先发出 `phase=Checking` 的事件，再检查；成功后写记录，结果为 `Available` 或 `Current`；失败时 `phase=Failed`，但 `latest` 保留，此时关于页文案显示「无法检查更新」。
- `SetPrefs` 成功后，以及 `SetLang` 之后，调用 `update::changed(context)` 重新发出 `Event::Update`。

- [ ] **Step 1：写失败的测试**。放在 `update.rs` 的 tests 里，用 map.rs 测试里的本地 `Fake` 服务器（`tls:false`），`update_delay`、`update_interval` 和 `update_retry` 都设成毫秒级：
  - `watch_shows_the_cached_result_at_once`：记录里有 `1.3.0` 时，`UpdateWatch` 之后第一个事件就是 `phase=Available`，而且这时还没有请求过服务器。
  - `watch_checks_after_the_delay_and_records`：服务器返回 `9.9.0`，事件为 `Available`，记录的 `checked_at` 已写入，请求路径是 `/windows/latest.json`，User-Agent 以 `CellGlide-` 开头。
  - `watch_skips_the_request_inside_a_day`：记录的 `checked_at` 是刚才时，到期前不发请求。
  - `auto_off_does_not_ask`：`check_updates=false` 时，自动循环不发请求。
  - `failed_auto_check_is_silent_and_retries`：服务器返回 500 时没有 `Update` 事件，过了 `update_retry` 会再请求一次。
  - `manual_check_replies_and_reports_failure`：服务器返回 500 时，回复的 `phase` 为 `Failed`，之前已知的 `latest` 仍在 view 里，`about` 是 failed 文案。
  - `manual_and_auto_overlap`（Review Focus 3）：两个检查并发进行，最终状态取后完成那次的结果，不会因此 panic。
  - `skip_hides_banner_and_persists`：`UpdateSkip{1.3.0}` 之后，事件里的 `banner` 为 `None`，记录里 `skipped == "1.3.0"`。
  - `language_change_reemits`（Review Focus 4）。
  - `update_target_accepts_only_loopback`：`http://127.0.0.1:8765` 返回 loopback；`https://evil.example`、`http://10.0.0.1:80`、`http://127.0.0.1:0`、空串和 `None` 都返回生产地址。
- [ ] **Step 2：运行测试，确认失败。** 运行 `cargo test -p cg-ffi update`。
- [ ] **Step 3：实现。** 请求照 `map::fetch` 的写法，用 `get_limited(…, 15s, 64*1024)`；读写记录放到 `spawn_blocking` 里做。
- [ ] **Step 4：跑全部测试，确认通过。** 运行 `CG_FFI_BLESS=1 cargo test -p cg-ffi --test fixtures`，然后 `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`，预期都通过。
- [ ] **Step 5：提交**，消息写 `feat(cg-ffi): check pkg.cellglide.com for a newer Windows version`。

### Task 4：C# 模型、EventHub、UpdateViewModel

**Files：**
- Modify：`windows/CellGlide.Core/Models/Commands.cs`、`Events.cs`、`Views.cs`、`Ipc.cs`（`Prefs` 末尾加 `bool CheckUpdates`）、`CoreJsonContext.cs`
- Modify：`windows/CellGlide.Core/Dispatch/EventHub.cs`
- Create：`windows/CellGlide.Core/ViewModels/UpdateViewModel.cs`
- Test：`windows/CellGlide.Tests/ContractTests.cs`（会自动覆盖新 fixture；样例名称不一致时在这里补上）、`ViewModelTests.cs`

**Interfaces：**
- Consumes：Task 3 的 JSON。
- Produces：
  - `UpdateWatchCommand()`、`UpdateCheckCommand()`、`UpdateSkipCommand(string Version)`；`UpdateEvent(UpdateView View)`；`UpdateValue(UpdateView View) : ReplyValue`；`UpdateView` 和 `UpdateDialogView` 的字段一一对应 Task 2；`UpdatePhase` 用字符串枚举，做法和现有的 view 枚举一样。
  - `EventHub.Update`，类型为 `event Action<UpdateView>?`。
  - `UpdateViewModel(EventHub hub) : CoreViewModel`，包括：`UpdateView? View`（可通知）、`IAsyncRelayCommand WatchCommand`、`IAsyncRelayCommand CheckCommand`、`IAsyncRelayCommand SkipCommand`（跳过的是 `View.Version`），以及 `event Action<UpdateDialogView>? DialogRequested`：手动检查的回复里 `phase=="available"` 时触发。

- [ ] **Step 1：写失败的测试**，放进 `ViewModelTests.cs`，用 `FakeCore`：
  - `UpdateEventSetsView`
  - `ManualCheckWithNewVersionRequestsDialog`
  - `ManualCheckCurrentDoesNotRequestDialog`
  - `SkipSendsTheShownVersion`：断言发出的是 `UpdateSkipCommand("1.3.0")`
  - `PrefsKeepCheckUpdatesWhenToggled`：`prefs with { OpenOnPlug = true }` 之后 `CheckUpdates` 保持不变
- [ ] **Step 2：运行测试，确认失败。** 运行 `dotnet test windows/CellGlide.Tests --filter "FullyQualifiedName~Update|FullyQualifiedName~Contract"`。
- [ ] **Step 3：实现。**
- [ ] **Step 4：运行全部 C# 测试，确认通过。** 运行 `dotnet test windows/CellGlide.Tests`。
- [ ] **Step 5：提交**，消息写 `feat(windows): update models and view model`。

### Task 5：界面

**Files：**
- Modify：`windows/CellGlide.App/App.xaml.cs`：创建 `Update = new UpdateViewModel(Hub)`；在 `Shell.SubscribeAsync()` 之后用 `Observe(Update.WatchCommand.ExecuteAsync(null), "update")` 启动自动检查。
- Create：`windows/CellGlide.App/Shell/UpdateDialog.cs`：在 `Dialogs.cs` 现有的 ContentDialog 写法上做。正文、提示和命令框沿用现有页面的样式；「复制」按钮用 `CopyFeedback`；两个链接用 `Launcher.LaunchUriAsync`；关闭按钮的文字用 `close`。
- Modify：`Pages/OverviewPage.xaml(.cs)`：页面顶部加 `InfoBar`。`View.Banner` 不为空时显示，`Severity=Informational`，`ActionButton` 的文字用 `view_label`，点了打开对话框；`Closed` 调 `SkipCommand`。
- Modify：`Tray/PanelWindow.xaml(.cs)`：在 `OpenButton` 上面加一个按钮，`View.Tray` 不为空时显示，点了打开主窗口再弹对话框。打开主窗口用 `Show.cs` 现有的入口。
- Modify：`Pages/AboutPage.xaml(.cs)`：版本那一行后面显示 `View.About`。`phase=="available"` 时它是 HyperlinkButton，点了打开对话框；另外加一个 `check_label` 按钮，调 `CheckCommand`，检查期间禁用。`DialogRequested` 触发时弹对话框。
- Modify：`Pages/SettingsPage.xaml(.cs)`：在 `OpenOnPlugSwitch` 那一组里加 `CheckUpdatesSwitch`，标题和说明用 `settings.check_updates` / `settings.check_updates_note`。切换开关时用 `SetPrefsCommand` 提交 `prefs with { CheckUpdates = on }`；加载时照 `OpenOnPlugSwitch` 的做法同步状态。
- Test：`windows/CellGlide.Tests/XBindTests.cs`、`AppKeysTests.cs`：按现有的约定，检查新加的 `L.T` key 都存在、绑定都能编译。

- [ ] **Step 1：写失败的测试。** 在 XBind 和文案 key 的测试里加上新出现的 key：`settings.check_updates`、`settings.check_updates_note`。
- [ ] **Step 2：运行测试，确认失败。**
- [ ] **Step 3：实现界面。**
- [ ] **Step 4：确认构建和测试都通过。** 运行 `dotnet build windows/CellGlide.sln -c Debug -p:Platform=x64` 和 `dotnet test windows/CellGlide.Tests`。
- [ ] **Step 5：提交**，消息写 `feat(windows): show new versions in the panel, overview and About`。

### Task 6：隐私政策草稿（CellProxy 仓库，只在本地改，不提交）

**Files：**
- Modify：`C:\Users\iloss\CellProxy\Website\build.py` 里 privacy 的 `zh`、`en`、`es` 三种语言

- [ ] **Step 1：逐项核对 Windows / Linux 客户端实际发出的请求。** 在 CellGlide-Desktop 里 grep 主机名，现在已知有 `speed.cloudflare.com`、`www.cloudflare.com`、`captive.apple.com`、`www.apple.com`、`swcdn.apple.com`、`www.google.com`、`leak.cellglide.com`、`leakcheck.cellglide.com`、`geoip.cellglide.com`、`diag.cellglide.com`，再加上 `pkg.cellglide.com`。每个主机名都要写清楚哪个功能、什么时候会请求它。`swcdn.apple.com` 要确认是不是 Apple Devices 的下载提示。
- [ ] **Step 2：按 spec §6 修改。** 包括简介、新增的「Windows 和 Linux 客户端」一节、「版本更新与评分」里加的一句、「你的选择」，以及生效日期，三种语言都改。
- [ ] **Step 3：检查。** 在 `Website` 目录下运行 `node`/`python` 版的 `check.py`；本机没有 Python，就用网站现有的构建方式。确认能通过，`git diff` 里只有 privacy 相关的改动。
- [ ] **Step 4：把稿子给用户看，等用户同意后再提交 CellProxy。推送和发布都要单独再问。**

### Task 7：本机安装与验收

- [ ] **Step 1：安装前先拍快照。** 运行 `powershell -File scripts/network-snapshot.ps1`，把输出保存到 scratchpad。
- [ ] **Step 2：本机安装。** 照 `scripts/install-dev.ps1` 的现有流程安装。
- [ ] **Step 3：起一个本地假服务器。** 在 `127.0.0.1:8765` 上提供 `/windows/latest.json`，内容是 version 为 `9.9.0` 的 manifest。用 `CELLGLIDE_UPDATE_BASE=http://127.0.0.1:8765` 启动应用。
- [ ] **Step 4：请用户在界面上确认以下几点：**
  - 大约 1 分钟后，托盘面板出现「有新版本 9.9.0」，概览页出现提示条，关于页显示新版本。
  - 对话框里的复制按钮和两个链接都能用。
  - 在概览页关掉提示后，概览页和托盘里的提醒都消失，关于页还在。
  - 设置里关掉自动检查后，提醒消失；之后在关于页手动检查，会弹出对话框。
- [ ] **Step 5：卸载或恢复后再拍一次快照，和第一次对比，确认没有差异。**
