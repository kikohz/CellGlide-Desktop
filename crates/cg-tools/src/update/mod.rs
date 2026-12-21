//! The update reminder, for both apps: the manifest at `pkg.cellglide.com` and the one request
//! that reads it, version order, the record of the last check (`update.json` beside the other
//! per-user files) and, in [`view`], what the apps show.

pub mod view;

pub use view::{Installer, UpdateDialogView, UpdatePhase, UpdateView, update};

use crate::https::{Target, get_limited};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Where each app's manifest lives on the package host.
pub const WINDOWS_MANIFEST: &str = "/windows/latest.json";
pub const LINUX_MANIFEST: &str = "/linux/latest.json";
/// latest.json is a few lines.
const MANIFEST_LIMIT: usize = 64 * 1024;
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Time between successful checks.
pub const INTERVAL: Duration = Duration::from_secs(24 * 3600);
/// Time before trying again after a failed check.
pub const RETRY: Duration = Duration::from_secs(3600);
/// Time after start before the first check.
pub const FIRST_DELAY: Duration = Duration::from_secs(60);

/// The newest release for this machine's architecture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Latest {
    pub version: String,
    pub test_build: bool,
}

/// The manifest's name for this build's architecture.
pub fn this_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    }
}

/// The release entry for `arch`; `None` for anything that is not a manifest with that entry.
pub fn parse(json: &[u8], arch: &str) -> Option<Latest> {
    let value: serde_json::Value = serde_json::from_slice(json).ok()?;
    let version = value.get("version")?.as_str()?.to_owned();
    let test_build = value.get(arch)?.get("test_build")?.as_bool()?;
    Some(Latest {
        version,
        test_build,
    })
}

/// Where the manifest comes from: `pkg.cellglide.com` over TLS, unless `over` (the variable
/// `CELLGLIDE_UPDATE_BASE`, which release builds read too, for acceptance against a local fake)
/// is exactly `http://127.0.0.1:<port>` or `http://localhost:<port>`, with at most a trailing
/// `/`. Anything else is ignored.
pub fn update_target(over: Option<&str>) -> Target {
    over.and_then(loopback).unwrap_or_else(|| Target {
        host: "pkg.cellglide.com".into(),
        port: 443,
        tls: true,
    })
}

fn loopback(url: &str) -> Option<Target> {
    let authority = url.strip_prefix("http://")?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let (host, port) = authority.split_once(':')?;
    if host != "127.0.0.1" && host != "localhost" {
        return None;
    }
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port = port.parse::<u16>().ok().filter(|port| *port != 0)?;
    Some(Target {
        host: host.into(),
        port,
        tls: false,
    })
}

/// One check: the release for this machine; `None` unless the server answers 200 with a manifest
/// (at `path`) that has this architecture. Sends only the User-Agent, which names the app version.
pub async fn fetch(target: &Target, path: &str) -> Option<Latest> {
    let user_agent = cg_ipc::user_agent();
    match get_limited(target, path, &user_agent, MANIFEST_TIMEOUT, MANIFEST_LIMIT).await {
        Ok((200, body)) => parse(&body, this_arch()),
        _ => None,
    }
}

/// `major.minor.patch` and the dot-separated pre-release identifiers, if `text` is exactly that.
fn semver(text: &str) -> Option<([u64; 3], Option<Vec<&str>>)> {
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    let mut numbers = core.split('.').map(|part| {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse::<u64>().ok()
    });
    let version = [numbers.next()??, numbers.next()??, numbers.next()??];
    if numbers.next().is_some() {
        return None;
    }
    let pre = match pre {
        None => None,
        Some(pre) => {
            let ids: Vec<&str> = pre.split('.').collect();
            let valid = |id: &&str| {
                !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            };
            if !ids.iter().all(valid) {
                return None;
            }
            Some(ids)
        }
    };
    Some((version, pre))
}

fn numeric(id: &str) -> Option<u64> {
    if id.bytes().all(|b| b.is_ascii_digit()) {
        // Too long for u64 still counts as a number, and is larger than any that fits.
        Some(id.parse().unwrap_or(u64::MAX))
    } else {
        None
    }
}

/// Semver rule 11 for two pre-release lists.
fn compare_pre(a: &[&str], b: &[&str]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let order = match (numeric(x), numeric(y)) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => x.cmp(y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

/// Whether `candidate` is a later version than `installed`; `false` if either does not parse.
pub fn is_newer(candidate: &str, installed: &str) -> bool {
    let (Some((cv, cp)), Some((iv, ip))) = (semver(candidate), semver(installed)) else {
        return false;
    };
    let order = cv.cmp(&iv).then_with(|| match (&cp, &ip) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => compare_pre(a, b),
    });
    order == Ordering::Greater
}

/// What the last check found and what the user has dismissed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Unix seconds of the last successful check.
    #[serde(default)]
    pub checked_at: Option<u64>,
    #[serde(default)]
    pub latest: Option<Latest>,
    /// The version the user chose to skip.
    #[serde(default)]
    pub skipped: Option<String>,
}

/// Beside the other per-user files, in `%LOCALAPPDATA%\CellGlide`.
#[cfg(windows)]
pub fn record_path() -> PathBuf {
    crate::paths::app_dir().join("update.json")
}

#[cfg(not(windows))]
pub fn record_path() -> PathBuf {
    crate::paths::config_home()
        .join("cellglide")
        .join("update.json")
}

/// The saved record; empty (never checked) when the file is missing or unreadable.
pub fn load(path: &Path) -> Record {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes a unique temporary file beside the target and renames it over (as `prefs::save`).
pub fn save(path: &Path, record: &Record) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = dir.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(record).map_err(io::Error::other)?)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// How long until the next check is due; zero when never checked, dated in the future, or overdue.
pub fn wait(record: &Record, now: SystemTime) -> Duration {
    let Some(checked) = record.checked_at else {
        return Duration::ZERO;
    };
    let now = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    match now.checked_sub(checked) {
        Some(elapsed) => INTERVAL.saturating_sub(Duration::from_secs(elapsed)),
        None => Duration::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    const JSON: &str = r#"{"version":"1.2.0","x64":{"url":"https://pkg.cellglide.com/windows/1.2.0/CellGlide-1.2.0-windows-x64.zip","sha256":"884d","size":41293160,"test_build":false},"arm64":{"url":"https://pkg.cellglide.com/windows/1.2.0/CellGlide-1.2.0-windows-arm64.zip","sha256":"3cb8","size":39858304,"test_build":true}}"#;

    #[test]
    fn parse_reads_this_arch() {
        assert_eq!(
            parse(JSON.as_bytes(), "arm64"),
            Some(Latest {
                version: "1.2.0".into(),
                test_build: true
            })
        );
        assert_eq!(
            parse(JSON.as_bytes(), "x64"),
            Some(Latest {
                version: "1.2.0".into(),
                test_build: false
            })
        );
    }

    #[test]
    fn parse_rejects_missing_arch_and_junk() {
        let no_arm = r#"{"version":"1.2.0","x64":{"test_build":false}}"#;
        assert_eq!(parse(no_arm.as_bytes(), "arm64"), None);
        assert_eq!(parse(b"not json", "x64"), None);
        assert_eq!(parse(b"{}", "x64"), None);
    }

    #[test]
    fn is_newer_compares_semver() {
        for (a, b, want) in [
            ("1.3.0", "1.2.0", true),
            ("1.10.0", "1.9.9", true),
            ("1.2.0", "1.2.0", false),
            ("1.2.0", "1.3.0", false),
            ("1.3.0-beta.1", "1.2.0", true),
            ("1.3.0-beta.1", "1.3.0", false),
            ("1.3.0", "1.3.0-beta.1", true),
            ("1.3.0-beta.2", "1.3.0-beta.1", true),
            ("1.3.0-beta.11", "1.3.0-beta.2", true),
            ("1.3.0-beta", "1.3.0-beta.1", false),
            ("1.3.0-beta.1", "1.3.0-beta", true),
            ("1.3.0-1", "1.3.0-alpha", false),
            ("1.3.0-rc", "1.3.0-beta", true),
            ("v1.3.0", "1.2.0", false),
            ("1.3", "1.2.0", false),
            ("", "1.2.0", false),
            ("1.3.0", "x", false),
        ] {
            assert_eq!(is_newer(a, b), want, "{a} vs {b}");
        }
    }

    #[test]
    fn load_treats_damage_as_never_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update.json");
        assert_eq!(load(&path), Record::default());
        std::fs::write(&path, b"").unwrap();
        assert_eq!(load(&path), Record::default());
        std::fs::write(&path, b"{").unwrap();
        assert_eq!(load(&path), Record::default());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update.json");
        let record = Record {
            checked_at: Some(1_700_000_000),
            latest: Some(Latest {
                version: "1.2.0".into(),
                test_build: false,
            }),
            skipped: Some("1.1.5".into()),
        };
        save(&path, &record).unwrap();
        assert_eq!(load(&path), record);
    }

    #[test]
    fn save_creates_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/update.json");
        save(&path, &Record::default()).unwrap();
        assert_eq!(load(&path), Record::default());
        assert!(path.exists());
    }

    #[test]
    fn wait_is_zero_without_a_record_or_in_the_future() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert_eq!(wait(&Record::default(), now), Duration::ZERO);
        let future = Record {
            checked_at: Some(1_000_001),
            ..Record::default()
        };
        assert_eq!(wait(&future, now), Duration::ZERO);
        let due = Record {
            checked_at: Some(1_000_000 - 24 * 3600),
            ..Record::default()
        };
        assert_eq!(wait(&due, now), Duration::ZERO);
    }

    #[test]
    fn wait_counts_down_from_the_last_check() {
        let now: SystemTime = UNIX_EPOCH + Duration::from_secs(1_000_000);
        let record = Record {
            checked_at: Some(1_000_000 - 23 * 3600),
            ..Record::default()
        };
        assert_eq!(wait(&record, now), Duration::from_secs(3600));
    }

    #[test]
    fn update_target_accepts_only_loopback() {
        let production = Target {
            host: "pkg.cellglide.com".into(),
            port: 443,
            tls: true,
        };
        assert_eq!(
            update_target(Some("http://127.0.0.1:8765")),
            Target {
                host: "127.0.0.1".into(),
                port: 8765,
                tls: false,
            }
        );
        assert_eq!(
            update_target(Some("http://localhost:8765/")),
            Target {
                host: "localhost".into(),
                port: 8765,
                tls: false,
            }
        );
        for other in [
            None,
            Some(""),
            Some("https://evil.example"),
            Some("http://10.0.0.1:80"),
            Some("http://127.0.0.1:0"),
            Some("http://127.0.0.1"),
            Some("http://127.0.0.1:"),
            Some("http://127.0.0.1:+80"),
            Some("http://127.0.0.1:80/windows"),
            Some("https://127.0.0.1:8765"),
            Some("http://127.0.0.1.evil.com:80"),
            Some("http://user@127.0.0.1:80"),
            Some("junk"),
        ] {
            assert_eq!(update_target(other), production, "{other:?}");
        }
    }
}
