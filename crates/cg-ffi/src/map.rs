//! The destination map: `MapStart`, `MapStop`, and [`Event::MapProgress`] every [`REFRESH`] while
//! the page is open. The IP location database is this user's own (`Config::geoip_dir`): the
//! first time, the page waits for its download; after that it locates with the one on disk at
//! once and checks for a newer one, at most once a week, in the background. Each refresh asks the
//! service for the session's destinations and locates them here, in the GUI process; nothing of
//! them is logged or written anywhere.

use crate::api::{Event, ReplyResult};
use crate::runtime::{Context, panic_message};
use crate::views::{self, Located, MapState, MapView};
use cg_i18n::tr;
use cg_ipc::{DestinationsSnapshot, Reason, Request, Response, client, describe};
use cg_map::activity::Activity;
use cg_map::catalog;
use cg_map::geoip::{Database, Region};
use cg_map::places::{self, Path as Way, Place, Total};
use cg_map::store::{self, Manifest};
use cg_tools::https::{Target, get_limited};
use futures::FutureExt;
use jiff::tz::TimeZone;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use tokio_util::sync::CancellationToken;

/// How often the page is refreshed, as on the Mac and the iPhone.
pub(crate) const REFRESH: Duration = Duration::from_secs(2);
/// latest.json is a few lines.
const MANIFEST_LIMIT: usize = 64 * 1024;
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(15);
/// The packed database is about 1.9 MB; well over `cg_tools::https::MAX_BODY`.
const FILE_LIMIT: usize = 16 * 1024 * 1024;
const FILE_TIMEOUT: Duration = Duration::from_secs(120);

/// Where the database comes from: `https://geoip.cellglide.com/latest.json` and the file it names.
pub fn geoip_target() -> Target {
    Target {
        host: store::MANIFEST_URL_HOST.into(),
        port: 443,
        tls: true,
    }
}

/// The map as the DLL keeps it: the run going on, if the page is open.
#[derive(Default)]
pub(crate) struct Map {
    run: Mutex<Option<CancellationToken>>,
}

impl Map {
    fn lock(&self) -> MutexGuard<'_, Option<CancellationToken>> {
        self.run.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// `Command::MapStart`: (re)starts the run. A run already going (the page reopened, or Try
/// Again) is stopped first, its rates with it.
pub(crate) fn start(context: &Context) -> ReplyResult {
    let cancel = context.cancel.child_token();
    if let Some(old) = context.map.lock().replace(cancel.clone()) {
        old.cancel();
    }
    let context = context.clone();
    tokio::spawn(async move { guarded(&context, &cancel, run(&context, &cancel)).await });
    ReplyResult::done()
}

/// Runs `run` until it ends or `cancel`. A panic is a `Fault`, and the page then shows `Failed`
/// with its Try Again, rather than staying on its last frame.
async fn guarded(context: &Context, cancel: &CancellationToken, run: impl Future<Output = ()>) {
    let run = AssertUnwindSafe(run).catch_unwind();
    let ended = tokio::select! {
        () = cancel.cancelled() => None,
        ended = run => Some(ended),
    };
    if let Some(Err(payload)) = ended {
        context.events.emit(Event::Fault {
            message: panic_message(&*payload),
        });
        let view = views::map(MapState::Failed, &TimeZone::system());
        show(context, cancel, view);
    }
}

/// `Command::MapStop`: the page closed. Ends the run and drops what it knew (its rates).
pub(crate) fn stop(context: &Context) -> ReplyResult {
    if let Some(run) = context.map.lock().take() {
        run.cancel();
    }
    ReplyResult::done()
}

/// Sends the page, unless its run was stopped or replaced meanwhile: `start` and `stop` cancel
/// under the same lock, so a stale run can't send after the new one's first page.
fn show(context: &Context, cancel: &CancellationToken, view: MapView) {
    let _current = context.map.lock();
    if !cancel.is_cancelled() {
        context.events.emit(Event::MapProgress {
            view: Box::new(view),
        });
    }
}

async fn run(context: &Context, cancel: &CancellationToken) {
    let config = &context.config;
    let tz = TimeZone::system();
    // No frame before the database is open: with one on disk the first frame is the service's
    // answer; only a download (none on disk, or it is damaged) shows `Loading`, through `progress`.
    let opened = open(
        &config.geoip_target,
        &config.geoip_dir,
        SystemTime::now(),
        |progress| {
            show(
                context,
                cancel,
                views::map(MapState::Loading(progress), &tz),
            )
        },
    )
    .await;
    let Opened::Ready { database, due } = opened else {
        show(context, cancel, views::map(MapState::Failed, &tz));
        return;
    };
    let mut database = Arc::new(database);
    // A newer database, looked for while the page already shows the one on disk.
    let mut newer = due.then(|| {
        let (target, dir) = (config.geoip_target.clone(), config.geoip_dir.clone());
        let current = database.month();
        let cancel = cancel.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = cancel.cancelled() => None,
                found = update(&target, &dir, SystemTime::now(), Some(current), |_| {}) => {
                    found.ok().flatten()
                }
            }
        })
    });
    let mut locator = Locator::default();
    let mut tick = tokio::time::interval(REFRESH);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if newer.as_ref().is_some_and(|task| task.is_finished())
            && let Some(task) = newer.take()
            && let Ok(Some(found)) = task.await
        {
            database = Arc::new(found);
        }
        let view = match ask(&config.endpoint).await {
            Asked::Snapshot(snapshot) => {
                let db = database.clone();
                // Off the async workers: locating a couple of thousand addresses takes a moment.
                let located = blocking(move || {
                    let (places, exit) = locator.locate(&snapshot, &db, Instant::now());
                    (locator, snapshot, places, exit)
                })
                .await;
                // `None`: the runtime is shutting down.
                let Some((back, snapshot, places, exit)) = located else {
                    return;
                };
                locator = back;
                views::map(
                    MapState::Ready(Located {
                        snapshot: &snapshot,
                        places: &places,
                        exit: exit.as_ref(),
                    }),
                    &tz,
                )
            }
            // The service may restart meanwhile, its session codes counting from 1 again: what
            // was known must not become the baseline of a new session that has an old code.
            Asked::NoAccess => {
                locator.forget();
                views::map(MapState::NoAccess, &tz)
            }
            Asked::Unreachable(why) => {
                locator.forget();
                views::map(MapState::Unreachable(&why), &tz)
            }
        };
        show(context, cancel, view);
    }
}

/// What the service said to `Request::Destinations`.
enum Asked {
    Snapshot(DestinationsSnapshot),
    /// Only a full client may read the map.
    NoAccess,
    Unreachable(String),
}

async fn ask(endpoint: &cg_ipc::Endpoint) -> Asked {
    let request = Request::Destinations;
    let asked = tokio::time::timeout(
        client::timeout_for(&request),
        client::request(endpoint, &request),
    )
    .await;
    match asked {
        Err(_elapsed) => Asked::Unreachable(tr("gui.service_timeout", &[])),
        Ok(Ok(Response::Destinations { snapshot })) => Asked::Snapshot(snapshot),
        Ok(Ok(Response::Error {
            reason: Reason::NotAllowed,
        })) => Asked::NoAccess,
        Ok(Ok(Response::Error { reason })) => Asked::Unreachable(describe::reason_text(&reason)),
        Ok(Ok(_)) => Asked::Unreachable(tr("cli.unexpected_reply", &[])),
        Ok(Err(error)) => Asked::Unreachable(describe::unreachable(&error)),
    }
}

/// The places of one session, with their rates. A new session (a new code) starts over: the
/// rates compare totals of the same session only, so they never go negative or carry over, and
/// the page drops what the last session showed.
#[derive(Default)]
pub(crate) struct Locator {
    session: Option<u64>,
    activity: Activity,
}

impl Locator {
    /// Drops the session and its rates: the next snapshot starts over, whatever its code.
    pub(crate) fn forget(&mut self) {
        *self = Locator::default();
    }

    /// The busiest places of `snapshot` with their rates as of `now`, and where its exit is.
    pub(crate) fn locate(
        &mut self,
        snapshot: &DestinationsSnapshot,
        database: &Database,
        now: Instant,
    ) -> (Vec<Place>, Option<Region>) {
        if snapshot.session != self.session {
            self.session = snapshot.session;
            self.activity = Activity::new();
        }
        let exit = snapshot
            .exit_ip
            .as_deref()
            .and_then(|ip| database.region(ip))
            .cloned();
        if snapshot.session.is_none() {
            return (Vec::new(), exit);
        }
        let totals: Vec<Total> = snapshot
            .totals
            .iter()
            .filter_map(|total| {
                let path = match total.path.as_str() {
                    "phone" => Way::Phone,
                    "wifi" => Way::Wifi,
                    _ => return None,
                };
                Some(Total {
                    site: total.site.clone(),
                    address: total.address.clone(),
                    path,
                    uploaded: total.uploaded,
                    downloaded: total.downloaded,
                })
            })
            .collect();
        // Grouped by a name that doesn't depend on the language, so switching it keeps the
        // places (and their rates); the view puts the service's name on each.
        let groups = places::groups(&totals, database, service_key);
        (places::places(&groups, &mut self.activity, now), exit)
    }
}

/// The catalog's id for a site of a known service, the site itself otherwise, "" when unknown.
fn service_key(site: &str) -> String {
    if site.is_empty() {
        return String::new();
    }
    catalog::match_site(site).map_or_else(|| site.to_string(), |s| s.id.to_string())
}

/// The database to locate with.
#[derive(Debug)]
pub(crate) enum Opened {
    /// `due`: a week has passed since the server was last asked; look for a newer one.
    Ready { database: Database, due: bool },
    /// None on disk, and the download failed.
    Failed,
}

/// The database on disk, or, when there is none, the one downloaded now (`progress` hears 0, 0.5
/// and 1). With one on disk nothing is asked here.
pub(crate) async fn open(
    target: &Target,
    dir: &Path,
    now: SystemTime,
    progress: impl FnMut(f32),
) -> Opened {
    let owned = dir.to_path_buf();
    let Some((local, due)) =
        blocking(move || (store::load(&owned), store::check_due(&owned, now))).await
    else {
        return Opened::Failed;
    };
    if let Some(database) = local {
        return Opened::Ready { database, due };
    }
    match update(target, dir, now, None, progress).await {
        Ok(Some(database)) => Opened::Ready {
            database,
            due: false,
        },
        Ok(None) | Err(_) => Opened::Failed,
    }
}

/// Why a check found nothing to install. Never logged: the page only says the download failed.
#[derive(Debug, PartialEq)]
pub(crate) struct Refused;

/// Asks the server for its manifest and, when it has a newer month than `current`, downloads and
/// installs that file: `Some` is the new database, `None` means the one on disk is current. Only a
/// finished check is recorded, so a failed one is tried again next time; a failure leaves the
/// database on disk as it was.
pub(crate) async fn update(
    target: &Target,
    dir: &Path,
    now: SystemTime,
    current: Option<u32>,
    mut progress: impl FnMut(f32),
) -> Result<Option<Database>, Refused> {
    let user_agent = cg_ipc::user_agent();
    progress(0.0);
    let manifest = fetch(
        target,
        store::MANIFEST_PATH,
        &user_agent,
        MANIFEST_TIMEOUT,
        MANIFEST_LIMIT,
    )
    .await?;
    let manifest: Manifest = serde_json::from_slice(&manifest).map_err(|_| Refused)?;
    if current.is_some_and(|month| month >= manifest.month) {
        mark_checked(dir, now).await;
        return Ok(None);
    }
    let path = file_path(&manifest.file).ok_or(Refused)?;
    progress(0.5);
    let payload = fetch(target, &path, &user_agent, FILE_TIMEOUT, FILE_LIMIT).await?;
    progress(1.0);
    let owned = dir.to_path_buf();
    let installed = blocking(move || store::install(&payload, &manifest, &owned))
        .await
        .ok_or(Refused)?
        .map_err(|_| Refused)?;
    mark_checked(dir, now).await;
    Ok(Some(installed))
}

async fn fetch(
    target: &Target,
    path: &str,
    user_agent: &str,
    timeout: Duration,
    limit: usize,
) -> Result<Vec<u8>, Refused> {
    match get_limited(target, path, user_agent, timeout, limit).await {
        Ok((200, body)) => Ok(body),
        _ => Err(Refused),
    }
}

/// The file beside latest.json: a plain file name only, never a path elsewhere on the server.
fn file_path(name: &str) -> Option<String> {
    let plain = !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    plain.then(|| format!("/{name}"))
}

/// A failure to record the check only means asking again next time.
async fn mark_checked(dir: &Path, now: SystemTime) {
    let dir: PathBuf = dir.to_path_buf();
    let _ = blocking(move || store::mark_checked(&dir, now)).await;
}

/// Runs `work` on the blocking pool, off the async workers. A panic there carries on here (and
/// so becomes a `Fault`); `None` means the runtime is shutting down.
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(value) => Some(value),
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::MapPhase;
    use cg_ipc::DestinationTotal;
    use cg_map::geoip::build_cgip;
    use flate2::Compression;
    use flate2::write::DeflateEncoder;
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::io::Write;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn en() -> std::sync::MutexGuard<'static, ()> {
        let guard = cg_i18n::lock_for_tests();
        cg_i18n::set(cg_i18n::Lang::En);
        guard
    }

    /// 10.0.0.0/8 is California, US; everything else unknown.
    fn database_bytes(month: u32) -> Vec<u8> {
        build_cgip(
            &[("US", 3700, -12000, "California")],
            &[(0, 0xFFFF), (0x0A00_0000, 0), (0x0B00_0000, 0xFFFF)],
            &[(0, 0xFFFF)],
            month,
        )
    }

    fn database(month: u32) -> Database {
        Database::from_bytes(database_bytes(month)).unwrap()
    }

    /// The server's two files for `month`: the manifest and the packed database it names.
    fn published(month: u32) -> (Vec<u8>, String, Vec<u8>) {
        let mut packer = DeflateEncoder::new(Vec::new(), Compression::default());
        packer.write_all(&database_bytes(month)).unwrap();
        let payload = packer.finish().unwrap();
        let file = format!("geoip-{month}.bin.z");
        let manifest = Manifest {
            month,
            file: file.clone(),
            sha256: Sha256::digest(&payload)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            bytes: payload.len() as u64,
        };
        (
            serde_json::to_vec(&manifest).unwrap(),
            format!("/{file}"),
            payload,
        )
    }

    /// A plain-HTTP fake of geoip.cellglide.com: `routes` answer 200, anything else 404. Keeps
    /// the paths asked for.
    struct Fake {
        target: Target,
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Fake {
        async fn start(routes: Vec<(String, Vec<u8>)>) -> Fake {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let routes: Arc<HashMap<String, Vec<u8>>> = Arc::new(routes.into_iter().collect());
            let asked: Arc<Mutex<Vec<String>>> = Arc::default();
            let kept = asked.clone();
            tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let (routes, asked) = (routes.clone(), kept.clone());
                    tokio::spawn(async move {
                        let mut head = Vec::new();
                        let mut buf = [0u8; 4096];
                        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                            match stream.read(&mut buf).await {
                                Ok(0) | Err(_) => return,
                                Ok(n) => head.extend_from_slice(&buf[..n]),
                            }
                        }
                        let head = String::from_utf8_lossy(&head).to_string();
                        let path = head.split(' ').nth(1).unwrap_or("").to_string();
                        asked.lock().unwrap().push(path.clone());
                        let (status, body) = match routes.get(&path) {
                            Some(body) => ("200 OK", body.clone()),
                            None => ("404 Not Found", Vec::new()),
                        };
                        let reply = format!(
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(reply.as_bytes()).await;
                        let _ = stream.write_all(&body).await;
                        let _ = stream.shutdown().await;
                    });
                }
            });
            Fake {
                target: Target {
                    host: "127.0.0.1".into(),
                    port,
                    tls: false,
                },
                asked,
            }
        }

        /// Serves `month`; with `corrupt`, the packed file has one byte changed.
        async fn publishing(month: u32, corrupt: bool) -> Fake {
            let (manifest, path, mut payload) = published(month);
            if corrupt {
                payload[0] ^= 0xFF;
            }
            Fake::start(vec![("/latest.json".into(), manifest), (path, payload)]).await
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    /// A GeoIP directory holding an installed 202609 database.
    fn dir_with_database() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let (manifest, _, payload) = published(202609);
        let manifest: Manifest = serde_json::from_slice(&manifest).unwrap();
        store::install(&payload, &manifest, dir.path()).unwrap();
        dir
    }

    fn no_session() -> DestinationsSnapshot {
        DestinationsSnapshot::default()
    }

    fn located_phase(database: &Database) -> MapPhase {
        let _g = en();
        let snapshot = no_session();
        let (places, exit) = Locator::default().locate(&snapshot, database, Instant::now());
        views::map(
            MapState::Ready(Located {
                snapshot: &snapshot,
                places: &places,
                exit: exit.as_ref(),
            }),
            &TimeZone::UTC,
        )
        .phase
    }

    #[tokio::test]
    async fn download_flow_installs_a_database_when_there_is_none() {
        let fake = Fake::publishing(202610, false).await;
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let mut heard = Vec::new();
        let opened = open(&fake.target, dir.path(), now, |progress| {
            heard.push(progress)
        })
        .await;
        let Opened::Ready { database, due } = opened else {
            panic!("{opened:?}");
        };
        assert_eq!((database.month(), due), (202610, false));
        assert_eq!(heard, [0.0, 0.5, 1.0]);
        let loading = {
            let _g = en();
            heard
                .iter()
                .map(|p| views::map(MapState::Loading(*p), &TimeZone::UTC).phase)
                .collect::<Vec<_>>()
        };
        assert_eq!(loading, [MapPhase::Loading; 3]);
        assert_eq!(located_phase(&database), MapPhase::NotConnected);
        assert_eq!(fake.asked(), ["/latest.json", "/geoip-202610.bin.z"]);
        assert_eq!(store::load(dir.path()).unwrap().month(), 202610);
        assert!(!store::check_due(dir.path(), now));
    }

    #[tokio::test]
    async fn download_flow_fails_without_a_database_when_the_file_is_bad() {
        let fake = Fake::publishing(202610, true).await;
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let opened = open(&fake.target, dir.path(), now, |_| {}).await;
        assert!(matches!(opened, Opened::Failed), "{opened:?}");
        assert!(store::load(dir.path()).is_none());
        // A failed download is tried again the next time.
        assert!(store::check_due(dir.path(), now));
        // Nothing there at all, or the server out of reach: the same.
        let empty = Fake::start(Vec::new()).await;
        let opened = open(&empty.target, dir.path(), now, |_| {}).await;
        assert!(matches!(opened, Opened::Failed));
        assert_eq!(empty.asked(), ["/latest.json"]);
    }

    #[tokio::test]
    async fn download_flow_keeps_the_old_database_when_the_file_is_bad() {
        let dir = dir_with_database();
        let before = std::fs::read(dir.path().join("geoip.bin")).unwrap();
        let fake = Fake::publishing(202610, true).await;
        let now = SystemTime::now();
        // Never checked: due, but the page starts with the database on disk, asking nothing yet.
        let opened = open(&fake.target, dir.path(), now, |_| {}).await;
        let Opened::Ready { database, due } = opened else {
            panic!("{opened:?}");
        };
        assert_eq!((database.month(), due), (202609, true));
        assert!(fake.asked().is_empty());
        let found = update(&fake.target, dir.path(), now, Some(202609), |_| {}).await;
        assert_eq!(found.map(|d| d.map(|d| d.month())), Err(Refused));
        assert_eq!(fake.asked(), ["/latest.json", "/geoip-202610.bin.z"]);
        assert_eq!(std::fs::read(dir.path().join("geoip.bin")).unwrap(), before);
        assert_eq!(store::load(dir.path()).unwrap().month(), 202609);
        assert!(store::check_due(dir.path(), now));
        assert_ne!(located_phase(&database), MapPhase::Failed);
    }

    #[tokio::test]
    async fn download_flow_reports_no_progress_with_a_database_on_disk() {
        let dir = dir_with_database();
        let fake = Fake::publishing(202610, false).await;
        let mut heard = Vec::new();
        let opened = open(&fake.target, dir.path(), SystemTime::now(), |progress| {
            heard.push(progress)
        })
        .await;
        assert!(matches!(opened, Opened::Ready { .. }), "{opened:?}");
        assert!(heard.is_empty(), "no Loading frame: {heard:?}");
    }

    #[tokio::test]
    async fn download_flow_asks_nothing_when_no_check_is_due() {
        let dir = dir_with_database();
        let now = SystemTime::now();
        store::mark_checked(dir.path(), now).unwrap();
        let fake = Fake::publishing(202610, false).await;
        let opened = open(&fake.target, dir.path(), now, |_| {}).await;
        assert!(
            matches!(opened, Opened::Ready { ref database, due: false } if database.month() == 202609),
            "{opened:?}"
        );
        assert!(fake.asked().is_empty());
    }

    #[tokio::test]
    async fn download_flow_installs_a_newer_month_and_skips_the_same_one() {
        let dir = dir_with_database();
        let now = SystemTime::now();
        let same = Fake::publishing(202609, false).await;
        let found = update(&same.target, dir.path(), now, Some(202609), |_| {}).await;
        assert!(matches!(found, Ok(None)));
        assert_eq!(same.asked(), ["/latest.json"]);
        assert!(
            !store::check_due(dir.path(), now),
            "a finished check waits a week"
        );
        let newer = Fake::publishing(202610, false).await;
        let found = update(&newer.target, dir.path(), now, Some(202609), |_| {}).await;
        assert_eq!(found.unwrap().unwrap().month(), 202610);
        assert_eq!(store::load(dir.path()).unwrap().month(), 202610);
    }

    #[tokio::test]
    async fn download_flow_fetches_only_a_file_beside_the_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let (_, _, payload) = published(202610);
        let manifest = serde_json::json!({
            "month": 202610, "file": "../secret", "sha256": "00", "bytes": payload.len()
        });
        let fake = Fake::start(vec![(
            "/latest.json".into(),
            serde_json::to_vec(&manifest).unwrap(),
        )])
        .await;
        let found = update(&fake.target, dir.path(), SystemTime::now(), None, |_| {}).await;
        assert!(found.is_err());
        assert_eq!(fake.asked(), ["/latest.json"]);
        assert_eq!(
            file_path("geoip-202610.bin.z").as_deref(),
            Some("/geoip-202610.bin.z")
        );
        for bad in ["", ".hidden", "a/b", "a?b", "a b", "%2e%2e"] {
            assert_eq!(file_path(bad), None, "{bad}");
        }
    }

    fn snapshot(session: u64, started: &str, downloaded: u64) -> DestinationsSnapshot {
        DestinationsSnapshot {
            session: Some(session),
            started_at: Some(started.parse().unwrap()),
            exit_ip: Some("10.9.9.9".into()),
            totals: vec![
                DestinationTotal {
                    site: "youtube.com".into(),
                    address: "10.0.0.1".into(),
                    path: "phone".into(),
                    uploaded: 0,
                    downloaded,
                },
                // A way out this build doesn't know is left out.
                DestinationTotal {
                    site: "github.com".into(),
                    address: "10.0.0.2".into(),
                    path: "satellite".into(),
                    uploaded: 0,
                    downloaded: 1,
                },
            ],
        }
    }

    fn view(snapshot: &DestinationsSnapshot, locator: &mut Locator, at: Instant) -> MapView {
        let db = database(202610);
        let (places, exit) = locator.locate(snapshot, &db, at);
        views::map(
            MapState::Ready(Located {
                snapshot,
                places: &places,
                exit: exit.as_ref(),
            }),
            &TimeZone::UTC,
        )
    }

    #[test]
    fn session_change_resets_activity() {
        let _g = en();
        let start = Instant::now();
        let mut locator = Locator::default();
        let first = snapshot(1, "2026-10-30T08:00:00Z", 1_000);
        let v = view(&first, &mut locator, start);
        assert_eq!(
            v.phase,
            MapPhase::Idle,
            "nothing is known before a second refresh"
        );
        assert_eq!(v.rows.len(), 1);
        assert_eq!(v.exits[0].location.as_deref(), Some("California, US"));
        let later = snapshot(1, "2026-10-30T08:00:00Z", 5_000);
        let v = view(&later, &mut locator, start + Duration::from_secs(2));
        assert_eq!(v.phase, MapPhase::Live);
        assert_eq!(v.globe.places[0].download_rate, 2_000.0);
        // A new session with more bytes than the old one had: compared with the old session's
        // totals this would look like traffic; it starts over instead.
        let next = snapshot(2, "2026-10-30T09:30:00Z", 9_000);
        let v = view(&next, &mut locator, start + Duration::from_secs(4));
        assert_eq!(v.phase, MapPhase::Idle);
        assert!(
            v.globe
                .places
                .iter()
                .all(|p| p.upload_rate == 0.0 && p.download_rate == 0.0)
        );
        assert_eq!(
            v.since_note.as_deref(),
            Some("Showing totals since you connected at 09:30.")
        );
        // And the session after that counts from its own first refresh.
        let v = view(
            &snapshot(2, "2026-10-30T09:30:00Z", 13_000),
            &mut locator,
            start + Duration::from_secs(6),
        );
        assert_eq!(v.globe.places[0].download_rate, 2_000.0);
    }

    #[test]
    fn forgetting_starts_a_session_with_an_old_code_over() {
        let _g = en();
        let start = Instant::now();
        let later = start + Duration::from_secs(2);
        let before = snapshot(1, "2026-10-30T08:00:00Z", 1_000);
        // The service went away and came back: its session 1 is a new one, with fewer bytes or
        // more, and nothing to compare with.
        let after = snapshot(1, "2026-10-30T09:30:00Z", 5_000);
        let mut kept = Locator::default();
        view(&before, &mut kept, start);
        let v = view(&after, &mut kept, later);
        assert_eq!(v.phase, MapPhase::Live, "without forgetting, a rate");
        let mut forgot = Locator::default();
        view(&before, &mut forgot, start);
        forgot.forget();
        let v = view(&after, &mut forgot, later);
        assert_eq!(v.phase, MapPhase::Idle);
        assert!(
            v.globe
                .places
                .iter()
                .all(|p| p.upload_rate == 0.0 && p.download_rate == 0.0)
        );
        assert_eq!(
            v.since_note.as_deref(),
            Some("Showing totals since you connected at 09:30.")
        );
    }

    /// A runtime that reaches no service (its pipe or socket named after `tag`), with the
    /// database in `geoip_dir`, and the events it sends.
    fn offline(
        tag: &str,
        geoip_dir: &Path,
    ) -> (
        crate::runtime::Runtime,
        Arc<Mutex<Vec<Event>>>,
        tempfile::TempDir,
    ) {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let endpoint = cg_ipc::Endpoint::Unix(dir.path().join("nobody.sock"));
        #[cfg(windows)]
        let endpoint = cg_ipc::Endpoint::Pipe(format!(
            "{}ffi-map-{tag}-{}",
            cg_ipc::TEST_PIPE_PREFIX,
            std::process::id()
        ));
        #[cfg(unix)]
        let _ = tag;
        let config = crate::runtime::Config {
            endpoint,
            prefs_path: dir.path().join("prefs.json"),
            history_path: dir.path().join("speedtests.json"),
            download_dir: None,
            // Never asked: the tests' databases are checked already, or the run panics first.
            geoip_target: Target {
                host: "127.0.0.1".into(),
                port: 9,
                tls: false,
            },
            geoip_dir: geoip_dir.to_path_buf(),
            ..crate::runtime::Config::production()
        };
        let events: Arc<Mutex<Vec<Event>>> = Arc::default();
        let kept = events.clone();
        let rt =
            crate::runtime::Runtime::start(config, Box::new(move |e| kept.lock().unwrap().push(e)));
        (rt, events, dir)
    }

    fn wait_until(events: &Mutex<Vec<Event>>, pred: impl Fn(&[Event]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !pred(&events.lock().unwrap()) {
            assert!(Instant::now() < deadline, "{:#?}", events.lock().unwrap());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn phases(events: &[Event]) -> Vec<MapPhase> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::MapProgress { view } => Some(view.phase),
                _ => None,
            })
            .collect()
    }

    /// Spec §14: with a database on disk the page never shows `Loading`, not even for a moment.
    #[test]
    fn with_a_database_on_disk_the_first_frame_is_not_loading() {
        let dir = dir_with_database();
        store::mark_checked(dir.path(), SystemTime::now()).unwrap();
        let (rt, events, _home) = offline("on-disk", dir.path());
        rt.send(crate::api::Command::MapStart);
        wait_until(&events, |e| !phases(e).is_empty());
        rt.send(crate::api::Command::MapStop);
        let first = phases(&events.lock().unwrap())[0];
        assert_eq!(first, MapPhase::NotConnected, "the service out of reach");
        rt.shutdown();
    }

    /// A panic in the run is a `Fault`, then a `Failed` page with its Try Again.
    #[test]
    fn a_panicking_run_is_a_fault_then_failed() {
        let dir = tempfile::tempdir().unwrap();
        let (rt, events, _home) = offline("panic", dir.path());
        let context = rt.context().clone();
        let cancel = CancellationToken::new();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(guarded(&context, &cancel, async {
                panic!("the map run broke");
            }));
        wait_until(&events, |e| !phases(e).is_empty());
        {
            let events = events.lock().unwrap();
            let said: Vec<&Event> = events
                .iter()
                .filter(|e| matches!(e, Event::Fault { .. } | Event::MapProgress { .. }))
                .collect();
            assert!(
                matches!(&said[..], [Event::Fault { message }, Event::MapProgress { view }]
                    if message.contains("the map run broke")
                        && view.phase == MapPhase::Failed
                        && view.retry.is_some()),
                "{said:#?}"
            );
        }
        // Stopped (the page closed) before it ended: nothing at all.
        events.lock().unwrap().clear();
        cancel.cancel();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(guarded(&context, &cancel, std::future::pending()));
        std::thread::sleep(Duration::from_millis(50));
        assert!(phases(&events.lock().unwrap()).is_empty());
        rt.shutdown();
    }

    #[test]
    fn places_keep_their_ids_when_the_language_changes() {
        let _g = en();
        let db = database(202610);
        let mut unknown = snapshot(1, "2026-10-30T08:00:00Z", 1_000);
        unknown.totals[0].site = String::new();
        let (english, _) = Locator::default().locate(&unknown, &db, Instant::now());
        cg_i18n::set(cg_i18n::Lang::ZhCn);
        let (chinese, _) = Locator::default().locate(&unknown, &db, Instant::now());
        assert_eq!(english[0].id, chinese[0].id);
        assert_eq!(service_key("youtube.com"), "youtube");
        assert_eq!(service_key("example.org"), "example.org");
        assert_eq!(service_key(""), "");
    }

    #[test]
    fn the_production_server_is_geoip_cellglide_com_over_tls() {
        assert_eq!(
            geoip_target(),
            Target {
                host: "geoip.cellglide.com".into(),
                port: 443,
                tls: true,
            }
        );
    }
}
