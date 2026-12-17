# CellGlide for Windows 1.3.0 发布说明

发布时把下面三种语言的条目放进 CellProxy `Website/changelog.json` 的一条新记录：`"platform": "windows"`、`"version": "1.3.0"`、`"date"` 为发布当天。

网站隐私政策要在 1.3.0 发布前或同时上线（CellProxy `c2e38c2`，Windows 和 Linux 客户端一节，以及更新检查），因为自动检查更新默认开启。验收见 `docs/validation/windows-1.3.md`。

核对（2026-12-17）：
- 界面里的名称：中文「自动检查更新」「检查更新」「忽略此版本」，英文「Check for updates automatically」「Check for Updates」「Skip This Version」（`crates/cg-i18n/locales/*.yml` 的 `update.*`、`settings.check_updates`）。应用没有西班牙语界面，西语条目附了英文名。
- 二维码说明：中文「用 iPhone 相机扫码加入」，英文「Scan with the iPhone's Camera to join」（`wireless.*.scan`）。
- 1.2.0 及更早的版本没有更新检查，所以这一版仍需用户自己重新运行安装命令升级；从 1.3.0 起，之后的版本会在应用里提醒。

## zh

- 新版本提醒：有新版本时，托盘面板和概览页会提醒你，「关于」里也会显示；点开后可以复制安装命令，或打开更新日志和下载页。不会自动下载或安装
- 应用每天向 pkg.cellglide.com 查询一次最新版本号，只带 App 版本，不发送其他信息；可以在设置里关闭「自动检查更新」，在「关于」里点「检查更新」随时手动查询
- 不想更新某个版本，可以关掉概览页的提醒（或在对话框里点「忽略此版本」），之后只在「关于」里显示，直到出现更新的版本
- 无线连接的步骤里显示 Wi‑Fi 二维码，用 iPhone 相机扫码就能加入电脑的临时网络，不用手动输入密码
- 电脑发给 iPhone 的电池信息补上了充电功率、电压和电流等数据，与 Mac 版一致
- 不改变电脑的网络设置
- ARM64 版仍是测试版

## en

- New version reminder: when a new version is out, the tray panel and the Overview page let you know, and About shows it too. Open it to copy the install command or to open the release notes and the download page. Nothing is downloaded or installed automatically
- Once a day the app asks pkg.cellglide.com for the latest version number, sending only the app version. You can turn off Check for updates automatically in Settings, and use Check for Updates in About any time
- To pass on a version, close the reminder on the Overview page (or choose Skip This Version in the dialog); it then shows only in About until a newer version comes out
- The wireless steps show a Wi‑Fi QR code: scan it with the iPhone's Camera to join the computer's temporary network without typing the password
- The battery details the computer sends to the iPhone now include charging power, voltage and current, as on the Mac
- It does not change the computer's network settings
- The ARM64 version is still a test build

## es

- Aviso de nueva versión: cuando sale una versión nueva, el panel de la bandeja y la página Resumen te avisan, y también aparece en Acerca de. Ábrelo para copiar el comando de instalación o abrir las notas de la versión y la página de descarga. No se descarga ni se instala nada automáticamente
- Una vez al día la app consulta a pkg.cellglide.com el número de la última versión, enviando solo la versión de la app. Puedes desactivar «Buscar actualizaciones automáticamente» (Check for updates automatically) en Ajustes y usar «Buscar actualizaciones» (Check for Updates) en Acerca de cuando quieras
- Para saltarte una versión, cierra el aviso de la página Resumen (o elige «Omitir esta versión», Skip This Version, en el diálogo); después solo aparece en Acerca de hasta que salga una versión más nueva
- Los pasos de la conexión inalámbrica muestran un código QR de Wi‑Fi: escanéalo con la Cámara del iPhone para unirte a la red temporal del ordenador sin escribir la contraseña
- Los datos de batería que el ordenador envía al iPhone incluyen ahora la potencia, el voltaje y la corriente de carga, como en el Mac
- No cambia los ajustes de red del ordenador
- La versión ARM64 sigue siendo una versión de prueba
