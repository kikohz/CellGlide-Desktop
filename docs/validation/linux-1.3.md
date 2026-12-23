# Linux 1.3.0：发布准备与验收清单

上一版是 1.0.0（2026-10-21，`dd6b90d`）。发布说明：`docs/release/linux-1.3.0-notes.md`。

## 1. 自动化测试（2026-12-21）

- [x] `cargo test --workspace --locked`：1451 通过，0 失败，18 个忽略；`cargo clippy ... -D warnings` 和 `cargo fmt` 通过（`40299e4` 的代码）。
- [x] CI：访问地图的提交 `3aa7893` 全部任务通过（含 Windows），运行 50879810966。
- [x] CI：`1f73062`（运行 50982315967）四个 Windows 任务编译失败，Linux 任务通过。原因：`e227985` 在两个平台共用的 doctor 里调用了只在 Linux 编译的 `resume_check`。`fd0390f` 修复；本机按 `x86_64-pc-windows-gnu` 对整个工作区跑 clippy 通过（没有运行 Windows 测试）。
- [ ] CI：`fd0390f` 及之后的提交全部任务通过。

## 2. 安装包（x86_64，本机 Docker 的 Ubuntu 22.04 构建容器，提交 `fd0390f`）

- `cellglide_1.3.0-1_amd64.deb` `548b270d0a9182eae3a3d10142156a9ecc8c6a6935f0fa12074faa6fc2afff02`
- `cellglide-1.3.0-1.x86_64.rpm`（未签名）`42cc1dc092189d0c1aebf593b191fc8ffbfc9266bf46ac94f8c417f5894b60cb`

- [x] `scripts/check-package-conffiles.sh` 通过（只有 x86_64，跨架构比对要等 arm64）。
- [x] 首次试打的 deb 与线上 1.0.0 的文件清单、权限相同。依赖只多了推荐的 `fonts-noto-cjk`。
- [x] rpm 推荐的 `font(notosanscjksc)` 在 Fedora 42 上由 `google-noto-sans-cjk-fonts` 和 `google-noto-sans-cjk-vf-fonts` 提供。
- [ ] arm64 的 deb 和 rpm 没有构建。

## 3. 安装、升级、卸载（x86_64，Lima 虚拟机，每次全新，测完即删）

测的是 `40299e4` 打的包；`fd0390f` 重打的 deb 与它相比只有 `cellglide-service` 这个文件不同，没有重测。

`scripts/test-install-vm.sh`。「升级」是装线上的 1.0.0，再升级到 1.3.0：服务仍启用并运行、设置保留；停用的服务升级后仍停用。两种情形最后都卸载，并比对 DNS、路由和 NetworkManager 前后一致。

| 系统 | 从 1.0.0 升级 | 全新安装 1.3.0 |
| --- | --- | --- |
| Ubuntu 22.04 | 通过 | 未测 |
| Ubuntu 24.04 | 通过 | 未测 |
| Ubuntu 26.04 | 通过 | 通过 |
| Debian 12 | 通过 | 未测 |
| Debian 13 | 通过 | 未测 |
| Fedora 42 | 通过 | 未测 |
| Fedora 44 | 通过 | 通过 |
| Fedora 45 | 通过 | 未测 |

安装用的是本地包文件，不是经过 apt / dnf 软件源。虚拟机里没有 iPhone，也没有桌面。

## 4. 功能

- [x] 更新提醒（Xvfb，本地假服务器给出 9.9.0，开发版）：60 秒后自动检查、User-Agent `CellGlide-Linux/1.3.0`、概览提示条、关于页、对话框、忽略此版本、检查失败后保留已知版本、关闭开关后不再提醒。
- [x] 打包出的界面程序能启动，概览、地图、关于三页正常（Xvfb，首次试打的包）。
- [ ] 托盘面板里的更新提醒：只有单元测试，没有在桌面上看过。
- [ ] iPhone 被桌面照片导入占用时 doctor 的提示：没有在真实占用时看过。
- [ ] 用正式包在真实桌面上连接 iPhone。

## 测试中的发现

- **英文弯引号过宽**：改用 Noto Sans CJK SC 后，英文里的 ’ 按中文字宽显示（`Couldn’ t`）。英文文案统一改为直引号，并加了测试（`40299e4`）。Windows 的英文文案随之改变。
- **网络快照误报**：路由器通告学到的 IPv6 路由带倒计时，比对时被当成变化。`network-snapshot.sh` 现在去掉有效期（`40299e4`）。
- **Fedora 44 的检查 a 失败，是测试脚本的问题**：线上的 1.0.0 也同样失败。`systemd-run --pipe` 把 SSH 会话的 stdin 管道经 D-Bus 传出去，SELinux 不许 dbus-broker 读它。改为从 `/dev/null` 读之后，Fedora 42、44 和 Ubuntu 22.04 重跑通过；其余系统是用改之前的脚本通过的。

## 5. 发布前

- [ ] 推送 `linux`，CI 全部通过。
- [ ] 构建 arm64（ARM VPS），把 `dist/1.3.0/` 的两种架构放到 Mac 上。程序代码要与 `fd0390f` 相同。
- [ ] Mac 上 `dist/` 里有以前三个版本的包，`signed.noindex/` 里有它们已签名的 rpm。
- [ ] Mac 上跑 `scripts/test-publish-local.sh`（一次性密钥的演练；这次改了发布脚本，还没有完整跑过）。
- [ ] 官网隐私政策先上线，见发布说明开头。

## 6. 发布

- [ ] `scripts/sign-and-publish.sh --dry-run`，再正式上传；提交 `published-versions` 和 `published.sha256`。
- [ ] 线上 `https://pkg.cellglide.com/linux/latest.json` 为 1.3.0（发布前是 404）。
- [ ] 从线上软件源把 1.0.0 升级到 1.3.0（apt 和 dnf 各一次）。
- [ ] 官网更新日志和 `release-linux.json`；`linux` 合并到 `main`（README 里的 rpm 链接要等上传后才有效）。
