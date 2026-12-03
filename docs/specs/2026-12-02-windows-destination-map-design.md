# Windows 访问地图设计（1.2）

日期：2026-12-02 · 状态：待评审 · 分支：`windows`
前置：[Windows 1.0 设计](2026-10-29-windows-1.0-design.md)、[Windows 无线设计](2026-11-13-windows-wireless-design.md)。Mac 版的实现在 CellProxy 仓库（`2ef3edc`），下称「Mac 版」，主要文件：

- 统计：`Sources/DesktopCore/DestinationLedger.swift`、`Sources/DesktopCore/Split/AddressNames.swift`、`Sources/DesktopCore/USBTransport.swift`（`HostPeek`）、`Sources/DesktopCore/USBUDPBridge.swift`
- 定位与分组：`Sources/SharedMap/`（`GeoIPDatabase`、`GeoIPStore`、`Destinations`、`MapTypes`、`ServiceCatalog`、`TrafficSite`）、`Sources/DesktopCore/MapPlaces.swift`
- 页面：`Desktop/macOS/CellProxyMac/App/MapModel.swift`、`App/Pages/MapPage.swift`、`Sources/SharedMap/Globe/`（`Globe.metal`、`GlobeRenderer.swift`、`globe-map.png`、`cobe-LICENSE.txt`）
- 测试：`Tests/SharedMapTests/`、`Tests/DesktopCoreTests/{AddressNames,HostPeek,MapModelLogic}Tests.swift`、`Tests/ProxyCoreTests/TrafficSiteTests.swift`
- 文案：`Sources/SharedLocalization/Resources/{zh-Hans,en}.lproj/Localizable.strings`

## 1. 意图

用户想知道：连着 iPhone 时，这台电脑的流量都去了哪些服务、在世界哪里、现在谁在传数据。Mac 版的「访问地图」已经回答了这个问题（地球上从 iPhone 出口画弧线到各个目的地，旁边列出服务和流量），Windows 版做一个看起来、算起来都一样的页面。

## 2. 目标、非目标与反目标

目标：

- 侧栏「活动」组新增「访问地图」，位于「连接记录」之前，和 Mac 的顺序一致。
- 连着 iPhone（USB 或无线）时，显示本次会话里电脑经 iPhone 发出的流量：按「服务 + 地区」合并，最多 24 个地点，每 2 秒刷新，正在传数据的点有速率和流动的点。
- 出口显示 iPhone 的公网出口所在地区（「iPhone · California, US」）。
- 地球的外观、颜色、弧线、标记大小、高亮规则和 Mac 版一致。
- 统计、域名学习、分组逻辑放在跨平台的 Rust 代码里，Linux 以后可直接复用。

非目标（第一版不做）：

- Wi‑Fi 出口和双出口：Windows 版没有分流功能。
- 没连 iPhone 时显示本机自己的连接（Mac 的 Wi‑Fi 模式靠 `nettop`，Windows 上要另做 ETW 统计）。没连时页面只显示空状态。
- 历史记录：数据只在内存，会话结束清零，和 Mac 一致。
- Linux 界面：本版只做 Windows 页面；Rust 部分在 Linux 上也编译并通过测试。
- CLI 命令。
- iPhone 端的任何改动。

反目标（出现即算失败）：

- 访问记录写进磁盘、日志、诊断包，或发往任何服务器。
- 为了定位而查询任何在线服务。唯一的网络请求是下载公开的 IP 库，以及已有的出口检查。
- 地图让转发变慢：页面没打开时，统计的开销要小到测速看不出差别（§10.3）。
- 改动其他网卡、路由、DNS 设置（AGENTS.md）。

## 3. 用户体验

### 3.1 页面

布局照 Mac 版 `MapPage`：

- **宽度 ≥ 600 时**：左边是地球（边长 `max(160, min(高 − 84, (宽 − 72) × 0.56))`），下面是图例「— iPhone」；右边上面是「出口」，下面是「服务」列表，可滚动，底部固定署名链接「IP Geolocation by DB-IP」（https://db-ip.com，CC BY 4.0 要求）。
- **更窄时**：地球在上、列表在下，整页滚动。
- 服务行：彩色圆底的字母图标、服务名、「地区 — iPhone」、本次流量。地点是未识别服务时，显示「未识别」，副标题带最忙的那个地址和「等 N 个地址」（Mac 版的 `address` / `addresses`）。
- 鼠标悬停某行时，地球转向该地点，它的弧线加粗到 1.6 倍，其他变淡到 0.35（Mac 的 `highlightWidth` / `dimmed`）。
  > 已改：悬停只高亮、不转动，点击才转向该地点，见 §14「悬停只高亮，点击才转动地球」。
- 地球可以用鼠标拖动旋转。

### 3.2 状态

和 Mac 的 `Phase` 一一对应：

| 状态 | 什么时候 | 显示 |
|---|---|---|
| 加载 | 第一次打开、IP 库下载中 | 「正在加载位置数据…」和进度条；地球半透明 |
| 失败 | 下载失败且本地没有旧库 | 「位置数据下载失败，请联网后重新打开」和「重试」 |
| 未连接 | 没有会话 | 「连接 iPhone 后，这里会显示经 iPhone 访问的网站和 App」（Windows 新增，替代 Mac 的 Wi‑Fi 模式） |
| 空 | 有会话、还没有流量 | 「本次共享还没有访问记录」 |
| 实时 | 有地点在传数据 | 只列正在传数据的地点 |
| 静止 | 有地点但都不在传 | 所有地点变灰，出口下方提示「现在没有正在传输的连接」「显示自 HH:mm 连接以来的总计。」 |

只有 Full 权限的客户端能读地图（§6.3）。只读的客户端看到的是「需要在当前登录的会话里打开」一类提示，文案由实现者沿用已有的只读提示。

### 3.3 文案

中文和英文直接取 Mac 的 `Localizable.strings` 里的对应条目（「访问地图」= Destination map，「出口」，「未识别」= Unidentified，等等），放进 `cg-i18n` 的 `zh-CN.yml` 和 `en.yml`。Windows 新增的条目（未连接状态、只读提示）按同样的语气写中英两份。

## 4. 结构

```
iPhone ──USB/无线── cg-core Forwarder ── hev / cg-netstack ── cellglide0
                     │ 计数 + 读首包域名
                     ▼
               Ledger（内存）   Names（DNS 应答 + 首包域名）   出口 IP（完整检查顺带）
                     └────────── cg-service：Request::Destinations ──────────┐
                                                                             ▼
                         cg-ffi（GUI 进程）：cg-map 定位、分组、速率 → MapView
                                                                             ▼
                         WinUI MapPage：列表（XAML） + 地球（WebView2 + WebGL2）
```

- **cg-core**：新增 `destinations` 模块（账本 `Ledger`、名字表 `Names`、首包域名识别 `host_peek`），挂在 `Forwarder` 和 `udp_bridge` 上。账本属于会话，会话结束（`teardown`）就清空。
- **cg-ipc / cg-service**：新增请求 `Request::Destinations`，返回账本快照和出口 IP。
- **新 crate `cg-map`**：IP 库（读取、下载、校验）、站点归并、服务目录、分组、速率。纯 Rust，不依赖平台，Windows 的 cg-ffi 和以后的 Linux cg-gui 都用它。
- **cg-ffi**：新增 `views::map`，把服务返回的数据和 `cg-map` 的结果拼成已翻译好的 `MapView`；新增订阅命令，页面打开时每 2 秒刷新一次。
- **WinUI**：新增 `Pages/MapPage.xaml`，地球用 `WebView2` 加载打包在应用里的本地页面。

定位放在 GUI 进程而不是服务里，和 Mac 一样：服务只交出地址和字节数，IP 库按用户存放、按用户下载，服务不需要新增任何外网请求。

## 5. 统计（cg-core）

### 5.1 统计点

两种转发引擎（Linux 的 hev、Windows 的 cg-netstack）都把每个 TCP 连接和 UDP 流作为 SOCKS5 请求交给 `cg-core::forwarder`，目标是 IP 地址。所以只需要在 `forwarder::handle` 和 `udp_bridge::associate` 计数，两个平台、USB 和无线都覆盖。

- **TCP**：把 `copy_bidirectional` 换成计数的双向复制：每次写出一块数据，就按块大小记到「目标 IP，上传或下载」。
- **UDP**：每个数据报按它的目标地址（上传）或来源地址（下载）记一次。
- **记录的单位**和 Mac 一样：`(地址, 出口)` 对应上传和下载的字节数，以及首次记账时学到的站点名。出口固定为 `phone`，保留这个字段是为了以后有分流时用。

### 5.2 不计入的流量

和 Mac 一致：

- 健康检查：它们走单独的 `checks` 转发器，不挂账本。
- DNS：解析器经 `DohUpstream` 直接到手机，不经过转发器。另外，目标端口为 53 的 TCP 和 UDP 不计数，只用来学名字（§5.3）。
- 测速：Windows 的测速会经过 `cellglide0` 进入主转发器。首包域名为 `speed.cloudflare.com` 的连接不计数。这是按测速服务器的固定名字排除，Mac 是靠测速不走中继来排除的，结果相同。
- 地图自己的请求：IP 库下载走系统路由，连着时会经过 iPhone 和主转发器。下载的主机 `geoip.cellglide.com` 同样按首包域名排除。
- 排除只发生在写进账本这一步：被排除的连接照样走计数的复制和首包识别，只是最后不记账。这样每个连接走的代码路径相同，§10.3 的测速也能测到计数的开销。

### 5.3 名字

`Names` 是 Mac `AddressNames` 的移植：IP 地址对应主机名，按 TTL 过期（TTL 截在 60～3600 秒），最多 8192 条，超出时淘汰最早学到的。学习来源有三个：

1. 本地解析器（`resolver.rs`）转发回来的每个 DNS 应答：解析其中的 A/AAAA 记录。应答本身原样返回，不做任何改动。
2. 经转发器的端口 53 的 UDP 和 TCP 应答（手机端 DNS 关闭、系统 DNS 直接走隧道时）。
3. 每个 TCP 连接客户端的第一块数据：TLS ClientHello 的 SNI，或明文 HTTP 的 `Host`。移植 Mac 的 `HostPeek`。这一块数据读到后立刻原样转发，不为识别而等待或缓冲更多数据。首包学到的名字覆盖 DNS 学到的（和 Mac 一致），有效期 600 秒。

站点名只保留可注册域（`TrafficSite.site`），完整主机名只在 `Names` 的内存里。

### 5.4 账本

移植 `DestinationLedger`：

- 最多 2000 个地址。超出时按流量保留较大的一半。
- 新地址第一次记账时查一次站点名。读取快照时，名字表里有更新的站点名就用新的，并写回。
- 并发：每个转发任务直接记账，锁只覆盖一次表更新。具体用 `Mutex<HashMap>` 还是分片，由实现者按 §10.3 的性能要求决定。
- 会话开始时间：第一笔流量的时间，界面用来显示「自 HH:mm 连接以来」。
- 生命周期：随 `Active` 创建，`teardown` 时丢弃。只要电脑端重建了会话，就从零开始，和 Mac 一致（Mac 的账本在断开、拔线、手机开始新会话时清零）。这包括 USB 接管无线、拔线回到无线，以及睡眠唤醒后重连，即使 iPhone 的会话 ID 没有变。
- 账本、名字表、出口 IP 都不进日志、健康时间线和诊断包。

### 5.5 出口 IP

不新增请求：完整检查（`HttpsProbe`，每 60 秒一次，经 `checks` 转发器访问 `www.cloudflare.com/cdn-cgi/trace`）本来就会收到 trace 的正文。改为在读完状态行之后，再读最多 4 KiB 正文，解析其中的 `ip=` 行。解析不出来不影响检查结果。最近一次解析到的 IP 存在会话里，会话结束就清掉。

Mac 每 5 分钟查一次出口，失败时 30 秒后重试；Windows 跟随完整检查的节奏，每 60 秒更新一次，比 Mac 更及时，而且不多发请求。会话刚建立时，`establish` 里的那次出口检查同样解析 IP，所以页面一打开就有出口。

## 6. 服务与 IPC

### 6.1 请求

`Request::Destinations` 返回：

```text
DestinationsSnapshot {
    session: Option<u64>,         // 电脑端会话代号（controller 的 generation）；None 表示没有会话
    started_at: Option<Timestamp>,
    exit_ip: Option<String>,
    totals: Vec<DestinationTotal { site, address, path, uploaded, downloaded }>,
}
```

最多 2000 条，每条约 80 字节。页面打开时每 2 秒请求一次，经本地命名管道，开销可以忽略。

`session` 用电脑端每建一次 `Active` 就变一次的代号，不用 iPhone 的 `session_id`。原因是账本随 `Active` 清零（§5.4），而 iPhone 的会话 ID 在 USB 接管、拔线、唤醒后可能保持不变。代号变了，界面就清掉速率历史和地点，和 Mac 的 `reset()` 一样，所以不会出现负速率，「自 HH:mm」也会重新开始。

### 6.2 无线会话

无线会话同样经过 `Forwarder`，自动有数据。出口和图例都叫「iPhone」，不区分 USB 和无线。

### 6.3 权限

访问记录属于隐私数据，而服务以 LocalSystem 运行、统计的是整台电脑经 iPhone 的流量。`Request::Destinations` 归入 `needs_full`：只有 SYSTEM、管理员或当前活动会话的用户能读。只读客户端得到权限错误，界面显示 §3.2 的提示。

## 7. 定位与分组（cg-map）

全部照 Mac 移植，行为以 Mac 的代码和测试为准：

- **IP 库读取**：`CGIP` 二进制格式，以 `GeoIPDatabase.swift` 为准。按地区（省或州）定位，返回国家、名称、经纬度，标签是「California, US」，没有地区名时只显示「US」。
- **下载**：`GeoIPStore` 的流程。先取 `https://geoip.cellglide.com/latest.json`（`month`、`file`、`sha256`、`bytes`），再取它指向的文件，校验长度和 SHA256 后解压。Swift 用的是 `NSData.decompressed(using: .zlib)`，那是 **raw DEFLATE**（RFC 1951，没有 zlib 头），Rust 端要用 raw inflate。最后核对 `month` 是否一致，原子替换 `%LOCALAPPDATA%\CellGlide\GeoIP\geoip.bin`。
  - 每周最多检查一次，上次检查时间存在同一目录。有本地库时先用本地库，后台检查更新。
  - 请求只带 `User-Agent: CellGlide-Windows/<版本>`（`cg_ipc::user_agent`），不带任何用户信息。
- **站点归并**：`TrafficSite.site`，包括它的二级后缀表。
- **服务目录**：把 `ServiceCatalog.swift` 的数据移植成 Rust 表（id、中文名、英文名、字母、颜色、域名），`splitOnly` 的条目不参与地图匹配。中文界面用中文名，没有中文名的用英文名。图标用彩色圆底加字母，和 Mac 一样不打包品牌标志。
- **分组**：`DestinationGroups.make` 加 `MapPlaces.groups`：先按服务和地区合并，同一地区的未识别地址合成一个「未识别」地点，记下其中最忙的地址和地址数。按流量排序，取前 24 个显示（`MapPlaces.shown`）。
- **速率与标记大小**：`MapActivity`。速率取约 6 秒窗口的差值，第一次刷新没有速率；标记大小按流量取对数归一化（`weighted`）。地点 ID 是 `phone|服务|地区`。

## 8. 页面（WinUI）

### 8.1 列表

原生 XAML，绑定 `MapView`，和其他页面一样只做显示：文字、颜色含义、排序都由 cg-ffi 算好。

### 8.2 地球

用 WinUI 的 `WebView2` 显示一个打包在应用里的本地页面（`Assets/Map/globe.html`、`globe.js`、`globe-map.png`），在 WebGL2 里移植 `Globe.metal` 和 `GlobeRenderer.swift` 的绘制：

- 点阵地球，以及 Mac 的配色、光照、发光、比例 1.1。
- 弧线：高度 0.28、离地 0.02，从出口画到每个正在传数据的地点，颜色是蓝色 `(0.25, 0.55, 1)`。
- 地点标记，以及沿弧线双向流动的点（速度和密度按 `intensity(rate)`）。
- 深色背景 `(0.035, 0.035, 0.045)`，浅色背景 `(0.961, 0.961, 0.969)`，跟随 Windows 的深浅色。
- 帧率：平时 30 帧，拖动时 60 帧。

页面和宿主之间只走 `PostWebMessageAsJson` / `WebMessageReceived`：宿主发数据（出口、地点、高亮、深浅色、是否减少动画），页面发「已就绪」。

安全边界：

- 用 `SetVirtualHostNameToFolderMapping` 把应用目录映射到一个只在本机有效的主机名。
- 拦截一切其他导航和资源请求，关闭开发者工具、右键菜单、缩放、密码和表单自动填充、状态栏。
- 页面里没有第三方代码，也不加载任何远程资源。
- `cobe-LICENSE.txt`（MIT）随 `globe-map.png` 一起打包，并加进「关于」里的第三方许可列表。

省电：

- 页面离开或窗口最小化时，停止渲染并释放 WebView2。
- Windows「显示动画」关闭时（`UISettings.AnimationsEnabled == false`），不画流动的点，只在数据变化时重绘，和 Mac 的 Reduce Motion 一致。

WebView2 的用户数据目录放在 `%LOCALAPPDATA%\CellGlide\WebView2`，关闭 HTTP 缓存。里面只有 WebView2 自己的运行文件，没有任何访问记录，不违反 §2 的反目标。卸载时随 `%LOCALAPPDATA%\CellGlide` 一起删除。

> 已改：普通卸载保留 `%LOCALAPPDATA%\CellGlide`，只有 `-Purge` 才删除，见 §14「卸载时 `%LOCALAPPDATA%\CellGlide` 不一定删除」。

WebView2 运行时不可用时（极少见，Windows 11 自带），地球位置显示一个静态占位，列表照常工作，并提示「地球需要 Microsoft Edge WebView2 运行时」。

## 9. 隐私与对外影响

- 新的网络请求只有 IP 库的两个公开文件，每周最多一次。
- 网站隐私政策要提到 Windows 版也会下载这两个文件。这需要改 CellProxy `Website/build.py`，属于对外发布，发布 1.2 时另行征得用户同意。
- 不改动任何网络设置；network-snapshot 的前后对比结果应与 1.1 相同（§10.4）。

## 10. 测试

### 10.1 单元测试（Rust，Linux 和 Windows 都跑）

- `cg-map`：把 Mac `Tests/SharedMapTests` 和 `TrafficSiteTests` 的用例逐条移植，用 Rust 生成一个小的 `CGIP` 测试文件。下载流程测：长度不符、校验和不符、月份不符时都拒绝，并保留旧库。
- `Names`、`host_peek`：移植 `AddressNamesTests`、`HostPeekTests`。
- 账本：上限和裁剪、会话清零、站点名更新、端口 53 不计数、测速和 IP 库下载的域名不计数。
- 转发器：用现有的 `FakePhone` 测 TCP 双向计数、UDP 计数、首包域名学习，并确认首包原样转发。
- `HttpsProbe`：trace 正文里有 `ip=` 时解析出来；没有、正文过长或格式不对时，检查结果不变。
- IPC：`Destinations` 归入 `needs_full`，只读客户端被拒。
- cg-ffi：`MapView` 的各个状态（§3.2）和中英文案，参照 `views::history` 的写法。

### 10.2 界面

- C# 测试：消息格式、页面切换时 WebView2 被释放。
- 手动检查：深浅色、窄窗口布局、悬停高亮、拖动、关闭动画后的表现。

### 10.3 性能

两道门槛：

- **真机**：在同一台电脑、同一根线、同一部 iPhone 上，先装已发布的 1.1.0 跑三次 USB 测速，取中位数；再装 1.2，分别在地图页开着和关着时各跑三次。1.2 的中位数和 1.1.0 相比，下载和上传都不能慢 3% 以上。测速连接照样走计数的路径（§5.2），所以这能测到计数的开销。不需要另做关闭统计的开关。
- **Rust 基准**：用 `FakePhone` 让 32 个并发连接各自双向传 64 MB，比较计数的复制和 `copy_bidirectional`，吞吐差距在 5% 以内。这道门槛在 CI 之外手动跑，用来尽早发现锁竞争。

### 10.4 设备验收

真机、USB 和无线各一次：

- 打开几个网站和 App，看到对应服务、地区和出口。
- 拔线或断开后，页面回到未连接状态；重连后从零开始。
- 跑一次测速后，地图里没有测速的流量。
- 用 `scripts/network-snapshot.ps1` 对比验收前后的快照，确认没有差异。

## 11. 里程碑

1. **M1 统计**：cg-core 的账本、名字表、首包识别和出口 IP，cg-ipc / cg-service 的请求。CLI 不暴露，靠测试验证。
2. **M2 cg-map**：IP 库、下载、服务目录、分组、速率，全部移植并通过 Mac 的用例。
3. **M3 视图**：cg-ffi 的 `MapView`、订阅和文案。
4. **M4 页面**：WinUI 列表、WebView2 地球、侧栏入口。
5. **M5 验收与发布准备**：性能、设备验收、版本 1.2.0、发布说明草稿。发布需要用户同意。

## 12. 已替用户定下的事（可以推翻）

1. 第一版只做 iPhone 出口，不做没连 iPhone 时显示本机连接。
2. 地球用 WebView2 加 WebGL2 移植 Mac 的着色器，不用 Win2D 或 Direct3D 重写。理由：着色器本来就源自 WebGL 的 COBE，移植最直接，而 WebView2 已经随 Windows App SDK 提供。代价是页面打开时多占约 100 MB 内存，离开页面就释放。
3. 定位放在 GUI 进程，IP 库按用户下载，服务不新增外网请求。
4. 出口 IP 取自已有的完整检查，每 60 秒更新，不像 Mac 那样另发请求。
5. 读取地图需要 Full 权限。
6. 测速和 IP 库下载按固定域名排除，不计入地图。
7. 版本号 1.2.0。
8. 电脑端每次重建会话，地图都从零开始，包括 USB 接管、拔线和唤醒，和 Mac 一致。
9. 性能门槛和 1.1.0 实测对比，不做关闭统计的开关。
10. WebView2 的用户数据目录放在 `%LOCALAPPDATA%\CellGlide\WebView2`。

## 13. 风险

- **首包识别拖慢建连**：识别只看已经读到的第一块数据，不等待；单元测试要确认首包原样立即转发。
- **高速时锁竞争**：§10.3 的性能门槛会暴露这个问题，到时改用分片或线程本地累加。
- **WebGL 移植的外观偏差**：完成标准是忠实移植 `Globe.metal` 和 `GlobeRenderer.swift` 里的数值和算法。再拿用户 2026-12-02 提供的 Mac 深色截图做一次肉眼对照。浅色和静止状态没有参考图，按数值移植即可；如果用户之后提供截图，再对照一次。
- **IP 库格式或下载地址变动**：Mac 和 iPhone 也依赖同一份文件，格式由 `Scripts/build-geoip.py` 固定；版本字段不认识时拒绝加载，并显示失败状态。

## 14. 实现中的变更

与上面初稿不同的地方，已在各节改正或在这里补充：

- **悬停只高亮，点击才转动地球（裁定 R6）。** 鼠标悬停某行时只加粗它的弧线、淡化其他弧线（§3.1 初稿写的是悬停时地球转向该地点）；点击该行（或在行上按 Enter、空格）地球才转向它。这和 Mac 版一致。页面消息 `highlight` 只做强调，不改变朝向。
- **本地已有 IP 库时立即使用，后台检查更新。** 地图直接用本地的 `geoip.bin` 显示，不再先进入「加载」状态；每周最多一次在后台检查 `latest.json`，有新版才下载。只有本地没有库（或库损坏）时才出现「加载」和「失败」状态（§3.2）。更新失败或新库校验不过，旧库保留。
- **卸载时 `%LOCALAPPDATA%\CellGlide` 不一定删除（更正 §8.2）。** §8.2 写的「卸载时随 `%LOCALAPPDATA%\CellGlide` 一起删除」不准确。以 `packaging/windows/uninstall.ps1` 为准：只有加 `-Purge` 才会删除调用者自己的 `%LOCALAPPDATA%\CellGlide`（包括 `GeoIP` 和 `WebView2` 目录）；普通卸载，包括「设置 → 已安装的应用」里的卸载，保留它。
- **深浅色随地址传入（补充 §8.2）。** 页面以 `globe.html?dark=1` 或 `?dark=0` 打开，`Assets/Map/theme.js` 在正文之前据此设好背景，`globe.js` 的第一帧也用它的清屏色，浅色下打开不会先闪一下深色；之后的切换仍走 `theme` 消息。WebView2 另外关掉了 SmartScreen 信誉检查（`IsReputationCheckingRequired = false`），并尽量不写崩溃转储（`--disable-breakpad`）；渲染进程崩溃时自动重开地球，每次打开页面最多一次。
- **基准是 `cg-core` 里的 `#[ignore]` 测试，不是 `benches/`。** `copy_counted` 是 `pub(crate)`，`benches/` 访问不到。运行方式：`cargo test --release -p cg-core -- --ignored relay_throughput --nocapture`。
- 版本号 1.2.0 已落在 `Cargo.toml` 的 `workspace.package`；C# 和打包脚本的版本号都来自它。
- **WebView2 不发后台请求（真机验收发现）。** 2026-12-03 真机验收时，地图页打开约一分钟后，WebView2 运行时的组件更新器连了 `edge.microsoft.com`，违反「只连 geoip.cellglide.com」。启动参数加上 `--disable-component-update --disable-background-networking`（两个开关都在 msedge.dll 的开关表里）；复验时页面开了 1 分 45 秒，没有任何外部连接。
- **健康监测的隧道探测改用 HTTPS（真机验收发现，不属于地图）。** iPhone 开着 Wi‑Fi 和 iCloud 专用代理时，手机替电脑发出的 IPv4 80 端口连接几秒后被断开，443 和 IPv6 正常；原来的探测是明文 `http://captive.apple.com/hotspot-detect.html`，于是界面反复显示「电脑连接卡住 / 手机网络断开」（1.1.0 也一样）。现在探测 `https://captive.apple.com/hotspot-detect.html`，判定仍是 200 且正文前 1024 字节含 `Success`，证书按内置根证书校验，强制登录页拦截时同样判失败。这和 Mac 的明文探测不同，是有意的；Linux 共用 cg-core，一并改了。
