# Windows 访问地图（1.2）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Windows 版新增「访问地图」页面：连着 iPhone 时，在地球上显示本次会话里电脑经 iPhone 发出的流量，按服务和地区合并，并显示出口、速率和流动的点，看起来、算起来都和 Mac 版一致。

**Architecture:**
- **统计：** cg-core 的 SOCKS 转发器和 UDP 桥给每个会话记账（目标 IP 对应上传和下载的字节数）。域名从 DNS 应答和 TCP 首包里学。出口 IP 从已有的完整检查里顺带读出。
- **传递：** 服务经新的 IPC 请求 `Destinations` 交出快照，只有 Full 权限能读。
- **定位和分组：** 新的纯 Rust crate `cg-map` 移植 Mac 的 IP 库、站点归并、服务目录、分组和速率。cg-ffi 负责下载 IP 库，并每 2 秒拼出一个已翻译好的 `MapView`。
- **界面：** WinUI 页面的列表用原生 XAML，地球用 WebView2 加载本地页面，在 WebGL2 里移植 Mac 的 Metal 着色器。

**Tech Stack:** Rust（tokio、rustls、sha2、raw DEFLATE 解压）、cg-ipc JSON、cg-ffi、WinUI 3（C#、WebView2）、WebGL2/JavaScript（无第三方库）。

**Spec:** `docs/specs/2026-12-02-windows-destination-map-design.md`（下称「设计」）。Mac 版参照 CellProxy 仓库 `2ef3edc`（只读），各任务列出要移植的具体文件。

## Global Constraints

- iPhone 端不改；CellProxy 仓库只读。
- 不改任何网卡、路由、DNS 设置（AGENTS.md）。`network-snapshot.ps1` 验收前后相同。
- 账本、名字表、出口 IP 只在内存里：不进日志（包括 `tracing` 的任何级别）、健康时间线、诊断包、磁盘。`tracing` 里不得出现目标地址或主机名。
- 首包识别不得等待或缓冲：读到的第一块数据立刻原样写给手机。
- 现有测试一个不改地通过。确需改动的，逐个在报告里说明。
- 每个任务结束都要全过：
  - `cargo fmt --all --check`
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`
  - `cargo test --workspace --locked`

  动了 C# 的任务再过 `scripts/check-windows-core.ps1`。cargo 不在 PATH 时用 `$env:USERPROFILE\.cargo\bin\cargo.exe`。
- 文案只有两种语言：`crates/cg-i18n/locales/en.yml`、`zh-CN.yml`，键登记在 `crates/cg-i18n/src/lib.rs` 的 `KEYS`，键必须是字面量。已有对应条目的文案从 Mac 的 `Sources/SharedLocalization/Resources/{zh-Hans,en}.lproj/Localizable.strings` 逐字照抄。
- 新的 IPC 或 FFI 类型要补 `crates/cg-ffi/src/api/samples.rs` 的样例，用 `CG_FFI_BLESS=1` 重写夹具，C# 的 `windows/CellGlide.Core/Models/*.cs` 同步。
- `cg_ipc::PROTOCOL_VERSION` 7 → 8（Task 6）。
- 子代理不得发送合成键鼠输入、不得改系统设置或主题、不得动已安装的服务和 `C:\ProgramData\CellGlide`、不得访问网络（单元测试用本地假服务器）。真机步骤由主持人和用户做。
- 提交用 `git -c user.name=kikohz -c user.email=1294534+kikohz@users.noreply.github.com commit`，结尾加 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`。可以推 `windows`；不推 main、不发布。
- 固定数值（来自设计和 Mac 代码）：
  - 账本最多 2000 个地址，超出保留按流量较大的一半。
  - 名字表最多 8192 条，DNS TTL 截到 60～3600 秒，首包学到的名字有效 600 秒。
  - 显示 24 个地点，每 2 秒刷新，速率窗口 6 秒，速率基线至少 0.5 秒。
  - 出口正文最多读 4 KiB。
  - 不计数：目标端口 53、首包主机名为 `speed.cloudflare.com` 或 `geoip.cellglide.com` 的连接（不分大小写，可带末尾的点）。
  - IP 库：`https://geoip.cellglide.com/latest.json`，存到 `%LOCALAPPDATA%\CellGlide\GeoIP\geoip.bin`，每周最多检查一次。当前文件 1 859 957 字节，大于 `cg_tools::https::MAX_BODY`（1 MiB），所以要用 Task 7 的有上限下载，上限 16 MiB。
  - 地球：弧高 0.28、离地 0.02、比例 1.1；蓝色 `(0.25, 0.55, 1)`；深色背景 `(0.035, 0.035, 0.045)`，浅色背景 `(0.961, 0.961, 0.969)`；高亮弧线加粗 1.6 倍，其他变淡到 0.35；平时 30 帧，拖动 60 帧。
- 版本号 1.2.0（Task 10）。

## Review Focus

1. 被排除的连接（测速、IP 库下载、端口 53）仍然走计数的复制路径，只是不记账（设计 §5.2）。Task 5 的测试会钉住：被排除的连接也要计数、只是不写入账本，同时首包要原样转发。
2. 首包不是 TLS 也不是 HTTP，或者 ClientHello 被拆成好几块、长度字段乱写、主机名超长或含控制字符：识别失败只当作没有名字，不能 panic，也不能阻塞转发。由 Task 4 的模糊输入测试钉住。
3. 会话重建（USB 接管、拔线、唤醒）后，界面不能出现负速率或沿用旧的「自 HH:mm」。由 Task 3 的 `activity` 测试和 Task 7 的会话代号测试钉住。
4. 会话中途 IP 库下载失败，或者本地库损坏：不能删掉能用的旧库，页面要回到正确的状态。由 Task 2 的安装测试和 Task 7 的状态测试钉住。
5. 只读客户端（非活动会话的用户）请求地图会被拒，而且拒绝后不能把数据泄露给它。由 Task 6 的权限测试钉住。

---

### Task 1: cg-map 基础：站点归并与服务目录

**Files:**
- Create: `crates/cg-map/Cargo.toml`（依赖只有 `serde`），`crates/cg-map/src/lib.rs`，`crates/cg-map/src/site.rs`，`crates/cg-map/src/catalog.rs`
- Modify: `Cargo.toml`（`[workspace.dependencies]` 加 `cg-map = { path = "crates/cg-map" }`）
- Port from: `Sources/SharedMap/TrafficSite.swift`、`Sources/SharedMap/ServiceCatalog.swift`；测试移植自 `Tests/ProxyCoreTests/TrafficSiteTests.swift`、`Tests/SharedMapTests/ServiceCatalogTests.swift`

**Interfaces:**
- Produces:
  - `cg_map::site::site(host: &str) -> Option<String>`
  - `cg_map::catalog::{Service, SERVICES: &[Service], match_site(site: &str) -> Option<&'static Service>}`
  - `Service { id, zh_name: Option<&str>, name, monogram, hex: u32, sites: &[&str], split_only: bool }`
  - `Service::display_name(&self, chinese: bool) -> &str`

- [ ] **Step 1：写失败的测试。** 把 `TrafficSiteTests.swift` 的每条用例改写成 Rust 的 `#[test]`，测试名沿用 Swift 方法名的 snake_case。另加两条：`site("speed.cloudflare.com.") == Some("cloudflare.com")`、`site("[::1]") == None`。再把 `ServiceCatalogTests.swift` 里涉及地图匹配的用例改写过来，加一条：`split_only` 的条目永远不被 `match_site` 匹配。
- [ ] **Step 2：** 运行 `cargo test -p cg-map`，确认因模块缺失而失败。
- [ ] **Step 3：实现。**
  - `site`：逐条照 Swift 移植，二级后缀表逐字照抄。
  - `SERVICES`：把 Swift 的数据逐条移植成 `const` 表，顺序不变，在文件头注明「移植自 CellProxy 2ef3edc ServiceCatalog.swift」。
  - `match_site`：只按 `sites` 匹配。规则（完全相等，或以 `.<site>` 结尾）照 Swift 的匹配函数。
- [ ] **Step 4：** 运行 `cargo test -p cg-map`，全部通过。再跑一遍 Global Constraints 里的检查。
- [ ] **Step 5：** 提交，提交信息 `feat(cg-map): registrable sites and the service catalog`。

### Task 2: cg-map：IP 库读取与安装

**Files:**
- Create: `crates/cg-map/src/geoip.rs`、`crates/cg-map/src/store.rs`、`crates/cg-map/tests/fixtures/`（测试里用代码生成，不提交二进制）
- Modify: `crates/cg-map/Cargo.toml`（加 `sha2.workspace = true`、`serde_json.workspace = true`，以及 `flate2 = { version = "1", default-features = false, features = ["rust_backend"] }`，并登记到 workspace 依赖）
- Port from: `Sources/SharedMap/GeoIPDatabase.swift`、`GeoIPStore.swift`；测试移植自 `Tests/SharedMapTests/GeoIPDatabaseTests.swift`、`GeoIPStoreTests.swift`

**Interfaces:**
- Produces:
  - `cg_map::geoip::{Database, Region}`，其中 `Region { country: String, name: String, latitude: f64, longitude: f64 }`。
  - `Region::label(&self) -> String`：返回 "California, US"；`name` 为空时只返回 "US"。
  - `Database::from_bytes(raw: Vec<u8>) -> Result<Database, GeoIpError>`
  - `Database::region(&self, address: &str) -> Option<&Region>`
  - `Database::month(&self) -> u32`
  - `cg_map::store::{Manifest { month: u32, file: String, sha256: String, bytes: u64 }, MANIFEST_URL_HOST: &str = "geoip.cellglide.com", MANIFEST_PATH: &str = "/latest.json", CHECK_INTERVAL: Duration = 7 天}`
  - `store::install(payload: &[u8], manifest: &Manifest, dir: &Path) -> Result<Database, GeoIpError>`
  - `store::load(dir: &Path) -> Option<Database>`
  - `store::check_due(dir: &Path, now: SystemTime) -> bool`
  - `store::mark_checked(dir: &Path, now: SystemTime) -> io::Result<()>`
  - `GeoIpError { Malformed, Size, Checksum, Month, Io(String) }`

- [ ] **Step 1：写失败的测试。**
  - 先在测试里写一个 `build_cgip(regions, v4_ranges, v6_ranges, month) -> Vec<u8>` 辅助函数。格式以 Swift 的 `GeoIPDatabase` 读取代码为准：魔数 `CGIP`、版本 1、各项计数、月份为 `u16 + 200000`。
  - 把 `GeoIPDatabaseTests.swift` 的用例逐条移植：IPv4、IPv6、边界地址、IPv4 映射的 IPv6、损坏的计数被拒、标签。
  - `install` 的测试：
    - `install_rejects_wrong_size`、`install_rejects_wrong_checksum`、`install_rejects_wrong_month`：每种情况都返回对应的错误，并且目录里原有的 `geoip.bin` 字节不变。
    - `install_accepts_raw_deflate`：用 `flate2::write::DeflateEncoder` 压缩的数据能装上；用 zlib 头压缩的数据返回 `Malformed`。
    - `install_replaces_atomically`：先写临时文件再 rename，不留下 `.tmp` 文件。
  - `check_due` 的测试：没有记录时为 true；6 天前检查过为 false；8 天前检查过为 true。
- [ ] **Step 2：** 运行 `cargo test -p cg-map`，确认失败。
- [ ] **Step 3：实现。**
  - 压缩格式用 raw DEFLATE（`flate2::read::DeflateDecoder`），解压后最多 64 MiB，超出返回 `Malformed`。
  - 上次检查的时间写在 `dir/checked`，内容是 Unix 秒数的文本。
- [ ] **Step 4：** 运行 `cargo test -p cg-map` 和全部检查。
- [ ] **Step 5：** 提交，提交信息 `feat(cg-map): the GeoIP database and its verified install`。

### Task 3: cg-map：分组、速率与地点

**Files:**
- Create: `crates/cg-map/src/places.rs`、`crates/cg-map/src/activity.rs`
- Port from: `Sources/SharedMap/Destinations.swift`（`DestinationGroup`、`DestinationGroups.make`）、`Sources/DesktopCore/MapPlaces.swift`、`Sources/SharedMap/MapTypes.swift`（`MapPlace`、`MapExit`、`MapActivity`）；测试移植自 `Tests/SharedMapTests/DestinationsTests.swift`、`MapActivityTests.swift`、`Tests/DesktopCoreTests/MapModelLogicTests.swift`（只移植与分组、速率相关的部分）

**Interfaces:**
- Consumes：Task 1 的 `catalog::match_site`，Task 2 的 `Database`、`Region`。
- Produces:
  - `cg_map::places::Total { site: String, address: String, path: Path, uploaded: u64, downloaded: u64 }`
  - `enum Path { Phone, Wifi }`：以 serde 的 snake_case 序列化。
  - `places::Group { path, service: String, site: String, region: Region, uploaded, downloaded, address: String, addresses: u32 }`
  - `places::groups(totals: &[Total], db: &Database, name: impl Fn(&str) -> String) -> Vec<Group>`
  - `places::Place { id, service, site, location, lat, lon, bytes: i64, upload_rate: f64, download_rate: f64, path, address, addresses, weight: f64 }`
  - `Place::active(&self) -> bool`：照 Swift 的 `active`，判断速率是否大于 0。
  - `places::SHOWN: usize = 24`
  - `places::id(path, group) -> String`：格式为 `"phone|<service>|<label>"`。
  - `activity::Activity`：`Activity::new()`；`record(&mut self, current: &HashMap<String, (u64, u64)>, now: Instant) -> HashMap<String, (f64, f64)>`；`WINDOW = 6 s`。
  - `places::places(groups: &[Group], activity: &mut Activity, now: Instant) -> Vec<Place>`：取前 24 个，计算速率和权重。

- [ ] **Step 1：写失败的测试。** 把三个 Swift 测试文件里对应的用例逐条移植，再补以下几条：
  - `rates_never_negative_when_totals_drop`：总量下降时速率为 0。
  - `first_record_has_no_rates`：第一次记录没有速率。
  - `unnamed_addresses_merge_per_region_with_busiest_address`：同一地区未识别的地址合并成一个地点，并带上最忙的地址。
  - `ties_sort_by_service_then_phone_first`：流量相同时先按服务名排序，再让 `Phone` 排在前面。
  - `weight_is_one_when_all_equal`：所有地点流量相同时权重都是 1。
- [ ] **Step 2：** 运行测试，确认失败。
- [ ] **Step 3：实现。** 逐行照 Swift 移植。时间用 `Instant`；Swift 的 `TimeInterval` 秒数改成 `Duration`。
- [ ] **Step 4：** 运行测试和全部检查。
- [ ] **Step 5：** 提交，提交信息 `feat(cg-map): places grouped by service and region, with rates`。

### Task 4: cg-core：名字表与首包识别

**Files:**
- Create: `crates/cg-core/src/destinations/mod.rs`、`names.rs`、`dns.rs`、`host_peek.rs`
- Modify: `crates/cg-core/src/lib.rs`（`pub mod destinations;`）
- Port from: CellProxy 的 `Sources/DesktopCore/Split/AddressNames.swift`、同目录下的 `DNSAnswers`（用 grep 找到它所在的文件）、`HostPeek`（`USBTransport.swift` 引用的类型，用 grep 找到）；测试移植自 `Tests/DesktopCoreTests/AddressNamesTests.swift`、`HostPeekTests.swift`

**Interfaces:**
- Produces:
  - `destinations::dns::answers(reply: &[u8]) -> Option<(String, Vec<(IpAddr, u32)>)>`：返回查询的名字，以及 A/AAAA 记录和它们的 TTL。
  - `destinations::Names`：线程安全，内部加锁。
    - `Names::new(capacity: usize) -> Names`；常量 `NAMES_CAPACITY = 8192`。
    - `learn_reply(&self, reply: &[u8], now: Instant)`
    - `learn_host(&self, host: &str, address: IpAddr, now: Instant)`：有效期 600 秒。
    - `host(&self, address: IpAddr, now: Instant) -> Option<String>`
  - `destinations::host_peek::host(first: &[u8]) -> Option<String>`：从 TLS SNI 或明文 HTTP 的 `Host` 里取主机名，去掉端口、转成小写。

- [ ] **Step 1：写失败的测试。** 把两个 Swift 测试文件逐条移植过来，再补以下几条：
  - `peek_fragmented_client_hello_returns_none`：只给 ClientHello 的前 20 字节时返回 `None`，不 panic。
  - `peek_rejects_control_chars_and_overlong_names`：名字长度超过 253，或含 `\0`、`\r` 时返回 `None`。
  - `peek_survives_arbitrary_bytes`：用固定种子的 xorshift 生成 10 000 段随机字节，全部调用一遍，不能 panic。
  - `dns_answers_handles_compression_and_cnames`：报文里有名字压缩和 CNAME 链时，返回原始查询的名字和末端的 A 记录。
  - `ttl_is_clamped`：TTL 为 5 时按 60 秒存，为 99 999 时按 3600 秒存。
  - `oldest_learned_is_evicted_past_capacity`：容量设为 3，学了 4 条后，最早的那条消失。
- [ ] **Step 2：** 运行 `cargo test -p cg-core destinations`，确认失败。
- [ ] **Step 3：实现。** 照 Swift 移植。DNS 解析手写，最多跟随 16 个压缩指针，越界一律返回 `None`，不新增依赖。
- [ ] **Step 4：** 运行测试和全部检查。
- [ ] **Step 5：** 提交，提交信息 `feat(cg-core): address names from DNS answers and first bytes`。

### Task 5: cg-core：账本与计数转发

**Files:**
- Create: `crates/cg-core/src/destinations/ledger.rs`、`crates/cg-core/src/destinations/relay.rs`
- Modify:
  - `crates/cg-core/src/forwarder.rs`：`handle` 改用 `relay::copy_counted`；`Forwarder::start` 和 `start_with` 增加 `session: Option<Arc<SessionMap>>` 参数。
  - `crates/cg-core/src/udp_bridge.rs`：上传和下载都计数；端口 53 的应答喂给 `names.learn_reply`。
  - `crates/cg-core/Cargo.toml`：加 `cg-map.workspace = true`。
  - 所有调用 `Forwarder::start` 的地方：`checks` 转发器传 `None`。
- Port from：CellProxy 的 `Sources/DesktopCore/DestinationLedger.swift`。

**Interfaces:**
- Consumes：Task 4 的 `Names`、`host_peek::host`、`dns`；Task 1 的 `cg_map::site::site`；Task 3 的 `cg_map::places::{Total, Path}`。
- Produces:
  - `destinations::Ledger::new(limit: usize) -> Ledger`；常量 `LEDGER_LIMIT = 2000`。
  - `Ledger::record(&self, address: IpAddr, upload: u64, download: u64, names: &Names, now: Instant)`：出口固定为 `Path::Phone`。
  - `Ledger::totals(&self, names: &Names, now: Instant) -> Vec<cg_map::places::Total>`
  - `Ledger::started_at(&self) -> Option<SystemTime>`
  - `destinations::SessionMap { pub generation: u64, pub ledger: Ledger, pub names: Names, exit_ip: Mutex<Option<String>> }`
    - `SessionMap::new(generation: u64) -> Arc<SessionMap>`
    - `set_exit_ip(&self, ip: Option<String>)`
    - `exit_ip(&self) -> Option<String>`
  - `destinations::excluded(port: u16, host: Option<&str>) -> bool`：判断规则见 Global Constraints。
  - `destinations::LearningUpstream<U: Upstream>`：包住 `resolver::Upstream`，把每个应答喂给 `names.learn_reply`，应答原样返回。

- [ ] **Step 1：写失败的测试。** 用 `testing::FakePhone` 和 `FakeMux` 写，放在 `forwarder.rs` 的测试模块里：
  - `tcp_relay_counts_both_ways`：经转发器发 1000 字节、收 3000 字节后，`totals()` 里对应地址记作上传 1000、下载 3000。
  - `first_bytes_are_forwarded_unchanged_and_at_once`：客户端发一个带 SNI 的 ClientHello 后保持连接不关；假手机在 1 秒内收到完全相同的字节；`names.host(addr)` 返回该 SNI。
  - `excluded_connections_are_relayed_but_not_recorded`：SNI 为 `speed.cloudflare.com` 的连接照常收发，但 `totals()` 为空。
  - `port_53_is_not_recorded_and_teaches_names`：UDP 关联里发往端口 53 的往返，`totals()` 为空，应答里的 A 记录进入 `names`。
  - `udp_counts_per_datagram`：上传和下载各两个数据报，字节数分别相加。
  - `checks_forwarder_records_nothing`：用 `None` 启动的转发器照常工作，没有任何记账。

  放在 `ledger.rs` 里：
  - `limit_keeps_the_busier_half`：上限设为 4，记 5 个地址后剩下流量最大的 2 个。
  - `site_is_refreshed_from_names_on_read`：读快照时，用名字表里更新的站点名替换旧的。
  - `started_at_is_first_traffic`：开始时间是第一笔流量的时间。
- [ ] **Step 2：** 运行 `cargo test -p cg-core`，确认新测试失败、旧测试仍然通过。
- [ ] **Step 3：实现。**
  - `copy_counted(client, peer, target: SocketAddr, session: Option<&SessionMap>)` 双向复制，每块 16 KiB。每写出一块，先在本连接的局部计数里累加；每累计满 64 KiB 或连接结束时，调用一次 `ledger.record`，以减少锁竞争。
  - 首块数据：先把读到的这一块原样写给手机，再调用 `host_peek::host` 学名字，并据此决定这个连接是否被排除。
  - `copy_counted` 必须保持 `copy_bidirectional` 的半关闭语义：一端 EOF 时，对另一端执行 shutdown。
  - 目标端口为 53 的 TCP 连接：下行数据按 DNS-over-TCP 的格式（每条消息前有 2 字节长度）逐条喂给 `names.learn_reply`，最多解析 64 KiB，超出的部分只转发不解析。为此加一个测试 `tcp_port_53_teaches_names`。
- [ ] **Step 4：** 运行 `cargo test --workspace` 和全部检查。
- [ ] **Step 5：** 提交，提交信息 `feat(cg-core): count each session's traffic per destination`。

### Task 6: 出口 IP、控制器接线与 IPC

**Files:**
- Modify:
  - `crates/cg-core/src/exit_check.rs`：给 `ExitProbe` 加一个带默认实现的方法 `check_ip`，`HttpsProbe` 重写它。
  - `crates/cg-core/src/controller.rs`：
    - `establish` 创建 `SessionMap::new(self.generation)`，交给主转发器；DoH 上游包上 `LearningUpstream`；建连时的出口检查改用 `check_ip`，把结果存进 `SessionMap`。
    - `full_check` 改用 `check_ip`，每次都更新出口 IP，失败时保留旧值。
    - `Active` 持有 `Arc<SessionMap>`；`teardown` 后不再对外可见。
  - 在 `Controller` 上加一个共享的 `current: Arc<std::sync::Mutex<Option<Arc<SessionMap>>>>`，由 actor 在 `begin_session` 和 `teardown_because` 时设置或清空。
  - `crates/cg-ipc/src/lib.rs`：加 `Request::Destinations`、`Response::Destinations { snapshot: DestinationsSnapshot }`；`PROTOCOL_VERSION` 改成 8。
  - `crates/cg-service/src/access.rs`：`Destinations` 归入 `needs_full`。
  - `crates/cg-service/src/server.rs`：处理新请求。
  - `crates/cg-ffi/src/api/samples.rs` 和夹具：补样例。

**Interfaces:**
- Consumes：Task 5 的 `SessionMap`、`LearningUpstream`。
- Produces:
  - `ExitProbe::check_ip(&self, socks_port: u16) -> BoxFuture<'_, (bool, Option<String>)>`：默认实现是 `(check(port).await, None)`。
  - `cg_ipc::DestinationsSnapshot { session: Option<u64>, started_at: Option<jiff::Timestamp>, exit_ip: Option<String>, totals: Vec<DestinationTotal> }`
  - `cg_ipc::DestinationTotal { site: String, address: String, path: String, uploaded: u64, downloaded: u64 }`：`path` 现在固定为 `"phone"`。cg-ipc 不依赖 cg-map，在 cg-ffi 里转换。
  - `Controller::destinations(&self) -> DestinationsSnapshot`：同步方法，不经过 actor。

- [ ] **Step 1：写失败的测试。**
  - `exit_check.rs`：
    - `trace_ip_is_parsed`：本地 TLS 假服务器返回 `200`，正文里有 `ip=203.0.113.9`，解析出 `(true, Some("203.0.113.9"))`。
    - `trace_without_ip_keeps_result`：正文里没有 `ip=` 时，返回 `(true, None)`。
    - `oversized_body_is_cut_at_4k`：`ip=` 出现在第 5000 字节之后时，返回 `(true, None)`。
    - `non_200_is_false`：状态不是 200 时，返回 `(false, None)`。

    测试 TLS 的做法沿用 `exit_check.rs` 或 cg-tools 已有的测试证书方式。
  - 控制器测试，放在 `controller/tests` 下，沿用现有的写法：
    - `destinations_follow_the_session`：连接后 `destinations().session == Some(g)`；经转发器传数据后能看到 totals；`teardown` 后变成 `None` 和空列表；重连后 `session` 是新的代号，totals 为空。
    - `exit_ip_comes_from_the_exit_check`：假的 `ExitProbe` 返回 IP 时，快照里有这个 IP；下一次完整检查返回 `(true, None)` 时，仍然保留原来的 IP。
  - `access.rs`：在 `classifies_requests` 里加一条断言 `needs_full(&Request::Destinations)`。
  - `server.rs`：
    - `read_only_peers_get_no_destinations`：参照现有的 `read_only_peers_get_no_wireless_request_nor_the_passphrase` 写，只读的连接得到权限错误，回复里没有 `totals`。
- [ ] **Step 2：** 运行测试，确认失败。
- [ ] **Step 3：实现。** `HttpsProbe::run` 读完状态行后，再读至多 4096 字节，在其中按行找 `ip=` 开头的一行，把值解析成 `IpAddr`，再用 `to_string()` 输出。
- [ ] **Step 4：** 运行 `CG_FFI_BLESS=1 cargo test -p cg-ffi` 重写夹具，再跑一遍全部检查。
- [ ] **Step 5：** 提交，提交信息 `feat: the session's destinations over IPC, with the phone's exit address`。

### Task 7: cg-ffi：IP 库下载、地图循环与 MapView

**Files:**
- Create:
  - `crates/cg-ffi/src/map.rs`：负责 `MapStart`、`MapStop` 两个命令和地图循环。
  - `crates/cg-ffi/src/views/map.rs`
- Modify:
  - `crates/cg-tools/src/https.rs`：加 `get_limited`。
  - `crates/cg-ffi/src/api.rs`：加 `Command::MapStart`、`Command::MapStop`、`Event::MapProgress { view: MapView }`。
  - `crates/cg-ffi/src/runtime.rs`：分派这两个命令；`Config` 加 `geoip_dir: PathBuf`，默认值是 `cg_tools::paths::app_dir().join("GeoIP")`，测试里改成临时目录。
  - `crates/cg-ffi/src/views/mod.rs`
  - `crates/cg-ipc/src/describe/ui.rs`：加 `Section::Map`，放在「活动」组 `History` 前面。Linux 的 `GROUPS` 不含它，用 `#[cfg(windows)]` 分出两个常量，`flat == ALL` 的测试改为比较「显示的 Section」。
  - `crates/cg-ffi/src/views/chrome.rs`
  - `crates/cg-i18n/locales/*.yml` 和 `KEYS`
  - `crates/cg-ffi/Cargo.toml`：加 `cg-map`。
  - samples 和夹具。

**Interfaces:**
- Consumes：Task 2 的 `store::*`，Task 3 的 `groups`、`places`、`Activity`，Task 6 的 `DestinationsSnapshot`。
- Produces:
  - `cg_tools::https::get_limited(target, path, user_agent, timeout, max_body: usize) -> Result<(u16, Vec<u8>), ToolError>`
  - `views::MapView`：

    ```
    MapView {
        phase: MapPhase,
        progress: Option<f32>,
        title: String,
        exits: Vec<ExitRowView>,
        rows: Vec<PlaceRowView>,
        idle_note: Option<String>,
        since_note: Option<String>,
        message: Option<String>,
        detail: Option<String>,
        retry: Option<String>,
        credit: String,
        credit_url: String,
        globe: GlobeData,
    }
    ```

  - `MapPhase`：`Loading`、`Failed`、`NotConnected`、`Empty`、`Live`、`Idle`、`NoAccess`，以 serde 的 snake_case 序列化。
  - `PlaceRowView { id, service, subtitle, bytes_text, monogram, color: String（"#rrggbb"）, active: bool }`：`subtitle` 是「地区 — iPhone」；未识别的地点改为「地区 — iPhone · 地址 等 N 个」，具体格式照 Mac 的文案。
  - `ExitRowView { label: "iPhone", location: Option<String> }`
  - `GlobeData { exits: Vec<GlobeExit { lat, lon, kind }>, places: Vec<GlobePlace { id, lat, lon, weight, upload_rate, download_rate, active }> }`：这是原样转交给地球页面的数据。
  - `Command::MapStart`：开始循环，立即发出一次 `MapProgress`，之后每 2 秒一次；`Command::MapStop`：停止循环，丢掉 `Activity`。

- [ ] **Step 1：写失败的测试。** 写在 `views/map.rs` 和 `map.rs` 里，参照 `views::history` 和 `speed.rs` 的测试方式。时间和时区由参数传入；网络用本地假 HTTP 服务器，经 `get_with` 的测试入口访问。
  - `phase_*`：设计 §3.2 表格里的每个状态各写一条。例如：
    - 没有会话时为 `NotConnected`；
    - 有会话但 totals 为空时为 `Empty`；
    - 地点都没有速率时为 `Idle`，并带 `since_note`，其中时间按本地时区格式化成 `HH:mm`；
    - 服务返回权限错误时为 `NoAccess`。
  - `session_change_resets_activity`：会话代号变了之后，第一帧所有地点的速率都是 0，`since_note` 用新的开始时间。
  - `download_flow`：
    - 没有本地库时，下载 manifest 和文件，校验通过后安装，阶段从 `Loading` 变成就绪；
    - 文件校验失败、本地也没有库时，阶段为 `Failed`；
    - 文件校验失败但本地有旧库时，继续用旧库，阶段不是 `Failed`；
    - `check_due` 为 false 时不发任何请求。
  - `strings_in_both_languages`：`zh-CN` 和 `en` 下的标题分别是「访问地图」和「Destination map」，署名是「IP Geolocation by DB-IP」。
  - `chinese_service_names`：中文界面下，有中文名的服务显示中文名。
  - `sidebar_has_map_before_history_on_windows`：仅在 Windows 编译这条测试。
- [ ] **Step 2：** 运行测试，确认失败。
- [ ] **Step 3：实现。**
  - 下载：先请求 `/latest.json`，上限 64 KiB，超时 15 秒；再请求文件本身，上限 16 MiB，超时 120 秒。User-Agent 用 `cg_ipc::user_agent()`。进度没有逐字节上报，只发 0、0.5、1 三个值。
  - 循环：每 2 秒调用一次 `cg_ipc::client::call(Request::Destinations)`；然后在阻塞线程里依次调用 `groups`、`places`；最后拼出视图。
  - 新增的文案键：`map.title`、`map.exits`、`map.services`、`map.loading`、`map.failed`、`map.retry`、`map.empty`、`map.empty_detail`、`map.idle`、`map.since`、`map.unknown`、`map.not_connected`、`map.no_access`、`map.credit`。其中 `map.not_connected` 和 `map.no_access` 是 Windows 新写的，其他都从 Mac 照抄。
- [ ] **Step 4：** 运行 `CG_FFI_BLESS=1` 重写夹具，再跑一遍全部检查。
- [ ] **Step 5：** 提交，提交信息 `feat(cg-ffi): the destination map view and its GeoIP download`。

### Task 8: C# 模型与 MapViewModel

**Files:**
- Modify: `windows/CellGlide.Core/Models/{Commands,Events,Views,CoreJsonContext}.cs`，以及 C# 侧的 `Section` 枚举（与 Rust 对应）
- Create: `windows/CellGlide.Core/ViewModels/MapViewModel.cs`
- Test: `windows/CellGlide.Tests/ContractTests.cs`、`ViewModelTests.cs`

**Interfaces:**
- Consumes：Task 7 的 JSON 形状。
- Produces：`MapViewModel`，其成员如下：
  - `Start()`、`Stop()`：分别发送 `MapStart`、`MapStop`；
  - 可绑定属性：`Phase`、`Rows`（`ObservableCollection<PlaceRowView>`，按 `id` 原位更新，不整表替换）、`Exits`、`Notes`；
  - `event Action<string>? GlobeJson`：每次收到 `MapProgress` 时触发，参数是 `GlobeData` 序列化后的 JSON；
  - `Highlight(string? id)`：只在 C# 侧使用，触发高亮事件给地球页面。

- [ ] **Step 1：写失败的测试。**
  - `ContractTests`：夹具里的 `map_progress` 事件能反序列化，并且字段齐全。
  - `ViewModelTests`：
    - `map_rows_update_in_place`：两帧数据中相同 `id` 的行是同一个对象实例。
    - `stop_sends_map_stop`
    - `globe_json_is_raised_per_frame`
- [ ] **Step 2：** 运行 `scripts/check-windows-core.ps1`，确认失败。
- [ ] **Step 3：实现。**
- [ ] **Step 4：** 再跑 `scripts/check-windows-core.ps1`，全部通过。
- [ ] **Step 5：** 提交，提交信息 `feat(windows): the destination map's models and view model`。

### Task 9: WinUI 页面与 WebView2 地球

**Files:**
- Create:
  - `windows/CellGlide.App/Pages/MapPage.xaml` 和 `MapPage.xaml.cs`
  - `windows/CellGlide.App/Assets/Map/globe.html`、`globe.js`
  - `globe-map.png` 和 `cobe-LICENSE.txt`：从 CellProxy 的 `Sources/SharedMap/Globe/` 原样复制。
- Modify:
  - `MainWindow.xaml.cs`：在 `Create` 里加 `Section.Map => new MapPage(App.Current.Map)`。
  - `App.xaml.cs`：创建 `Map` 视图模型。
  - `CellGlide.App.csproj`：`Assets\Map\**` 设为 Content，并复制到输出目录。
  - 关于页的第三方许可列表：把 cobe 的 MIT 许可加进去，加到许可文本的来源里，具体看 `LicenseText.cs` 和打包脚本。
- Port from：`Sources/SharedMap/Globe/Globe.metal`（188 行）、`GlobeRenderer.swift`（482 行）、`Desktop/macOS/CellProxyMac/App/Pages/MapPage.swift`。

**Interfaces:**
- Consumes：Task 8 的 `MapViewModel`。
- Produces：页面和 JS 之间的消息协议。
  - 宿主发给页面：
    - `{"type":"data","exits":[…],"places":[…]}`
    - `{"type":"highlight","id":string|null}`
    - `{"type":"theme","dark":bool}`
    - `{"type":"motion","reduced":bool}`
    - `{"type":"pause","paused":bool}`
  - 页面发给宿主：`{"type":"ready"}`

- [ ] **Step 1：移植着色器。** 把 `Globe.metal` 里的三套着色器（地球、弧线、圆盘）移植成 WebGL2 GLSL ES 3.00，写进 `globe.js`。所有常量逐字照抄，并在 `globe.js` 文件头注明「移植自 CellProxy 2ef3edc」。
- [ ] **Step 2：移植绘制逻辑。** 把 `GlobeRenderer.swift` 的 `draw`、`markers`、`flow`、`intensity`、`point`、`arcPoint`、`project`、`turn`、拖动、`focus` 移植成 JS，数值照抄。
  - 帧率：动画开启时用 `requestAnimationFrame`，限到 30 帧，拖动时 60 帧；`reduced` 为真或 `paused` 为真时，只在收到新数据时重绘。
- [ ] **Step 3：写 `MapPage`。**
  - 布局照设计 §3.1：宽度至少 600 时左右排列，地球边长 `max(160, min(高 − 84, (宽 − 72) × 0.56))`；更窄时上下排列，整页滚动。
  - WebView2 的设置：
    - 用户数据目录设为 `%LOCALAPPDATA%\CellGlide\WebView2`；
    - 用 `SetVirtualHostNameToFolderMapping("map.cellglide.invalid", <Assets\Map>, DenyCors)` 映射本地文件；
    - 在 `NavigationStarting` 和 `WebResourceRequested` 里，拒绝所有不是 `https://map.cellglide.invalid/` 开头的请求；
    - 关闭开发者工具、默认右键菜单、缩放、状态栏、自动填充和密码保存；
    - 关闭 HTTP 缓存：启动参数加 `--disk-cache-size=1`。
  - WebView2 运行时不可用时，用占位文字代替地球，文案键 `map.webview_missing`（中文「地球需要 Microsoft Edge WebView2 运行时」，英文 "The globe needs the Microsoft Edge WebView2 Runtime"），这个键加进 Task 7 的那组键里。
  - 生命周期：
    - `Loaded` 时调用 `vm.Start()`；
    - `Unloaded` 和窗口最小化时，调用 `vm.Stop()`，并 `Close()` 掉 WebView2；
    - 鼠标悬停行时调用 `Highlight`；
    - 跟随应用的深浅色，发送 `theme` 消息；
    - 根据 `UISettings.AnimationsEnabled` 发送 `motion` 消息。
- [ ] **Step 4：验证。**
  - 运行 `scripts/check-windows-core.ps1` 和 `scripts/build-windows.ps1`（只构建，不安装）。
  - 加一条 C# 测试 `map_assets_are_copied`：检查构建输出里有 `Assets\Map\globe.html`、`globe.js`、`globe-map.png`。
  - 在报告里写明哪些内容只能由主持人手动看：外观、拖动、高亮。
- [ ] **Step 5：** 提交，提交信息 `feat(windows): the destination map page and its WebGL globe`。

### Task 10: 版本、性能基准与验收文档

**Files:**
- Modify：`Cargo.toml`（`version = "1.2.0"`），以及 C# 和打包脚本里写着版本号的位置（用 grep 找 `1.1.0`，逐个确认）。
- Create:
  - `crates/cg-core/benches/relay.rs`：如果项目没有用 bench，就改成一个 `#[ignore]` 的测试，用 `cargo test -- --ignored relay_throughput` 运行。
  - `docs/validation/windows-1.2.md`：验收清单。
  - `docs/release/windows-1.2.0-notes.md`：发布说明草稿，中文、英文、西语。

- [ ] **Step 1：写基准。** 用 `FakePhone`，32 个并发连接，各自双向传 64 MB，分别跑 `copy_counted` 和 `copy_bidirectional`，打印两者的吞吐。断言前者不低于后者的 95%（设计 §10.3）。
- [ ] **Step 2：写验收清单。** 照设计 §10.3 和 §10.4 列出逐项：
  - 和 1.1.0 对比的三次测速中位数，门槛 3%；
  - USB 和无线各一次的真机检查；
  - 测速后地图里没有测速流量；
  - 网络快照前后对比；
  - 拿用户 2026-12-02 的截图做外观对照；
  - 卸载时说明：只有加 `-Purge` 才会删除 `%LOCALAPPDATA%\CellGlide`（包括 GeoIP 和 WebView2 目录），这和设计 §8.2 的说法有出入，以 `uninstall.ps1` 为准，并在设计的「实现中的变更」里记一笔。
- [ ] **Step 3：写发布说明草稿。** 参照 `docs/release/windows-1.1.0-notes.md` 的结构，写明新增访问地图，以及第一次打开时会下载位置数据。
- [ ] **Step 4：** 跑一遍全部检查，再手动运行一次基准。
- [ ] **Step 5：** 提交，提交信息 `release: Windows 1.2.0 version, relay benchmark and acceptance list`。
