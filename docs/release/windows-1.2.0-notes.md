# CellGlide for Windows 1.2.0 发布说明

发布时把下面三种语言的条目放进 CellProxy `Website/changelog.json` 的一条新记录：`"platform": "windows"`、`"version": "1.2.0"`、`"date"` 为发布当天。发布前先看 `docs/validation/windows-1.2.md` 的验收清单，网站隐私政策也要同步提到 IP 库的下载（见该清单第 8 节）。

核对（2026-12-07）：
- 「约 2 MB」：`latest.json` 约 0.1 KB，`geoip-202612.bin.z` 1,834,984 字节。
- 界面里的名称：中文「访问地图」，英文「Destination map」。应用没有西班牙语界面，西语条目里附了英文名。
- 「电脑连接卡住」：问题原因 computerRelay 在界面上的中英文名称，分别是「电脑连接卡住」「Computer connection stuck」。

## zh

- 新增「访问地图」：连着 iPhone 时，在地球上看到电脑经 iPhone 访问的网站和 App，按服务和地区合并，正在传数据的地点有流动的弧线，并显示 iPhone 的出口地区
- 第一次打开访问地图时，会从 geoip.cellglide.com 下载位置数据（两个公开文件，约 2 MB），之后每周最多检查一次更新；已有数据时直接使用，在后台检查更新
- 位置数据来自 DB-IP（IP Geolocation by DB-IP，CC BY 4.0）
- 访问记录只保存在这台电脑的内存里，不写入磁盘、日志或诊断包；断开连接后清空
- 测速和位置数据下载的流量不计入地图
- 需要管理员，或当前正在使用这台电脑的用户才能查看
- 地球需要 Microsoft Edge WebView2 运行时（Windows 11 自带）；没有时列表照常显示
- 不改变电脑的网络设置
- 改进：连接检查改用 HTTPS。iPhone 开着 Wi‑Fi 和 iCloud 专用代理时，不再误报「电脑连接卡住」
- ARM64 版仍是测试版

## en

- New Destination map: while connected to your iPhone, see on a globe the sites and apps your computer reaches through it, grouped by service and region, with flowing arcs for places that are transferring data, and the region of your iPhone's exit
- The first time you open the Destination map, it downloads location data from geoip.cellglide.com (two public files, about 2 MB); after that it checks for an update at most once a week. With data already on the computer, it uses it right away and checks for an update in the background
- Location data is by DB-IP (IP Geolocation by DB-IP, CC BY 4.0)
- The traffic record stays in this computer's memory only: it is never written to disk, logs or diagnostic bundles, and it is cleared when you disconnect
- Speed tests and the location data download are not counted in the map
- Viewing it needs an administrator, or the user currently using this computer
- The globe needs the Microsoft Edge WebView2 Runtime (included in Windows 11); without it, the list still shows
- It does not change the computer's network settings
- Improved: the connection check now uses HTTPS, so it no longer wrongly reports "Computer connection stuck" when the iPhone has Wi‑Fi and iCloud Private Relay on
- The ARM64 version is still a test build

## es

- Novedad, Mapa de destinos (Destination map): con el iPhone conectado, verás en un globo los sitios y apps a los que accede el ordenador a través de él, agrupados por servicio y región, con arcos animados en los lugares que están transfiriendo datos, y la región de salida del iPhone
- La primera vez que abres el Mapa de destinos, descarga datos de ubicación de geoip.cellglide.com (dos archivos públicos, unos 2 MB); después comprueba si hay una actualización como máximo una vez por semana. Si ya hay datos en el ordenador, los usa al instante y busca actualizaciones en segundo plano
- Los datos de ubicación son de DB-IP (IP Geolocation by DB-IP, CC BY 4.0)
- El registro de tráfico solo se guarda en la memoria de este ordenador: no se escribe en el disco, los registros ni los informes de diagnóstico, y se borra al desconectar
- Las pruebas de velocidad y la descarga de datos de ubicación no cuentan en el mapa
- Para verlo hace falta ser administrador o el usuario que está usando el ordenador en ese momento
- El globo necesita Microsoft Edge WebView2 Runtime (incluido en Windows 11); sin él, la lista se sigue mostrando
- No cambia los ajustes de red del ordenador
- Mejora: la comprobación de conexión usa ahora HTTPS, así que ya no avisa por error de «Computer connection stuck» cuando el iPhone tiene activados el Wi‑Fi y la Retransmisión privada de iCloud
- La versión ARM64 sigue siendo una versión de prueba
