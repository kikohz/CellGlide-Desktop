//! The update reminder: the banner on the overview, the tray line, the About line and the
//! dialog with the install command. Which of them show depends on the phase, on whether the
//! release is newer than this build, on "skip this version" and on the automatic-check switch.
//! Shared by both apps; only the dialog's way to upgrade ([`Installer`]) differs.

use super::{Latest, is_newer};
use cg_i18n::{Lang, current, tr};
use serde::{Deserialize, Serialize};

/// What the check has found so far.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    /// Nothing known yet (no check has finished).
    #[default]
    Unknown,
    Checking,
    Current,
    Available,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UpdateView {
    pub phase: UpdatePhase,
    /// The newest release, as the manifest writes it (no test-build mark); sent back to skip it.
    pub version: Option<String>,
    /// The overview banner's text; `None` when it shouldn't show.
    pub banner: Option<String>,
    /// The tray's menu line; `None` when it shouldn't show.
    pub tray: Option<String>,
    /// The About page's line.
    pub about: String,
    /// The About page's check button.
    pub check_label: String,
    /// The banner's button.
    pub view_label: String,
    pub dialog: Option<UpdateDialogView>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct UpdateDialogView {
    pub title: String,
    pub body: String,
    pub note: String,
    /// The line that upgrades: PowerShell on Windows, a terminal on Linux.
    pub command: String,
    pub copy: String,
    pub changelog_label: String,
    pub changelog_url: String,
    pub download_label: String,
    pub download_url: String,
    pub close: String,
    pub skip: String,
}

/// How this computer upgrades CellGlide, which decides the dialog's words, command and links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installer {
    /// Windows: the install script again.
    PowerShell,
    /// Debian / Ubuntu with CellGlide's repository set up.
    Apt,
    /// Debian / Ubuntu without it (the deb was installed by hand): the one-step setup, which
    /// adds the repository and installs the newest version.
    AptSetup,
    /// Fedora; the package carries its repository.
    Dnf,
}

impl Installer {
    /// The way this Linux computer upgrades, from the files under `root` (`/`).
    pub fn detect(root: &std::path::Path) -> Installer {
        let has = |path: &str| root.join(path).exists();
        if has("etc/apt/sources.list.d/cellglide.sources") {
            Installer::Apt
        } else if has("usr/bin/apt-get") {
            Installer::AptSetup
        } else {
            Installer::Dnf
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            Installer::PowerShell => "irm https://pkg.cellglide.com/install.ps1 | iex",
            Installer::Apt => "sudo apt update && sudo apt install cellglide",
            Installer::AptSetup => "curl -fsSL https://pkg.cellglide.com/setup-apt.sh | sudo sh",
            Installer::Dnf => "sudo dnf upgrade --refresh cellglide",
        }
    }
}

/// The view, in the current language. An `Available` release that isn't newer than `installed`
/// counts as current. While a check is out or after one failed, a release already known still
/// shows, About line included; without one, the About line says checking or failed. A skipped
/// version leaves the banner and the tray but stays on the About page; with `auto` off the
/// banner and the tray never show.
pub fn update(
    phase: UpdatePhase,
    latest: Option<&Latest>,
    installed: &str,
    skipped: Option<&str>,
    auto: bool,
    installer: Installer,
) -> UpdateView {
    // A check by hand that is still out or failed keeps a release already known (Review Focus 3).
    let newer = match (phase, latest) {
        (UpdatePhase::Available | UpdatePhase::Checking | UpdatePhase::Failed, Some(latest))
            if is_newer(&latest.version, installed) =>
        {
            Some(latest)
        }
        _ => None,
    };
    let phase = match (phase, newer) {
        (UpdatePhase::Available, None) => UpdatePhase::Current,
        (phase, _) => phase,
    };
    let marked = newer.map(|latest| {
        if latest.test_build {
            tr("update.test_build", &[("version", &latest.version)])
        } else {
            latest.version.clone()
        }
    });
    let nag = auto && newer.is_some_and(|latest| skipped != Some(latest.version.as_str()));
    let line = |key: &str| marked.as_deref().map(|v| tr(key, &[("v", v)]));
    // A known newer release names itself (the line is its link), even while a check by hand is
    // out or after it failed; only without one does the line say checking or failed.
    let about = match (phase, line("update.about_available")) {
        (_, Some(text)) => text,
        (UpdatePhase::Current, _) => tr("update.about_current", &[]),
        (UpdatePhase::Failed, _) => tr("update.about_failed", &[]),
        (UpdatePhase::Checking, _) => tr("update.about_checking", &[]),
        _ => String::new(),
    };
    UpdateView {
        phase,
        version: newer.map(|latest| latest.version.clone()),
        banner: line("update.banner").filter(|_| nag),
        tray: line("update.tray").filter(|_| nag),
        about,
        check_label: tr("update.check", &[]),
        view_label: tr("update.view", &[]),
        dialog: marked.as_deref().map(|v| dialog(v, installed, installer)),
    }
}

fn dialog(marked: &str, installed: &str, installer: Installer) -> UpdateDialogView {
    let site = match current() {
        Lang::ZhCn => "https://cellglide.com/zh",
        Lang::En => "https://cellglide.com",
    };
    let (body, note, section) = match installer {
        Installer::PowerShell => ("update.dialog_body", "update.dialog_note", "windows"),
        Installer::Apt | Installer::AptSetup | Installer::Dnf => (
            "update.dialog_body_linux",
            "update.dialog_note_linux",
            "linux",
        ),
    };
    UpdateDialogView {
        title: tr("update.dialog_title", &[("v", marked)]),
        body: tr(body, &[("installed", installed)]),
        note: tr(note, &[]),
        command: installer.command().into(),
        copy: tr("update.copy", &[]),
        changelog_label: tr("update.changelog", &[]),
        changelog_url: format!("{site}/changelog/#{section}"),
        download_label: tr("update.download", &[]),
        download_url: format!("{site}/download/#{section}"),
        close: tr("update.close", &[]),
        skip: tr("update.skip", &[]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests below are about Windows unless they say otherwise.
    fn update(
        phase: UpdatePhase,
        latest: Option<&Latest>,
        installed: &str,
        skipped: Option<&str>,
        auto: bool,
    ) -> UpdateView {
        super::update(
            phase,
            latest,
            installed,
            skipped,
            auto,
            Installer::PowerShell,
        )
    }

    fn lang(lang: Lang) -> std::sync::MutexGuard<'static, ()> {
        let guard = cg_i18n::lock_for_tests();
        cg_i18n::set(lang);
        guard
    }

    fn latest(version: &str, test_build: bool) -> Latest {
        Latest {
            version: version.into(),
            test_build,
        }
    }

    fn available(skipped: Option<&str>, auto: bool, test_build: bool) -> UpdateView {
        update(
            UpdatePhase::Available,
            Some(&latest("1.3.0", test_build)),
            "1.2.0",
            skipped,
            auto,
        )
    }

    #[test]
    fn available_shows_everywhere_when_auto() {
        let _guard = lang(Lang::En);
        let view = available(None, true, false);
        assert_eq!(view.phase, UpdatePhase::Available);
        assert_eq!(view.version.as_deref(), Some("1.3.0"));
        assert_eq!(view.banner.as_deref(), Some("CellGlide 1.3.0 is available"));
        assert_eq!(view.tray.as_deref(), Some("New version 1.3.0"));
        assert_eq!(view.about, "New version 1.3.0");
        assert_eq!(view.check_label, "Check for Updates");
        assert_eq!(view.view_label, "View");
        let dialog = view.dialog.expect("a dialog");
        assert_eq!(dialog.title, "New version: CellGlide 1.3.0");
        assert!(dialog.body.starts_with("You have 1.2.0."));
        assert_eq!(
            dialog.command,
            "irm https://pkg.cellglide.com/install.ps1 | iex"
        );
        assert_eq!(
            dialog.download_url,
            "https://cellglide.com/download/#windows"
        );
        assert_eq!(
            dialog.changelog_url,
            "https://cellglide.com/changelog/#windows"
        );
    }

    #[test]
    fn chinese_links_use_zh() {
        let _guard = lang(Lang::ZhCn);
        let view = available(None, true, false);
        let dialog = view.dialog.expect("a dialog");
        assert_eq!(
            dialog.changelog_url,
            "https://cellglide.com/zh/changelog/#windows"
        );
        assert_eq!(
            dialog.download_url,
            "https://cellglide.com/zh/download/#windows"
        );
        assert_eq!(view.banner.as_deref(), Some("CellGlide 1.3.0 已发布"));
    }

    #[test]
    fn skipped_version_only_in_about() {
        let _guard = lang(Lang::En);
        let view = available(Some("1.3.0"), true, false);
        assert_eq!(view.banner, None);
        assert_eq!(view.tray, None);
        assert_eq!(view.about, "New version 1.3.0");
        assert!(view.dialog.is_some());
        // A later release than the skipped one shows again.
        let view = update(
            UpdatePhase::Available,
            Some(&latest("1.4.0", false)),
            "1.2.0",
            Some("1.3.0"),
            true,
        );
        assert!(view.banner.is_some());
    }

    #[test]
    fn auto_off_hides_banner_and_tray() {
        let _guard = lang(Lang::En);
        let view = available(None, false, false);
        assert_eq!(view.banner, None);
        assert_eq!(view.tray, None);
        assert_eq!(view.about, "New version 1.3.0");
        assert!(view.dialog.is_some());
    }

    #[test]
    fn test_build_is_marked() {
        let _guard = lang(Lang::En);
        let view = available(None, true, true);
        assert_eq!(view.tray.as_deref(), Some("New version 1.3.0 (test build)"));
        assert_eq!(view.version.as_deref(), Some("1.3.0"));
        drop(_guard);
        let _guard = lang(Lang::ZhCn);
        let view = available(None, true, true);
        assert_eq!(view.tray.as_deref(), Some("有新版本 1.3.0（测试版）"));
    }

    #[test]
    fn not_newer_is_current() {
        let _guard = lang(Lang::En);
        let view = update(
            UpdatePhase::Available,
            Some(&latest("1.2.0", false)),
            "1.2.0",
            None,
            true,
        );
        assert_eq!(view.phase, UpdatePhase::Current);
        assert_eq!(view.dialog, None);
        assert_eq!(view.banner, None);
        assert_eq!(view.about, "You’re up to date");
    }

    /// Review Focus 3: a check by hand that fails (or is still out) doesn't take away a release
    /// already known, and the About line, which opens its dialog, keeps naming it.
    #[test]
    fn failed_and_checking_keep_a_known_release() {
        let _guard = lang(Lang::En);
        for (phase, about) in [
            (UpdatePhase::Failed, "Couldn’t check for updates"),
            (UpdatePhase::Checking, "Checking for updates…"),
        ] {
            let view = update(phase, Some(&latest("1.3.0", false)), "1.2.0", None, true);
            assert_eq!(view.phase, phase);
            assert_eq!(view.version.as_deref(), Some("1.3.0"));
            assert_eq!(view.banner.as_deref(), Some("CellGlide 1.3.0 is available"));
            assert_eq!(view.tray.as_deref(), Some("New version 1.3.0"));
            assert_eq!(view.about, "New version 1.3.0");
            assert!(view.dialog.is_some());
            // A known release that isn't newer shows nothing, as when current.
            let view = update(phase, Some(&latest("1.2.0", false)), "1.2.0", None, true);
            assert_eq!(view.phase, phase);
            assert_eq!((view.version, view.banner, view.dialog), (None, None, None));
            assert_eq!(view.about, about);
        }
    }

    #[test]
    fn failed_and_checking_texts() {
        let _guard = lang(Lang::En);
        let failed = update(UpdatePhase::Failed, None, "1.2.0", None, true);
        assert_eq!(failed.about, "Couldn’t check for updates");
        assert_eq!(
            (failed.banner, failed.tray, failed.dialog),
            (None, None, None)
        );
        let checking = update(UpdatePhase::Checking, None, "1.2.0", None, true);
        assert_eq!(checking.about, "Checking for updates…");
        let unknown = update(UpdatePhase::Unknown, None, "1.2.0", None, true);
        assert_eq!(unknown.about, "");
        drop(_guard);
        let _guard = lang(Lang::ZhCn);
        let failed = update(UpdatePhase::Failed, None, "1.2.0", None, true);
        assert_eq!(failed.about, "无法检查更新");
    }

    #[test]
    fn linux_names_its_package_manager_and_its_own_pages() {
        let _guard = lang(Lang::En);
        for (installer, command) in [
            (
                Installer::Apt,
                "sudo apt update && sudo apt install cellglide",
            ),
            (
                Installer::AptSetup,
                "curl -fsSL https://pkg.cellglide.com/setup-apt.sh | sudo sh",
            ),
            (Installer::Dnf, "sudo dnf upgrade --refresh cellglide"),
        ] {
            let view = super::update(
                UpdatePhase::Available,
                Some(&latest("1.4.0", false)),
                "1.3.0",
                None,
                true,
                installer,
            );
            assert_eq!(view.banner.as_deref(), Some("CellGlide 1.4.0 is available"));
            let dialog = view.dialog.expect("a dialog");
            assert_eq!(dialog.command, command);
            assert!(
                dialog.body.starts_with("You have 1.3.0."),
                "{}",
                dialog.body
            );
            for text in [&dialog.body, &dialog.note] {
                assert!(!text.contains("PowerShell"), "{text}");
            }
            assert_eq!(dialog.download_url, "https://cellglide.com/download/#linux");
            assert_eq!(
                dialog.changelog_url,
                "https://cellglide.com/changelog/#linux"
            );
        }
    }

    #[test]
    fn the_installer_is_read_from_the_system() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(Installer::detect(root.path()), Installer::Dnf);
        let touch = |path: &str| {
            let path = root.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        };
        touch("usr/bin/apt-get");
        assert_eq!(Installer::detect(root.path()), Installer::AptSetup);
        touch("etc/apt/sources.list.d/cellglide.sources");
        assert_eq!(Installer::detect(root.path()), Installer::Apt);
        // The names the repository setup really uses.
        let setup = include_str!("../../../../packaging/repo/setup-apt.sh");
        assert!(setup.contains("/etc/apt/sources.list.d/cellglide.sources"));
    }
}
