//! The destination map: `MapStart`, `MapStop`, and [`Event::MapProgress`] every
//! [`cg_tools::map::REFRESH`] while the page is open. What the page shows, and how it is kept up
//! to date, is shared with the Linux app (`cg_tools::map`); this is only its life in the DLL.

use crate::api::{Event, ReplyResult};
use crate::runtime::{Context, panic_message};
use crate::views::{self, MapState, MapView};
use cg_tools::map::Source;
use futures::FutureExt;
use jiff::tz::TimeZone;
use std::panic::AssertUnwindSafe;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tokio_util::sync::CancellationToken;

pub(crate) use cg_tools::map::geoip_target;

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
    tokio::spawn(async move {
        let source = Source {
            endpoint: context.config.endpoint.clone(),
            target: context.config.geoip_target.clone(),
            dir: context.config.geoip_dir.clone(),
        };
        let run = cg_tools::map::run(&source, |view| show(&context, &cancel, view));
        guarded(&context, &cancel, run).await;
    });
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
    use cg_map::geoip::build_cgip;
    use cg_map::store::{self, Manifest};
    use cg_tools::https::Target;
    use flate2::Compression;
    use flate2::write::DeflateEncoder;
    use sha2::{Digest, Sha256};
    use std::io::Write;
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime};

    /// A GeoIP directory holding an installed 202609 database (10.0.0.0/8 is California, US),
    /// packed as the server packs it.
    fn dir_with_database() -> tempfile::TempDir {
        let month = 202609;
        let bytes = build_cgip(
            &[("US", 3700, -12000, "California")],
            &[(0, 0xFFFF), (0x0A00_0000, 0), (0x0B00_0000, 0xFFFF)],
            &[(0, 0xFFFF)],
            month,
        );
        let mut packer = DeflateEncoder::new(Vec::new(), Compression::default());
        packer.write_all(&bytes).unwrap();
        let payload = packer.finish().unwrap();
        let manifest = Manifest {
            month,
            file: format!("geoip-{month}.bin.z"),
            sha256: Sha256::digest(&payload)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            bytes: payload.len() as u64,
        };
        let dir = tempfile::tempdir().unwrap();
        store::install(&payload, &manifest, dir.path()).unwrap();
        dir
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

    /// The Windows page reads the view as JSON: plain shapes only (see `crate::testing`).
    #[test]
    fn the_map_view_has_a_plain_shape() {
        let _g = cg_i18n::lock_for_tests();
        for state in [MapState::Loading(0.5), MapState::Failed, MapState::NoAccess] {
            let view = views::map(state, &TimeZone::UTC);
            assert_eq!(crate::testing::plain_shape(&view), Ok(()));
        }
    }
}
