//! Keeps the IP location database on disk: the manifest the server publishes, the verified
//! install of a download, loading it back, and the once-a-week check bookkeeping. No networking
//! here: the caller downloads `https://geoip.cellglide.com/latest.json` and the file it names,
//! then calls [`install`]. Ported from CellProxy GeoIPStore.swift.

use crate::geoip::{Database, GeoIpError};
use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const MANIFEST_URL_HOST: &str = "geoip.cellglide.com";
pub const MANIFEST_PATH: &str = "/latest.json";
/// The data changes monthly, so a check at most once a week is plenty.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(7 * 24 * 3600);

/// The database file inside the GeoIP directory.
const DATABASE_FILE: &str = "geoip.bin";
/// When the server was last asked, as Unix seconds in text.
const CHECKED_FILE: &str = "checked";
/// What the unpacked database may take at most (the real one is a few MiB).
const MAX_UNPACKED: u64 = 64 * 1024 * 1024;

/// latest.json, written by the server's monthly update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub month: u32,
    /// The raw-DEFLATE file next to latest.json, e.g. "geoip-202610.bin.z".
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
}

/// Checks the payload against the manifest, unpacks it, and only then replaces the current file:
/// the new file is written beside it and renamed over it, so a failure at any step leaves the
/// working database as it was.
pub fn install(payload: &[u8], manifest: &Manifest, dir: &Path) -> Result<Database, GeoIpError> {
    if payload.len() as u64 != manifest.bytes {
        return Err(GeoIpError::Size);
    }
    let digest: String = Sha256::digest(payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if digest != manifest.sha256.to_ascii_lowercase() {
        return Err(GeoIpError::Checksum);
    }
    // The server's file is raw DEFLATE (no zlib header); a bomb is cut off at the limit.
    let mut raw = Vec::new();
    DeflateDecoder::new(payload)
        .take(MAX_UNPACKED + 1)
        .read_to_end(&mut raw)
        .map_err(|_| GeoIpError::Malformed)?;
    if raw.len() as u64 > MAX_UNPACKED {
        return Err(GeoIpError::Malformed);
    }
    let database = Database::from_bytes(raw)?;
    if database.month() != manifest.month {
        return Err(GeoIpError::Month);
    }
    let io_error = |e: io::Error| GeoIpError::Io(e.to_string());
    fs::create_dir_all(dir).map_err(io_error)?;
    let target = dir.join(DATABASE_FILE);
    let temporary = dir.join(format!("{DATABASE_FILE}.tmp"));
    let written =
        fs::write(&temporary, database.bytes()).and_then(|()| fs::rename(&temporary, &target));
    if let Err(e) = written {
        let _ = fs::remove_file(&temporary);
        return Err(io_error(e));
    }
    Ok(database)
}

/// The installed database, if there is a valid one.
pub fn load(dir: &Path) -> Option<Database> {
    Database::from_bytes(fs::read(dir.join(DATABASE_FILE)).ok()?).ok()
}

/// Whether the server is due another look: never checked, or a week or more ago. A record from
/// the future (the clock was set back) counts as due rather than blocking checks.
pub fn check_due(dir: &Path, now: SystemTime) -> bool {
    let checked = fs::read_to_string(dir.join(CHECKED_FILE))
        .ok()
        .and_then(|text| text.trim().parse::<u64>().ok())
        .and_then(|secs| UNIX_EPOCH.checked_add(Duration::from_secs(secs)));
    match checked.and_then(|checked| now.duration_since(checked).ok()) {
        Some(elapsed) => elapsed >= CHECK_INTERVAL,
        None => true,
    }
}

/// Records that the server was just checked.
pub fn mark_checked(dir: &Path, now: SystemTime) -> io::Result<()> {
    let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    fs::create_dir_all(dir)?;
    fs::write(dir.join(CHECKED_FILE), secs.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geoip::build_cgip;
    use flate2::Compression;
    use flate2::write::{DeflateEncoder, ZlibEncoder};
    use sha2::{Digest, Sha256};
    use std::io::Write;
    use std::time::UNIX_EPOCH;

    /// The smallest valid database: no regions, no ranges, the given month.
    fn database(month: u32) -> Vec<u8> {
        build_cgip(&[], &[], &[], month)
    }

    fn manifest_for(payload: &[u8], month: u32) -> Manifest {
        Manifest {
            month,
            file: format!("geoip-{month}.bin.z"),
            sha256: Sha256::digest(payload)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            bytes: payload.len() as u64,
        }
    }

    fn deflate(raw: &[u8]) -> Vec<u8> {
        let mut e = DeflateEncoder::new(Vec::new(), Compression::default());
        e.write_all(raw).unwrap();
        e.finish().unwrap()
    }

    fn pack(raw: &[u8], month: u32) -> (Vec<u8>, Manifest) {
        let payload = deflate(raw);
        let manifest = manifest_for(&payload, month);
        (payload, manifest)
    }

    /// A directory holding an installed 202609 database.
    fn dir_with_old_database() -> (tempfile::TempDir, Vec<u8>) {
        let dir = tempfile::tempdir().unwrap();
        let (payload, manifest) = pack(&database(202609), 202609);
        install(&payload, &manifest, dir.path()).unwrap();
        let bytes = std::fs::read(dir.path().join("geoip.bin")).unwrap();
        (dir, bytes)
    }

    #[test]
    fn installs_a_verified_download() {
        let dir = tempfile::tempdir().unwrap();
        let (payload, manifest) = pack(&database(202610), 202610);
        assert_eq!(
            install(&payload, &manifest, dir.path()).unwrap().month(),
            202610
        );
        assert_eq!(load(dir.path()).unwrap().month(), 202610);
    }

    #[test]
    fn creates_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a").join("GeoIP");
        let (payload, manifest) = pack(&database(202610), 202610);
        install(&payload, &manifest, &nested).unwrap();
        assert_eq!(load(&nested).unwrap().month(), 202610);
    }

    #[test]
    fn install_rejects_wrong_size() {
        let (dir, before) = dir_with_old_database();
        let (payload, manifest) = pack(&database(202610), 202610);
        let short = &payload[..payload.len() - 1];
        assert_eq!(
            install(short, &manifest, dir.path()).unwrap_err(),
            GeoIpError::Size
        );
        assert_eq!(std::fs::read(dir.path().join("geoip.bin")).unwrap(), before);
    }

    #[test]
    fn install_rejects_wrong_checksum() {
        let (dir, before) = dir_with_old_database();
        let (payload, manifest) = pack(&database(202610), 202610);
        let mut corrupted = payload.clone();
        corrupted[0] ^= 0xFF;
        assert_eq!(
            install(&corrupted, &manifest, dir.path()).unwrap_err(),
            GeoIpError::Checksum
        );
        assert_eq!(std::fs::read(dir.path().join("geoip.bin")).unwrap(), before);
    }

    #[test]
    fn install_rejects_wrong_month() {
        let (dir, before) = dir_with_old_database();
        let (payload, manifest) = pack(&database(202610), 202610);
        let wrong = Manifest {
            month: 202611,
            ..manifest
        };
        assert_eq!(
            install(&payload, &wrong, dir.path()).unwrap_err(),
            GeoIpError::Month
        );
        assert_eq!(std::fs::read(dir.path().join("geoip.bin")).unwrap(), before);
        assert_eq!(load(dir.path()).unwrap().month(), 202609);
    }

    #[test]
    fn the_checksum_may_be_written_in_capitals() {
        let dir = tempfile::tempdir().unwrap();
        let (payload, mut manifest) = pack(&database(202610), 202610);
        manifest.sha256 = manifest.sha256.to_uppercase();
        assert!(install(&payload, &manifest, dir.path()).is_ok());
    }

    #[test]
    fn install_accepts_raw_deflate() {
        let dir = tempfile::tempdir().unwrap();
        let (payload, manifest) = pack(&database(202610), 202610);
        assert!(install(&payload, &manifest, dir.path()).is_ok());

        let (dir, before) = dir_with_old_database();
        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        z.write_all(&database(202610)).unwrap();
        let zlib = z.finish().unwrap();
        let manifest = manifest_for(&zlib, 202610);
        assert_eq!(
            install(&zlib, &manifest, dir.path()).unwrap_err(),
            GeoIpError::Malformed
        );
        assert_eq!(std::fs::read(dir.path().join("geoip.bin")).unwrap(), before);
    }

    #[test]
    fn install_refuses_an_unpacked_size_over_the_limit() {
        let (dir, before) = dir_with_old_database();
        let mut big = database(202610);
        big.resize(64 * 1024 * 1024 + 1, 0);
        let (payload, manifest) = pack(&big, 202610);
        assert_eq!(
            install(&payload, &manifest, dir.path()).unwrap_err(),
            GeoIpError::Malformed
        );
        assert_eq!(std::fs::read(dir.path().join("geoip.bin")).unwrap(), before);
    }

    #[test]
    fn install_refuses_a_payload_that_is_not_a_database() {
        let (dir, before) = dir_with_old_database();
        let (payload, manifest) = pack(b"not a database", 202610);
        assert_eq!(
            install(&payload, &manifest, dir.path()).unwrap_err(),
            GeoIpError::Malformed
        );
        assert_eq!(std::fs::read(dir.path().join("geoip.bin")).unwrap(), before);
    }

    #[test]
    fn install_replaces_atomically() {
        let (dir, _) = dir_with_old_database();
        let (payload, manifest) = pack(&database(202610), 202610);
        install(&payload, &manifest, dir.path()).unwrap();
        assert_eq!(load(dir.path()).unwrap().month(), 202610);
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["geoip.bin".to_string()]);
    }

    #[test]
    fn load_is_none_for_a_missing_or_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(dir.path()).is_none());
        std::fs::write(dir.path().join("geoip.bin"), b"garbage").unwrap();
        assert!(load(dir.path()).is_none());
    }

    #[test]
    fn decodes_the_website_manifest() {
        let json = r#"{"month":202610,"file":"geoip-202610.bin.z","sha256":"ab","bytes":3}"#;
        let m: Manifest = serde_json::from_str(json).unwrap();
        assert_eq!(m.file, "geoip-202610.bin.z");
        assert_eq!((m.month, m.bytes), (202610, 3));
    }

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn check_is_due_without_a_record() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check_due(dir.path(), at(1_000_000)));
        std::fs::write(dir.path().join("checked"), "soon").unwrap();
        assert!(check_due(dir.path(), at(1_000_000)));
        std::fs::write(dir.path().join("checked"), u64::MAX.to_string()).unwrap();
        assert!(check_due(dir.path(), at(1_000_000)));
    }

    #[test]
    fn check_waits_a_week() {
        let dir = tempfile::tempdir().unwrap();
        let now = at(10_000_000);
        let day = 24 * 3600;
        mark_checked(dir.path(), now - Duration::from_secs(6 * day)).unwrap();
        assert!(!check_due(dir.path(), now));
        mark_checked(dir.path(), now - Duration::from_secs(8 * day)).unwrap();
        assert!(check_due(dir.path(), now));
        mark_checked(dir.path(), now).unwrap();
        assert!(!check_due(dir.path(), now));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("checked")).unwrap(),
            "10000000"
        );
    }

    #[test]
    fn a_check_recorded_in_the_future_is_due() {
        let dir = tempfile::tempdir().unwrap();
        mark_checked(dir.path(), at(20_000_000)).unwrap();
        assert!(check_due(dir.path(), at(10_000_000)));
    }

    #[test]
    fn mark_checked_creates_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("GeoIP");
        mark_checked(&nested, at(5)).unwrap();
        assert!(!check_due(&nested, at(6)));
    }
}
