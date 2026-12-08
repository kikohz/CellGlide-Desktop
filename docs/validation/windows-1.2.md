# Windows 1.2 访问地图：验收清单

设计：`docs/specs/2026-12-02-windows-destination-map-design.md` §10.3、§10.4，以及「实现中的变更」一节。计划：`docs/superpowers/plans/2026-12-02-windows-destination-map.md` 任务 10。
真机步骤由用户和主持人做；下面每项做完在「结果」里填日期和数字。

## 1. Rust 基准（设计 §10.3，手动跑，不在 CI 里）

`cargo test --release -p cg-core -- --ignored relay_throughput --nocapture`

`FakePhone` 的 SOCKS 回显，32 个并发连接各自双向传 64 MB（上下各 64 MB），三种复制各跑 3 轮、每轮轮换顺序：`copy_counted`（带会话账本）、`copy_counted`（不带会话）、`copy_bidirectional`。不碰网络。

**「带会话」对「不带会话」是同一个函数、同一个 16 KiB 缓冲，只差计数，所以它单独量出计数的开销**；`copy_bidirectional` 默认缓冲是 8 KiB，对它的比值含缓冲大小的差别，只作设计 §10.3 要求的对照。两个比值都要求不低于 95%。

| 次数（2026-12-03，Windows 11，release） | 带会话 | 不带会话 | `copy_bidirectional` | 只差计数 | 对 `copy_bidirectional` |
|---|---|---|---|---|---|
| 1 | 1826 MiB/s | 1743 MiB/s | 1422 MiB/s | 104.7% | 128.4% |
| 2 | 1736 MiB/s | 1549 MiB/s | 1368 MiB/s | 112.1% | 126.9% |
| 3 | 1733 MiB/s | 1714 MiB/s | 1341 MiB/s | 101.1% | 129.3% |

结果：通过。计数本身没有可测出的开销（比值在 101%～112%，是噪声，不是计数更快）。

## 2. 真机性能（设计 §10.3）

同一台电脑、同一根线、同一部 iPhone。

- [x] 先装已发布的 1.1.0，USB 测速三次，记下载和上传的中位数。
- [x] 装 1.2.0，地图页关着（在别的页面）测三次；再在地图页开着测三次。
- [x] 两种情形的中位数和 1.1.0 相比，下载和上传都不能慢 3% 以上。

iPhone Air，T-Mobile 5G SA，USB，`cellglide speedtest -y`（每次输出首行都是「iPhone」）。1.1.0 在 2026-12-03 测（CI 包的哈希与发布包一致，573030de…）；1.2.0 地图页关着的第 1 次在 2026-12-03 测，其余在 2026-12-07 测（手机端 CellGlide 已是 2.7.0）。两次测速之间隔至少 90 秒，以免 Cloudflare 返回 429。

| | 各次下载 | 各次上传 | 下载中位数（Mbps） | 上传中位数（Mbps） | 相对 1.1.0 |
|---|---|---|---|---|---|
| 1.1.0 | 108.3 / 108.8 / 244.8 | 37.4 / 37.3 / 36.4 | 108.8 | 37.3 | — |
| 1.2.0 地图页关着 | 297.1 / 256.8 / 264.9 | 37.3 / 35.3 / 36.2 | 264.9 | 36.2 | 下载 +143%，上传 −2.9% |
| 1.2.0 地图页开着 | 109.1 / 260.1 / 265.5 | 41.3 / 45.1 / 46.9 | 260.1 | 45.1 | 下载 +139%，上传 +21% |

结果：通过。蜂窝网络本身的波动（同一版本里下载在 108～297 之间）远大于 3%，所以「相对 1.1.0」的差别是网络波动，不是版本差别。同一天连着测的 1.2.0 地图页开着对关着：下载 −1.8%，上传 +25%，看不出地图页有开销。中转本身的开销以第 1 节的基准为准。2026-12-03 15:38、15:40 两次「地图页关着」的结果作废：当时 USB 已断开、电脑进了睡眠，测的是电脑自己的 Wi‑Fi（输出首行是「No iPhone connected」）。

## 3. 设备验收（设计 §10.4）

USB 和无线各做一次，在结果栏分别记。

- [ ] 打开几个网站和 App，地图里出现对应的服务、地区，出口显示 iPhone 的公网出口地区。
- [ ] 拔线或断开后页面回到「未连接」；重连后从零开始。
- [ ] 跑一次测速后，地图里没有测速的流量（`speed.cloudflare.com` 和 `geoip.cellglide.com` 不记账，端口 53 也不记）。
- [ ] 会话重建后（USB 接管无线、拔线回无线、睡眠唤醒）：没有负速率，也没有沿用旧的「自 HH:mm」。
- [x] 用 `scripts/network-snapshot.ps1` 对比验收前后的快照，其他网卡的 DNS、NRPT、跃点、路由、Tcpip 接口键没有差异（地图不改任何网络设置，结果应与 1.1 相同）。结果（USB）：2026-12-03 装 1.2.0 前的快照和 2026-12-07 测速后（已连接、地图页开着）的快照相比，`-Compare` 输出 `identical`。中间重装过一次 1.2.0。

结果（USB）：快照项见上，已通过。另外 4 项在 USB 下没有单独逐条记录；无线一轮里的 USB 接管和拔线，覆盖了其中「会话重建」这一项。

结果（2026-12-07，无线，Wi‑Fi Direct 热点，地图页开着）：

- 用户确认：网站对应的服务、地区和 iPhone 出口都出现了；USB 接管、拔线回到无线、断开再重连三种情况下，都没有负速率，也没有沿用旧的「自 HH:mm」；断开后页面回到「未连接」，重连后从零开始。
- 健康时间线对得上：

  | 时间 | 事件 |
  |---|---|
  | 14:38:21 | 无线会话开始 |
  | 14:39:41 | USB 接管同一会话，约 1 秒 |
  | 14:40:03 | 拔线后回到无线，约 5 秒 |
  | 14:40:34 | 断开 |
  | 14:41:11 | 重连，是新会话 |

  其间没有任何 issue。
- 无线连着、热点开着时做的快照，和 2026-12-03 装 1.2.0 前的快照相比是 `identical`。
- 测速不进地图：14:38 那次被 Cloudflare 限流（429），15:16:59 重测，走 iPhone，下载 316.1、上传 36.2 Mbps。测完用户确认地图里没有 Cloudflare 或测速的条目。USB 下没有单独做这一项。

## 4. 页面和外观

- [ ] 用户 2026-12-02 提供的 Mac 深色截图和 Windows 深色页面做肉眼对照（地球、配色、弧线、标记、出口和列表布局）。
- [ ] 浅色主题：背景是浅色 `(0.961, 0.961, 0.969)`，打开页面时没有一闪而过的深色。
- [ ] 窄窗口（宽度小于 600）：地球在上、列表在下，整页滚动。
- [ ] 拖动：鼠标拖动地球旋转，拖动时帧率升到 60，松开后回到 30。
- [ ] 悬停和点击（裁定 R6）：鼠标悬停某行只高亮它（弧线加粗，其他变淡），地球不转；点击该行地球才转向它；键盘 Enter、空格同点击。
- [ ] 最小化窗口再还原，地球回来并继续画；离开地图页再回来也一样。
- [ ] Windows「显示动画」关闭时，不画流动的点，数据变化时才重绘。
- [ ] WebView2 运行时不可用时（可用模拟方式，不要卸载系统组件），地球位置显示「地球需要 Microsoft Edge WebView2 运行时」，列表照常。
- [ ] 「访问地图」只出现在 Windows 侧栏；Linux 侧栏没有这一项。
- [ ] 只读用户（不是活动会话的用户）打开地图，看到没有权限的提示，没有任何数据。
- [ ] 页面底部有「IP Geolocation by DB-IP」链接，打开 https://db-ip.com。「关于」里的第三方许可含 COBE（MIT）。

结果（2026-12-07，深色和浅色主题都看了）：

- 已通过：Mac 截图对照、浅色主题、窄窗口、拖动、悬停和点击、最小化后还原、DB-IP 链接、「关于」里的 COBE 许可。
- 拖动窗口边缘改变大小时，地球的位置会闪出黑色方块。原因是改画布尺寸会清空不透明的 WebGL 画布，而重画要等到下一帧。已修（d0a9f8d：画布尺寸一变，就在 ResizeObserver 的回调里马上重画），用户复查后不再闪。
- 还没做：「显示动画」关闭、WebView2 运行时不可用、Linux 侧栏、只读用户。

## 5. 位置数据（GeoIP）

- [ ] 第一次打开地图（本地没有库）：先请求 `https://geoip.cellglide.com/latest.json`，再下载其中的数据库文件，存到 `%LOCALAPPDATA%\CellGlide\GeoIP\geoip.bin`；加载状态有进度条，完成后显示地图。
- [ ] 本地已有库：打开地图立即使用，不进入加载状态；后台每周最多检查一次更新。
- [ ] 下载失败（断网）且没有旧库：显示失败和「重试」；有旧库时继续用旧库。
- [ ] 本地库损坏时回到正确的状态，不删除能用的旧库。

结果（2026-12-07）：

- 第 1 项：2026-12-03 第一次打开时已做，用户看到了加载进度条。
- 第 2 项：`geoip.bin` 和 `checked` 都还是 2026-12-03 14:42 写的；之后四天里多次打开地图，没有重新下载，也没有再检查更新。15:01 到约 15:20 地图页开着，连 `geoip.cellglide.com` 都没有连。
- 第 3、4 项：真机上不做。让下载失败要改 hosts 或加防火墙规则，这属于系统网络设置，AGENTS.md 不允许。这两项由测试覆盖，当天跑过，cg-map 124 个、cg-ffi 49 个，全部通过：
  - `download_flow_fails_without_a_database_when_the_file_is_bad`
  - `download_flow_keeps_the_old_database_when_the_file_is_bad`
  - `load_is_none_for_a_missing_or_corrupt_file`
  - `install_replaces_atomically`
  - `check_waits_a_week`

## 6. 卸载

以 `packaging/windows/uninstall.ps1` 为准，和设计 §8.2 初稿的说法有出入（已记入设计「实现中的变更」）：

- [ ] 普通卸载（包括「设置 → 已安装的应用」）保留 `%LOCALAPPDATA%\CellGlide`，包括 `GeoIP` 和 `WebView2` 目录。
- [ ] 加 `-Purge` 才会删除调用者自己的 `%LOCALAPPDATA%\CellGlide`，包括 `GeoIP` 和 `WebView2` 目录。

结果（2026-12-07，在管理员窗口里做）：

- 「已安装的应用」的卸载命令是 `powershell.exe -NoProfile -ExecutionPolicy Bypass -File "C:\Program Files\CellGlide\uninstall.ps1"`，没有 `-Purge`。
- 普通卸载：
  - 删除程序目录、服务、开始菜单快捷方式、「已安装的应用」里的条目和无线配对。
  - 保留 `%LOCALAPPDATA%\CellGlide`（含 `GeoIP`、`WebView2`）和 `C:\ProgramData\CellGlide`（健康记录、日志、设置）。
  - 卸载后的快照和 2026-12-03 装 1.2.0 前的相比是 `identical`；cellglide0 的 Tcpip 接口键（`{E490EEF2-…}`）已不在。
- `-Purge`（先备份，测完恢复了日志和设置）：
  - 删除 `C:\ProgramData\CellGlide`，以及 cellglide0 的 Tcpip、Tcpip6 接口键。
  - `%LOCALAPPDATA%\CellGlide` 按设计不删，并用中英文提示要在普通窗口里删。
  - 在普通窗口里跑 `-Purge` 删除 `%LOCALAPPDATA%\CellGlide` 这一半，这次没在真机上做；由 `packaging/windows/tests/Uninstall.Tests.ps1` 和 `install-roundtrip.ps1` 覆盖。

## 7. 隐私

- [ ] 账本、名字表、出口 IP 只在内存里：日志（含 debug 和 trace）、健康时间线、诊断包、磁盘上都找不到目标地址或主机名。
- [ ] 新的网络请求只有 IP 库的两个公开文件。
- [ ] 抓包（例如 `pktmon` 或 Wireshark）期间打开地图页并停留一分钟、切换一次深浅色：除 `geoip.cellglide.com` 外，地图页（包括 WebView2 的 SmartScreen、崩溃上报等）没有连接任何其他主机。

结果（2026-12-03，部分完成）：

- 日志、健康时间线、应用数据、WebView2 目录，以及新生成的诊断包里，都没有目标主机名或公网 IP。只有 11 月无线接入点日志里的 192.168.137.x，这是预期的。
- 地图页第一次打开时下载了 `geoip.bin`（6,668,105 字节）。其间应用只连了 `geoip.cellglide.com`（172.67.151.235:443）。
- 发现 WebView2 的组件更新器会在启动约 60 秒后连 `edge.microsoft.com`，已修（7f51c47：加 `--disable-component-update --disable-background-networking`）。复查时每 500 ms 记一次 CellGlide.exe 及其子进程的 TCP 连接和 UDP 端点：地图页开着 26 分钟，没有任何对外连接。
- 用的是按进程记连接的方法，不是 `pktmon` 抓包；切换深浅色还没做。
- 2026-12-07 用含 d0a9f8d 的版本复查，同样按进程记连接（无线连着，地图页从 15:01 开到约 15:20 卸载关掉应用为止，期间测速一次）：CellGlide.exe 和它的 WebView2 子进程没有任何 TCP 连接，也没有 UDP 端点。`pktmon` 没用：它分不出是哪个进程，还会抓到用户自己的流量。

## 测试中的发现

- **iCloud 专用代理和 80 端口**（2026-12-03，手机端 2.6.1）：iPhone 的 Wi‑Fi 和专用代理都开着时，手机替电脑发起的 IPv4 80 端口连接都会在约 4 秒后被断开；443 和 IPv6 不受影响。原来健康检查的隧道探测走 `http://captive.apple.com`，所以界面会反复显示「Computer connection stuck」和「Phone network down」。1.1.0 也一样。
  - 处理：电脑端的探测改成 HTTPS（39ec5d2），手机端不改。
  - 2026-12-07 复查，手机端 2.7.0，iPhone 的 Wi‑Fi 和专用代理都开着（用户确认）：
    - 问题不再出现：14:18～14:21 每 15 秒用 IPv4 访问一轮 `http://captive.apple.com`、`http://example.com`、`https://captive.apple.com`，36 次全部 200。
    - 14:05 以来，健康时间线里没有 computerRelay 问题，隧道探测始终是 ok。
    - 只有 14:10:54 出现一次 8 秒的 phoneUnstable，当时 phoneExit 失败、隧道 ok，正赶上开始测速。
    - 14:18:01 手机会话结束，2 秒后重建，与用户在手机上查看设置的时间吻合。
- **会话 0**：自动化用的 shell 在会话 0，启动不了 WinUI 界面（1.1.0 也一样，是环境限制）。界面各项都要用户在桌面上看。

## 8. 发布前

- [x] 发布说明（`docs/release/windows-1.2.0-notes.md`）定稿，放进 CellProxy `Website/changelog.json`（用户 2026-12-07 同意发布）。
- [x] 网站隐私政策「访问地图」一节加了一句 Windows 版：目标地址和流量只在电脑内存里，断开后清空；位置库从 geoip.cellglide.com 下载；出口取自已有的 Cloudflare 连接检查，不另发请求（三种语言）。

## 发布（2026-12-07）

- **发布构建**：workflow_dispatch，运行 47996496634（https://github.com/kikohz/CellGlide-Desktop/actions/runs/47996496634），**提交 C** `fb41852ee8e426119fddf32759985abd956e3efb`，7 个任务全部通过。标签 `windows-1.2.0` 指向提交 C。
- **两个 zip 的 SHA-256**：
  - x64 `884d06bcaeb60b07d8857a227883d31213f0ed54046f86d5a37424bdeab9f548`（41293160 字节）
  - arm64 `3cb831192b21f124c22a17b9a336cd133546db300c0d5dca25c60cf68ec05bc0`（39858304 字节，测试版）
  - `SHA256SUMS` `e7e76d4fba337d9d970411935558772180f1ff947a4a8027e0f2f47d84db2675`
  - `install.ps1` `9141e6791f0772d49591bb24a1de30147806056e0e19e5af53a112157e2e418f`，`uninstall.ps1` `2052f07ae58961d182614085013521a1db1efb0587a1f237f574591689752648`（与 1.1.0 相同）
- **冒烟**：CI 的 x64 zip 用 `install.ps1 -ZipPath ... -Unattended` 装在本机，`cellglide --version` 为 1.2.0，服务正常。没有接 iPhone 再测（无线配对在卸载验收时已被移除）。
- **上传**：`publish-windows.ps1 -Dist dist\windows\1.2.0-ci -Commit <C> -Upload`（便携 Node v22.23.4），先空跑，再上传六个对象，HEAD 全部 200、大小一致；下载回来的 x64 zip、`SHA256SUMS`、`latest.json`、两个脚本与本地逐字节相同；`published.sha256` 增加三行。
- **官网**：CellProxy `42315d6`（`changelog.json` 加 Windows 1.2.0 三种语言，`release-windows.json` 取自 CI 数据，隐私政策见第 8 节），直接推送到 `main`（基于 `661d830`）。本机构建方式同 1.1.0（LF 工作区、ffprobe 包装脚本）；`check.py` 21 项和 `--windows-release` 全部 PASS，`npm test` 通过。部署前和线上逐页比对：除 Cloudflare 自己插入的统计脚本外，只有三种语言的首页（版本号）、下载页（链接、大小、SHA-256、zip 安装命令）、更新日志页（新增 1.2.0）和隐私政策页不同，其余与线上相同，说明 CellProxy main 上没有未部署的网站改动。部署为 cellglide-site 版本 `e7865c2d-6a99-4a04-b067-3b7af6feadcf`，部署后再比对，30 个页面与构建结果相同；两个 zip 直链 200。
- 没有做：微软误报申诉、线上一行命令安装的冒烟、ARM64 真机。
