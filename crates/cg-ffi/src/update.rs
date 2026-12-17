//! The update reminder at run time: `UpdateWatch`, `UpdateCheck`, `UpdateSkip` and
//! [`Event::Update`]. A check is one GET of `/windows/latest.json` from `pkg.cellglide.com`, made
//! by this (the GUI) process with only the User-Agent; no network setting is touched. What a
//! successful check found, when, and the version the user skipped are kept in `update.json`.
//!
//! Automatic and manual checks may overlap: each sets the state as it finishes, so the one that
//! finishes last has the final say. A failed automatic check changes and sends nothing; a failed
//! manual one says so on the About page but keeps the release already known.

use crate::api::{Event, ReplyResult, ReplyValue};
use crate::runtime::{Context, panic_message};
use crate::views::{self, UpdatePhase, UpdateView};
use cg_i18n::tr;
use cg_tools::https::{Target, get_limited};
use cg_tools::update::{Latest, MANIFEST_PATH, Record, is_newer, parse, this_arch, wait};
use futures::FutureExt;
use std::future::Future;
use std::io;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;

/// latest.json is a few lines.
const MANIFEST_LIMIT: usize = 64 * 1024;
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Where the manifest comes from: `pkg.cellglide.com` over TLS, unless `over` (the variable
/// `CELLGLIDE_UPDATE_BASE`, which release builds read too, for acceptance against a local fake)
/// is exactly `http://127.0.0.1:<port>` or `http://localhost:<port>`, with at most a trailing
/// `/`. Anything else is ignored.
pub(crate) fn update_target(over: Option<&str>) -> Target {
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

/// What the reminder knows, and its automatic checks once watched.
pub(crate) struct UpdateState {
    inner: Mutex<Inner>,
    /// Held while `update.json` is written, so that the file always ends up with the latest
    /// state even when two checks finish at once.
    writing: Mutex<()>,
}

struct Inner {
    /// The automatic checks, once `UpdateWatch` started them.
    watch: Option<CancellationToken>,
    phase: UpdatePhase,
    /// What `update.json` holds (or will once written).
    record: Record,
}

impl UpdateState {
    /// From the record of the last check: a release already found shows at once (the view
    /// counts it as current if this build is as new).
    pub(crate) fn load(path: &Path) -> UpdateState {
        let record = cg_tools::update::load(path);
        let phase = if record.latest.is_some() {
            UpdatePhase::Available
        } else {
            UpdatePhase::Unknown
        };
        UpdateState {
            inner: Mutex::new(Inner {
                watch: None,
                phase,
                record,
            }),
            writing: Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Sends [`Event::Update`] with the current state, in the current language and with the
/// automatic-check switch as saved, and returns that view. Sent under the state's lock, so the
/// events go out in the order the state changed.
pub(crate) fn changed(context: &Context) -> UpdateView {
    let auto = cg_tools::prefs::load(&context.config.prefs_path).check_updates;
    let inner = context.update.lock();
    let view = views::update(
        inner.phase,
        inner.record.latest.as_ref(),
        &context.config.installed_version,
        inner.record.skipped.as_deref(),
        auto,
    );
    context.events.emit(Event::Update {
        view: Box::new(view.clone()),
    });
    view
}

/// `Command::UpdateWatch`: sends what is known now, then starts the automatic checks unless they
/// already run.
pub(crate) fn watch(context: &Context) -> ReplyResult {
    changed(context);
    let cancel = {
        let mut inner = context.update.lock();
        if inner
            .watch
            .as_ref()
            .is_some_and(|watch| !watch.is_cancelled())
        {
            return ReplyResult::done();
        }
        let cancel = context.cancel.child_token();
        inner.watch = Some(cancel.clone());
        cancel
    };
    let context = context.clone();
    tokio::spawn(async move { guarded(&context, &cancel, run(&context)).await });
    ReplyResult::done()
}

/// Runs the automatic checks until shutdown. A panic is a `Fault`, and a later `UpdateWatch`
/// starts them again.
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
        cancel.cancel();
    }
}

/// The first check after `update_delay`; then one every `update_interval`, or `update_retry`
/// after a failure. Before each, the record is read again: while the last successful check (a
/// manual one included) is less than a day old, nothing is asked. With the switch off nothing is
/// asked either; the switch is looked at again every `update_retry`.
async fn run(context: &Context) {
    let config = &context.config;
    let due = wait(&context.update.lock().record, SystemTime::now());
    tokio::time::sleep(config.update_delay.max(due)).await;
    loop {
        let due = wait(&context.update.lock().record, SystemTime::now());
        if !due.is_zero() {
            tokio::time::sleep(due).await;
            continue;
        }
        let auto = cg_tools::prefs::load(&config.prefs_path).check_updates;
        let pause = if !auto {
            config.update_retry
        } else if check(context).await {
            changed(context);
            config.update_interval
        } else {
            config.update_retry
        };
        tokio::time::sleep(pause).await;
    }
}

/// `Command::UpdateCheck`: "Checking…", then what the check found, or "Couldn't check" with the
/// release already known kept.
pub(crate) async fn check_now(context: &Context) -> ReplyResult {
    context.update.lock().phase = UpdatePhase::Checking;
    changed(context);
    if !check(context).await {
        context.update.lock().phase = UpdatePhase::Failed;
    }
    ReplyResult::Ok {
        value: ReplyValue::Update {
            view: Box::new(changed(context)),
        },
    }
}

/// `Command::UpdateSkip`: remembered in `update.json`, then the reminder without it.
pub(crate) async fn skip(context: &Context, version: String) -> ReplyResult {
    context.update.lock().record.skipped = Some(version);
    let saved = save(context).await;
    changed(context);
    match saved {
        Ok(()) => ReplyResult::done(),
        Err(error) => ReplyResult::err(tr("reason.internal", &[("detail", &error.to_string())])),
    }
}

/// One check. On success the state and `update.json` hold what it found; on failure nothing
/// changes. Sends nothing.
async fn check(context: &Context) -> bool {
    let Some(latest) = fetch(&context.config.update_target).await else {
        return false;
    };
    {
        let mut inner = context.update.lock();
        inner.phase = if is_newer(&latest.version, &context.config.installed_version) {
            UpdatePhase::Available
        } else {
            UpdatePhase::Current
        };
        inner.record.latest = Some(latest);
        inner.record.checked_at = Some(unix_now());
    }
    // Not being able to write it only means asking again sooner next start.
    let _ = save(context).await;
    true
}

/// The release for this machine; `None` unless the server answers 200 with a manifest that has
/// this architecture.
async fn fetch(target: &Target) -> Option<Latest> {
    let user_agent = cg_ipc::user_agent();
    match get_limited(
        target,
        MANIFEST_PATH,
        &user_agent,
        MANIFEST_TIMEOUT,
        MANIFEST_LIMIT,
    )
    .await
    {
        Ok((200, body)) => parse(&body, this_arch()),
        _ => None,
    }
}

/// Writes the state's record as it is when the write starts, off the async workers.
async fn save(context: &Context) -> io::Result<()> {
    let update = context.update.clone();
    let path = context.config.update_record.clone();
    crate::map::blocking(move || write(&update, &path))
        .await
        .unwrap_or(Ok(()))
}

fn write(update: &Arc<UpdateState>, path: &Path) -> io::Result<()> {
    let _one_at_a_time = update
        .writing
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let record = update.lock().record.clone();
    cg_tools::update::save(path, &record)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Command;
    use crate::runtime::{Config, Runtime};
    use cg_tools::prefs::Prefs;
    use cg_tools::update::Latest;
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::oneshot;

    const INSTALLED: &str = "1.2.0";
    const HOUR: Duration = Duration::from_secs(3600);
    const MS: Duration = Duration::from_millis(1);

    fn lang(lang: cg_i18n::Lang) -> std::sync::MutexGuard<'static, ()> {
        let guard = cg_i18n::lock_for_tests();
        cg_i18n::set(lang);
        guard
    }

    fn manifest(version: &str) -> String {
        format!(
            r#"{{"version":"{version}","x64":{{"test_build":false}},"arm64":{{"test_build":false}}}}"#
        )
    }

    /// One answer of the fake: its status and body, and, if `hold`, sent only once released.
    struct Answer {
        status: u16,
        body: String,
        hold: Option<oneshot::Receiver<()>>,
    }

    fn answer(status: u16, body: String) -> Answer {
        Answer {
            status,
            body,
            hold: None,
        }
    }

    /// A plain-HTTP fake of pkg.cellglide.com on its own tokio runtime. Answers in turn, the last
    /// one again and again, and keeps each request's path and User-Agent.
    struct Fake {
        target: Target,
        asked: Arc<Mutex<Vec<(String, String)>>>,
        _tokio: tokio::runtime::Runtime,
    }

    impl Fake {
        fn start(answers: Vec<Answer>) -> Fake {
            let tokio = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .unwrap();
            let listener = tokio.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
            let port = listener.local_addr().unwrap().port();
            let answers = Arc::new(Mutex::new(VecDeque::from(answers)));
            let asked: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
            let kept = asked.clone();
            tokio.spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let (answers, asked) = (answers.clone(), kept.clone());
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
                        let agent = head
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("user-agent")
                                    .then(|| value.trim().to_string())
                            })
                            .unwrap_or_default();
                        let (status, body, hold) = {
                            let mut answers = answers.lock().unwrap();
                            if answers.len() > 1 {
                                let a = answers.pop_front().unwrap();
                                (a.status, a.body, a.hold)
                            } else {
                                let a = answers.front_mut().unwrap();
                                (a.status, a.body.clone(), a.hold.take())
                            }
                        };
                        asked.lock().unwrap().push((path, agent));
                        if let Some(hold) = hold {
                            let _ = hold.await;
                        }
                        let reply = format!(
                            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(reply.as_bytes()).await;
                        let _ = stream.write_all(body.as_bytes()).await;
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
                _tokio: tokio,
            }
        }

        fn asked(&self) -> Vec<(String, String)> {
            self.asked.lock().unwrap().clone()
        }
    }

    /// The runtime (declared first, so it stops before the fake), what it sent, the fake and the
    /// directory holding `prefs.json` and `update.json`.
    struct Harness {
        rt: Runtime,
        events: Arc<Mutex<Vec<Event>>>,
        fake: Fake,
        dir: tempfile::TempDir,
    }

    struct Setup {
        answers: Vec<Answer>,
        record: Option<Record>,
        auto: bool,
        delay: Duration,
        interval: Duration,
        retry: Duration,
    }

    impl Default for Setup {
        fn default() -> Setup {
            Setup {
                answers: vec![answer(200, manifest("9.9.0"))],
                record: None,
                auto: true,
                delay: MS,
                interval: HOUR,
                retry: HOUR,
            }
        }
    }

    fn start(tag: &str, setup: Setup) -> Harness {
        let fake = Fake::start(setup.answers);
        let dir = tempfile::tempdir().unwrap();
        if let Some(record) = &setup.record {
            cg_tools::update::save(&dir.path().join("update.json"), record).unwrap();
        }
        let prefs = Prefs {
            check_updates: setup.auto,
            ..Prefs::default()
        };
        cg_tools::prefs::save(&dir.path().join("prefs.json"), &prefs).unwrap();
        #[cfg(unix)]
        let endpoint = cg_ipc::Endpoint::Unix(dir.path().join("nobody.sock"));
        #[cfg(windows)]
        let endpoint = cg_ipc::Endpoint::Pipe(format!(
            "{}ffi-update-{tag}-{}",
            cg_ipc::TEST_PIPE_PREFIX,
            std::process::id()
        ));
        #[cfg(unix)]
        let _ = tag;
        let config = Config {
            endpoint,
            prefs_path: dir.path().join("prefs.json"),
            history_path: dir.path().join("speedtests.json"),
            download_dir: None,
            geoip_dir: dir.path().join("GeoIP"),
            update_target: fake.target.clone(),
            update_record: dir.path().join("update.json"),
            update_delay: setup.delay,
            update_interval: setup.interval,
            update_retry: setup.retry,
            installed_version: INSTALLED.into(),
            ..Config::production()
        };
        let events: Arc<Mutex<Vec<Event>>> = Arc::default();
        let kept = events.clone();
        let rt = Runtime::start(config, Box::new(move |e| kept.lock().unwrap().push(e)));
        Harness {
            rt,
            events,
            fake,
            dir,
        }
    }

    impl Harness {
        fn wait_until(&self, what: &str, pred: impl Fn(&Harness) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !pred(self) {
                assert!(
                    Instant::now() < deadline,
                    "{what}: {:#?} {:#?}",
                    self.events.lock().unwrap(),
                    self.fake.asked()
                );
                std::thread::sleep(MS * 5);
            }
        }

        fn updates(&self) -> Vec<UpdateView> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .filter_map(|e| match e {
                    Event::Update { view } => Some((**view).clone()),
                    _ => None,
                })
                .collect()
        }

        fn faults(&self) -> usize {
            self.events
                .lock()
                .unwrap()
                .iter()
                .filter(|e| matches!(e, Event::Fault { .. }))
                .count()
        }

        /// Sends `command` and waits for its reply.
        fn ask(&self, command: Command) -> ReplyResult {
            let id = self.rt.send(command);
            let found = || {
                self.events.lock().unwrap().iter().find_map(|e| match e {
                    Event::Reply { id: got, result } if *got == id => Some(result.clone()),
                    _ => None,
                })
            };
            self.wait_until("the reply", |_| found().is_some());
            found().unwrap()
        }

        fn record(&self) -> Record {
            cg_tools::update::load(&self.dir.path().join("update.json"))
        }
    }

    fn known(version: &str) -> Record {
        Record {
            checked_at: None,
            latest: Some(Latest {
                version: version.into(),
                test_build: false,
            }),
            skipped: None,
        }
    }

    fn unix_now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    fn reply_view(result: ReplyResult) -> UpdateView {
        match result {
            ReplyResult::Ok {
                value: ReplyValue::Update { view },
            } => *view,
            other => panic!("expected an Update reply, got {other:?}"),
        }
    }

    #[test]
    fn watch_shows_the_cached_result_at_once() {
        let h = start(
            "cached",
            Setup {
                record: Some(known("1.3.0")),
                delay: HOUR,
                ..Setup::default()
            },
        );
        assert_eq!(h.ask(Command::UpdateWatch), ReplyResult::done());
        h.wait_until("an update", |h| !h.updates().is_empty());
        let first = &h.updates()[0];
        assert_eq!(first.phase, UpdatePhase::Available);
        assert_eq!(first.version.as_deref(), Some("1.3.0"));
        assert!(first.banner.is_some());
        assert!(h.fake.asked().is_empty());
    }

    #[test]
    fn watch_checks_after_the_delay_and_records() {
        let h = start("checks", Setup::default());
        let before = unix_now();
        h.rt.send(Command::UpdateWatch);
        // Sent again: no second loop.
        h.rt.send(Command::UpdateWatch);
        h.wait_until("Available 9.9.0", |h| {
            h.updates()
                .last()
                .is_some_and(|v| v.phase == UpdatePhase::Available)
        });
        let views = h.updates();
        assert_eq!(views[0].phase, UpdatePhase::Unknown);
        assert_eq!(views.last().unwrap().version.as_deref(), Some("9.9.0"));
        let record = h.record();
        assert!(
            record
                .checked_at
                .is_some_and(|t| t >= before && t <= unix_now())
        );
        assert_eq!(record.latest.unwrap().version, "9.9.0");
        std::thread::sleep(MS * 100);
        let asked = h.fake.asked();
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert_eq!(asked[0].0, "/windows/latest.json");
        assert!(asked[0].1.starts_with("CellGlide-"), "{asked:?}");
    }

    #[test]
    fn watch_skips_the_request_inside_a_day() {
        let h = start(
            "inside-a-day",
            Setup {
                record: Some(Record {
                    checked_at: Some(unix_now()),
                    ..known("1.3.0")
                }),
                interval: MS,
                retry: MS,
                ..Setup::default()
            },
        );
        h.rt.send(Command::UpdateWatch);
        h.wait_until("an update", |h| !h.updates().is_empty());
        std::thread::sleep(MS * 200);
        assert!(h.fake.asked().is_empty());
        assert_eq!(h.updates().len(), 1);
    }

    #[test]
    fn auto_off_does_not_ask() {
        let h = start(
            "auto-off",
            Setup {
                record: Some(known("1.3.0")),
                auto: false,
                retry: MS * 10,
                ..Setup::default()
            },
        );
        h.rt.send(Command::UpdateWatch);
        h.wait_until("an update", |h| !h.updates().is_empty());
        let first = &h.updates()[0];
        assert_eq!(
            (first.phase, first.banner.as_deref()),
            (UpdatePhase::Available, None)
        );
        std::thread::sleep(MS * 200);
        assert!(h.fake.asked().is_empty());
        // Turned on: the banner shows at once, and the checks start again.
        let prefs = Prefs {
            check_updates: true,
            ..Prefs::default()
        };
        h.ask(Command::SetPrefs { prefs });
        assert!(h.updates().last().unwrap().banner.is_some());
        h.wait_until("a request", |h| !h.fake.asked().is_empty());
    }

    /// A check by hand counts: the automatic one due at `update_delay` waits a day after it.
    #[test]
    fn a_manual_check_puts_off_the_automatic_one() {
        let delay = MS * 200;
        let h = start(
            "manual-first",
            Setup {
                delay,
                retry: MS * 10,
                ..Setup::default()
            },
        );
        h.rt.send(Command::UpdateWatch);
        let view = reply_view(h.ask(Command::UpdateCheck));
        assert_eq!(view.phase, UpdatePhase::Available);
        std::thread::sleep(delay + MS * 300);
        let asked = h.fake.asked();
        assert_eq!(asked.len(), 1, "{asked:?}");
    }

    /// Turned back on, the switch still leaves a check less than a day old alone.
    #[test]
    fn switching_on_respects_a_recent_check() {
        let h = start(
            "on-recent",
            Setup {
                record: Some(Record {
                    checked_at: Some(unix_now()),
                    ..known("1.3.0")
                }),
                auto: false,
                retry: MS * 10,
                ..Setup::default()
            },
        );
        h.rt.send(Command::UpdateWatch);
        let prefs = Prefs {
            check_updates: true,
            ..Prefs::default()
        };
        h.ask(Command::SetPrefs { prefs });
        std::thread::sleep(MS * 200);
        assert!(h.fake.asked().is_empty());
    }

    #[test]
    fn failed_auto_check_is_silent_and_retries() {
        let h = start(
            "auto-fails",
            Setup {
                record: Some(known("1.3.0")),
                answers: vec![answer(500, String::new())],
                retry: MS * 20,
                ..Setup::default()
            },
        );
        h.rt.send(Command::UpdateWatch);
        h.wait_until("two requests", |h| h.fake.asked().len() >= 2);
        let views = h.updates();
        assert_eq!(views.len(), 1, "{views:#?}");
        assert_eq!(views[0].phase, UpdatePhase::Available);
        assert_eq!(h.record(), known("1.3.0"));
    }

    #[test]
    fn manual_check_replies_and_reports_failure() {
        let _en = lang(cg_i18n::Lang::En);
        let h = start(
            "manual-fails",
            Setup {
                record: Some(known("1.3.0")),
                answers: vec![answer(500, String::new())],
                ..Setup::default()
            },
        );
        let view = reply_view(h.ask(Command::UpdateCheck));
        assert_eq!(view.phase, UpdatePhase::Failed);
        assert_eq!(view.version.as_deref(), Some("1.3.0"));
        assert!(view.banner.is_some());
        // The About line keeps naming the known release, and stays its link.
        assert_eq!(
            view.about,
            cg_i18n::tr("update.about_available", &[("v", "1.3.0")])
        );
        let phases: Vec<UpdatePhase> = h.updates().iter().map(|v| v.phase).collect();
        assert_eq!(phases, [UpdatePhase::Checking, UpdatePhase::Failed]);
        assert_eq!(h.record(), known("1.3.0"));
        assert_eq!(h.fake.asked().len(), 1);
    }

    #[test]
    fn manual_check_finds_the_current_version() {
        let h = start(
            "manual-current",
            Setup {
                answers: vec![answer(200, manifest(INSTALLED))],
                ..Setup::default()
            },
        );
        let view = reply_view(h.ask(Command::UpdateCheck));
        assert_eq!(view.phase, UpdatePhase::Current);
        assert_eq!(h.updates().last(), Some(&view));
        assert_eq!(h.record().latest.unwrap().version, INSTALLED);
    }

    /// Review Focus 3: an automatic check still out when the user checks by hand. The manual one
    /// finishes first; the automatic one, finishing last, has the final say.
    #[test]
    fn manual_and_auto_overlap() {
        let (release, hold) = oneshot::channel();
        let h = start(
            "overlap",
            Setup {
                answers: vec![
                    Answer {
                        status: 200,
                        body: manifest("9.9.0"),
                        hold: Some(hold),
                    },
                    answer(200, manifest("1.0.0")),
                ],
                ..Setup::default()
            },
        );
        h.rt.send(Command::UpdateWatch);
        h.wait_until("the held request", |h| h.fake.asked().len() == 1);
        let view = reply_view(h.ask(Command::UpdateCheck));
        assert_eq!(view.phase, UpdatePhase::Current);
        assert_eq!(h.record().latest.unwrap().version, "1.0.0");
        release.send(()).unwrap();
        h.wait_until("Available 9.9.0", |h| {
            h.updates()
                .last()
                .is_some_and(|v| v.version.as_deref() == Some("9.9.0"))
        });
        assert_eq!(h.updates().last().unwrap().phase, UpdatePhase::Available);
        assert_eq!(h.record().latest.unwrap().version, "9.9.0");
        assert_eq!(h.faults(), 0);
    }

    #[test]
    fn skip_hides_banner_and_persists() {
        let h = start(
            "skip",
            Setup {
                record: Some(known("1.3.0")),
                ..Setup::default()
            },
        );
        let reply = h.ask(Command::UpdateSkip {
            version: "1.3.0".into(),
        });
        assert_eq!(reply, ReplyResult::done());
        let last = h
            .updates()
            .last()
            .cloned()
            .expect("an update before the reply");
        assert_eq!(last.phase, UpdatePhase::Available);
        assert_eq!(last.banner, None);
        assert_eq!(last.tray, None);
        assert_eq!(h.record().skipped.as_deref(), Some("1.3.0"));
        assert_eq!(h.record().latest, known("1.3.0").latest);
    }

    /// Review Focus 4: a new language shows at once, without checking again.
    #[test]
    fn language_change_reemits() {
        let _en = lang(cg_i18n::Lang::En);
        let h = start(
            "language",
            Setup {
                record: Some(known("1.3.0")),
                delay: HOUR,
                ..Setup::default()
            },
        );
        h.rt.send(Command::UpdateWatch);
        h.wait_until("an update", |h| !h.updates().is_empty());
        assert_eq!(
            h.updates()[0].banner.as_deref(),
            Some("CellGlide 1.3.0 is available")
        );
        h.ask(Command::SetLang {
            lang: "zh-CN".into(),
        });
        let last = h.updates().last().cloned().unwrap();
        assert_eq!(last.banner.as_deref(), Some("CellGlide 1.3.0 已发布"));
        assert!(h.fake.asked().is_empty());
        cg_i18n::set(cg_i18n::Lang::En);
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
