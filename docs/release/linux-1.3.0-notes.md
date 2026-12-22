# CellGlide for Linux 1.3.0 发布说明

发布时把下面三种语言的条目放进 CellProxy `Website/changelog.json` 的一条新记录：`"platform": "linux"`、`"version": "1.3.0"`、`"date"` 为发布当天。

Linux 从 1.0.0 直接到 1.3.0：版本号与 Windows 共用一个工作区版本，中间的 1.1、1.2 只发布了 Windows。

**官网隐私政策必须在 1.3.0 发布前或同时上线**，三种语言都改：
- 「版本更新与评分」：删掉「Linux 客户端不自己检查更新，通过 apt 或 dnf 更新。」，把前面 Windows 那一段的主语改为「Windows 和 Linux 客户端」（请求、频率、开关和 Windows 相同：每天一次，发往 pkg.cellglide.com，只带 User-Agent 里的 App 版本）。
- 「你的选择」：「自动检查更新」不再只属于 Windows 客户端。
- 核对「Windows 和 Linux 客户端」一节：访问地图从 geoip.cellglide.com 下载 IP 位置数据库（每周最多检查一次），这一版起 Linux 也有；目标地址只在本机内存里查位置，不写入文件。

核对（2026-12-21）：
- 界面里的名称：中文「访问地图」「自动检查更新」「忽略此版本」，英文「Destination map」「Check for updates automatically」「Skip This Version」（`crates/cg-i18n/locales/*.yml`）。应用没有西班牙语界面，西语条目附了英文名。
- 1.0.0 没有更新检查，所以这一版仍需用户自己用 apt / dnf 升级。
- 没装思源黑体的系统升级时会一并安装它（Ubuntu 26.04 上下载约 61 MB）；它是「推荐」而不是必需，不装也能用。
- 升级不会重启正在运行的界面，所以条目里请用户退出后重新打开。

## zh

- 新增访问地图：在地球上查看电脑经手机访问的服务器大致在哪些地区，以及各个服务的实时网速和用量；位置在电脑本地查询，不会发到任何地方
- 新增新版本提醒：有新版本时，概览页和托盘面板会提醒你，并给出适合你系统的升级命令，不会自动下载或安装。应用每天向 pkg.cellglide.com 查询一次最新版本号，只带 App 版本；可以在设置里关闭「自动检查更新」
- 界面统一使用思源黑体，中文、英文和粗体不再混用不同字体
- 检查里会指出 iPhone 被桌面的照片导入占用的情况，并给出修复命令
- 测速的上传速度更准确，不再出现 0
- 修复 iPhone 连着 Wi‑Fi 并开启 iCloud 专用代理时，误报「电脑连接卡住」或「手机网络中断」的问题
- 发给 iPhone 的电池信息补上了充电功率、电压和电流
- 不改变电脑其他网卡的设置
- 升级后请退出 CellGlide 再重新打开

## en

- New destination map: see on a globe roughly where the servers your computer reaches through the phone are, with each service's live speed and usage. Locations are looked up on your computer and sent nowhere
- New version reminder: when a new version is out, the Overview page and the tray panel let you know and give the upgrade command for your system. Nothing is downloaded or installed automatically. Once a day the app asks pkg.cellglide.com for the latest version number, sending only the app version; you can turn off Check for updates automatically in Settings
- The app now uses one typeface, Noto Sans CJK, for Chinese, Latin and bold text
- The checks now tell you when the desktop's photo import is holding the iPhone, and how to fix it
- Upload speed is measured more accurately and no longer shows 0
- Fixed false “computer connection stuck” and “phone network down” reports when the iPhone is on Wi‑Fi with iCloud Private Relay on
- The battery details sent to the iPhone now include charging power, voltage and current
- It does not change the settings of your other network adapters
- After upgrading, quit CellGlide and open it again

## es

- Nuevo mapa de destinos (Destination map): mira en un globo dónde están, aproximadamente, los servidores a los que llega tu ordenador a través del teléfono, con la velocidad y el consumo de cada servicio en tiempo real. Las ubicaciones se consultan en tu ordenador y no se envían a ningún sitio
- Aviso de nueva versión: cuando sale una versión nueva, la página Resumen y el panel de la bandeja te avisan y te dan el comando de actualización para tu sistema. No se descarga ni se instala nada automáticamente. Una vez al día la app consulta a pkg.cellglide.com el número de la última versión, enviando solo la versión de la app; puedes desactivar «Buscar actualizaciones automáticamente» (Check for updates automatically) en Ajustes
- La app usa ahora una sola tipografía, Noto Sans CJK, para el texto en chino, en alfabeto latino y en negrita
- Las comprobaciones indican ahora si la importación de fotos del escritorio tiene ocupado el iPhone y cómo solucionarlo
- La velocidad de subida se mide con más precisión y ya no aparece como 0
- Corregidos los avisos falsos de conexión bloqueada o de red del teléfono caída cuando el iPhone está en Wi‑Fi con Relay privado de iCloud activado
- Los datos de batería que se envían al iPhone incluyen ahora la potencia, el voltaje y la corriente de carga
- No cambia los ajustes de tus otros adaptadores de red
- Después de actualizar, sal de CellGlide y vuelve a abrirlo
