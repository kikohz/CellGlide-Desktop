//! `Command::Subscribe`: the service's snapshots as [`Event::State`], [`Event::ServiceGone`]
//! while it is away (it is asked again every `Config::retry`, and `State` resumes by itself
//! when it is back), and [`Event::PhonePlugged`] when an iPhone is plugged in. Every
//! `Config::tick` the view is worked out again at the current time and sent if it changed, so
//! the durations in the health line move; after `SetLang` the last `State` or `ServiceGone` is
//! said again at once in the new language. `Command::Toggle` acts on the last snapshot. A panic
//! while following is an [`Event::Fault`] followed by a `ServiceGone` (`reason.internal`), and
//! after `Config::retry` the service is followed again: the app never has to subscribe again.
//! A panic that keeps happening is said once: `Fault` only when its message differs from the
//! last panic's, `ServiceGone` only when the reason changed, until a `State` has been sent
//! again.
//!
//! While usbmuxd isn't reachable (`NoUsbService`), the service's doctor is asked at once and
//! then every [`DOCTOR_EVERY`] (every [`DOCTOR_EVERY_MISSING`] while it says Apple's device
//! service isn't installed at all) whether that is the Apple Devices app installed but not
//! answering; the view then offers to open it (`OverviewView::apple_devices`).

use crate::api::{Event, ReplyResult};
use crate::runtime::{Context, panic_message};
use crate::views::AppleWord;
use crate::views::{self, OverviewView};
use cg_i18n::tr;
use cg_ipc::client::{self, Update};
use cg_ipc::describe::{
    self,
    ui::{self, DownReason, KnownDevices, MuxLife, ServiceDown},
};
use cg_ipc::wireless::WirelessInfo;
use cg_ipc::{ConnState, Endpoint, Request, Response, Snapshot};
use futures::FutureExt;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc};
use tokio::time::MissedTickBehavior;

/// How often the doctor is asked again while usbmuxd stays unreachable.
const DOCTOR_EVERY: Duration = Duration::from_secs(60);

/// How often instead while the doctor says Apple's device service isn't installed: the most
/// usual reason for `NoUsbService`, and installing it takes a while.
const DOCTOR_EVERY_MISSING: Duration = Duration::from_secs(600);

/// What the subscription shares with the other commands.
#[derive(Default)]
pub(crate) struct Shared {
    /// The last snapshot, while the service is there; the only copy.
    snapshot: Mutex<Option<Snapshot>>,
    /// A subscription is running.
    subscribed: AtomicBool,
    /// The language changed: say the last thing again.
    relabel: Notify,
    /// The snapshot, the language or the preferences changed: the speed and leak pages look
    /// again.
    pub(crate) pages: Notify,
    /// A paired iPhone was removed or paired again, or the network got a new name: the
    /// subscription asks for the paired iPhones again.
    wireless: Notify,
    /// Tests only (`testing::panic_subscription`): the subscription panics on each of this many
    /// next updates, as a bug in a view would.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) panic_left: std::sync::atomic::AtomicU32,
}

impl Shared {
    /// The last snapshot, if the service is there.
    pub(crate) fn snapshot(&self) -> Option<Snapshot> {
        self.snapshot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn keep(&self, snapshot: Option<Snapshot>) {
        *self.snapshot.lock().unwrap_or_else(PoisonError::into_inner) = snapshot;
        self.pages_changed();
    }

    /// Something the speed and leak pages show may have changed.
    pub(crate) fn pages_changed(&self) {
        self.pages.notify_one();
    }

    /// The paired iPhones may have changed: a running subscription asks for them again.
    pub(crate) fn wireless_changed(&self) {
        self.wireless.notify_one();
    }

    /// After `SetLang`: a running subscription says its last `State` or `ServiceGone` again.
    /// (Without one the wake-up is kept and does nothing but recompute.)
    pub(crate) fn language_changed(&self) {
        self.relabel.notify_one();
        self.pages_changed();
    }
}

/// Starts following the service unless that is already happening; either way, `Done`.
pub(crate) fn subscribe(context: &Context) -> ReplyResult {
    if context.shared.subscribed.swap(true, Ordering::SeqCst) {
        return ReplyResult::done();
    }
    // The speed and leak pages follow what the subscription sees from now on.
    crate::speed::watch(context);
    let context = context.clone();
    tokio::spawn(async move {
        let cancel = context.cancel.clone();
        let mut follower = Follower::new(context.shared.clone());
        // The last panic's message, until a `State` is sent again: the same panic again is not
        // a new `Fault`.
        let mut last_panic: Option<String> = None;
        loop {
            let run = AssertUnwindSafe(follow(&context, &mut follower)).catch_unwind();
            let ended = tokio::select! {
                () = cancel.cancelled() => None,
                ended = run => Some(ended),
            };
            let Some(Err(payload)) = ended else { break };
            // A panic: the app hears of it, the page it shows stops claiming the last state
            // (the snapshot is dropped first, so `Toggle` doesn't act on it either), and the
            // service is followed again after `retry`, without the app subscribing again.
            let message = panic_message(&*payload);
            if std::mem::take(&mut follower.recovered) {
                last_panic = None;
            }
            let gone = follower.crashed(message.clone());
            if last_panic.as_ref() != Some(&message) {
                last_panic = Some(message.clone());
                context.events.emit(Event::Fault { message });
            }
            if let Some(gone) = gone {
                context.events.emit(gone);
            }
            tokio::select! {
                () = cancel.cancelled() => break,
                () = tokio::time::sleep(context.config.retry) => {}
            }
        }
        // The snapshot no longer holds once nothing follows the service: `Toggle` must not act
        // on it.
        context.shared.keep(None);
        context.shared.subscribed.store(false, Ordering::SeqCst);
    });
    ReplyResult::done()
}

async fn follow(context: &Context, follower: &mut Follower) {
    let config = &context.config;
    let mut updates = client::watch(config.endpoint.clone(), config.retry);
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + config.tick, config.tick);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // The doctor's answers about Apple Devices: `None` when it couldn't be asked.
    let (doctor_tx, mut doctor_rx) = mpsc::unbounded_channel::<Option<AppleWord>>();
    // A doctor asked before a panic answers to a receiver that is gone: not waited for.
    follower.doctor_out = false;
    // The paired iPhones (`WirelessInfo`), numbered by the ask they answer; `None` when the
    // service couldn't be asked. Asked again after a panic.
    let (info_tx, mut info_rx) = mpsc::unbounded_channel::<(u64, Option<WirelessInfo>)>();
    follower.info_asked = None;
    loop {
        let events = tokio::select! {
            update = updates.recv() => {
                #[cfg(any(test, feature = "testing"))]
                if context
                    .shared
                    .panic_left
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1))
                    .is_ok()
                {
                    panic!("a test asked the subscription to panic");
                }
                match update {
                    Some(Update::Snapshot(snapshot)) => follower.snapshot(
                        *snapshot,
                        Timestamp::now(),
                        &TimeZone::system(),
                        Instant::now(),
                    ),
                    Some(Update::Down(down)) => follower.down(down),
                    // The watch only ends with the runtime.
                    None => return,
                }
            }
            _ = tick.tick() => follower.tick(Timestamp::now(), &TimeZone::system()),
            () = context.shared.relabel.notified() => {
                follower.relabel(Timestamp::now(), &TimeZone::system())
            }
            Some(word) = doctor_rx.recv() => {
                follower.doctor(word, Timestamp::now(), &TimeZone::system())
            }
            Some((ask, info)) = info_rx.recv() => {
                follower.wireless_info(ask, info, Timestamp::now(), &TimeZone::system())
            }
            () = context.shared.wireless.notified() => {
                follower.wireless_changed();
                Vec::new()
            }
        };
        for event in events {
            context.events.emit(event);
        }
        if follower.wants_doctor(Instant::now()) {
            let endpoint = config.endpoint.clone();
            let answers = doctor_tx.clone();
            tokio::spawn(async move {
                let word = match cg_ipc::client::call(&endpoint, Request::Doctor).await {
                    Ok(Response::Doctor { checks }) => Some(views::apple_word(&checks)),
                    _ => None,
                };
                let _ = answers.send(word);
            });
        }
        if let Some(ask) = follower.wants_wireless_info() {
            let endpoint = config.endpoint.clone();
            let answers = info_tx.clone();
            tokio::spawn(async move {
                let info = match cg_ipc::client::call(&endpoint, Request::WirelessInfo).await {
                    Ok(Response::Wireless { info }) => Some(info),
                    _ => None,
                };
                let _ = answers.send((ask, info));
            });
        }
    }
}

/// What the subscription has told the app so far, and what it needs to tell the next thing.
/// The snapshot itself lives in [`Shared`] only.
struct Follower {
    shared: Arc<Shared>,
    /// The last view sent since the service (re)appeared.
    view: Option<OverviewView>,
    /// The last reason sent for the service being away. A retry that fails the same way (OS
    /// detail aside) isn't said again.
    down: Option<ServiceDown>,
    /// The iPhones of the last snapshot; `None` before the subscription's first snapshot, so the
    /// phones already there don't count as plugged in. Kept while the service is away: when it
    /// comes back (often listing no iPhones at first), the ones it had are not plugged in again.
    /// The iPhones usbmuxd finds as it becomes reachable (Apple Devices starting after the app
    /// at sign-in, or restarting) aren't either ([`ui::USBMUXD_SETTLE`]).
    known: Option<KnownDevices>,
    /// A `State` was sent since the subscription loop last looked: a panic after it is news.
    recovered: bool,
    /// The doctor's last word on Apple Devices while usbmuxd isn't reachable. Forgotten once
    /// usbmuxd answers or the service goes.
    apple: AppleWord,
    /// When the doctor was last asked while usbmuxd isn't reachable; `None` otherwise.
    doctor_asked: Option<Instant>,
    /// A doctor request is out.
    doctor_out: bool,
    /// The service's last `WirelessInfo`, for the settings page's paired iPhones, with its
    /// password dropped as it came in.
    info: Option<WirelessInfo>,
    /// What the paired iPhones were last asked for: the switch and the attempt's phase. Asked
    /// again when either changes (a pairing is saved or goes stale as the phase moves), after
    /// a command changed them, and once the service is back; `None` asks at the next chance.
    info_asked: Option<InfoKey>,
    /// The number of the last ask; only its answer counts.
    info_ask: u64,
}

/// When the paired iPhones were asked for: the switch, and the attempt's phase.
type InfoKey = (bool, Option<views::WirelessPhase>);

impl Follower {
    fn new(shared: Arc<Shared>) -> Follower {
        Follower {
            shared,
            view: None,
            down: None,
            known: None,
            recovered: false,
            apple: AppleWord::Other,
            doctor_asked: None,
            doctor_out: false,
            info: None,
            info_asked: None,
            info_ask: 0,
        }
    }

    /// The view of `snapshot` with what else the follower knows.
    fn make_view(&self, snapshot: &Snapshot, now: Timestamp, tz: &TimeZone) -> OverviewView {
        views::overview(
            snapshot,
            self.apple == AppleWord::Stopped,
            self.info.as_ref(),
            now,
            tz,
        )
    }

    /// Whether to ask for the paired iPhones now (the number of the ask), see `info_asked`.
    /// Only while the switch is on: with it off the list isn't shown, and asking would make the
    /// network name and password for nothing.
    fn wants_wireless_info(&mut self) -> Option<u64> {
        let snapshot = self.shared.snapshot()?;
        let key = (
            snapshot.settings.wireless_enabled,
            views::wireless_phase(&snapshot),
        );
        if self.info_asked == Some(key) {
            return None;
        }
        self.info_asked = Some(key);
        if !key.0 {
            return None;
        }
        self.info_ask += 1;
        Some(self.info_ask)
    }

    /// A command changed the paired iPhones: asked for again.
    fn wireless_changed(&mut self) {
        self.info_asked = None;
    }

    /// The answer to ask number `ask` (`None`: the service couldn't be asked, so the last list
    /// stands). An older ask's answer is dropped.
    fn wireless_info(
        &mut self,
        ask: u64,
        info: Option<WirelessInfo>,
        now: Timestamp,
        tz: &TimeZone,
    ) -> Vec<Event> {
        let Some(mut info) = info else {
            return Vec::new();
        };
        // The settings page never shows it: it doesn't stay.
        let mut password = std::mem::take(&mut info.passphrase).into_bytes();
        password.fill(0);
        std::hint::black_box(&password);
        if ask != self.info_ask {
            return Vec::new();
        }
        self.info = Some(info);
        self.tick(now, tz)
    }

    fn snapshot(
        &mut self,
        snapshot: Snapshot,
        now: Timestamp,
        tz: &TimeZone,
        instant: Instant,
    ) -> Vec<Event> {
        // The DLL serves the Windows app, whose usbmuxd (Apple Devices') runs from sign-in.
        let plugged =
            ui::snapshot_plugged(&mut self.known, &snapshot, MuxLife::FromSignIn, instant);
        if snapshot.state != ConnState::NoUsbService {
            self.forget_apple();
        }
        let view = self.make_view(&snapshot, now, tz);
        // Only now that the view is made: a view that panics leaves the reason said before
        // (the panic's) in place, so the same panic again isn't said again.
        self.down = None;
        self.shared.keep(Some(snapshot));
        let mut events: Vec<Event> = self.show(view).into_iter().collect();
        events.extend(plugged.map(|serial| Event::PhonePlugged { serial }));
        events
    }

    fn down(&mut self, down: ServiceDown) -> Vec<Event> {
        self.shared.keep(None);
        self.view = None;
        // Whatever the paired iPhones were, they are asked for again once the service is back.
        self.info_asked = None;
        self.forget_apple();
        if self
            .down
            .as_ref()
            .is_some_and(|said| said.same_reason(&down))
        {
            return Vec::new();
        }
        let event = gone(&down);
        self.down = Some(down);
        vec![event]
    }

    /// Following the service panicked (`detail` says how): no snapshot holds any more, and
    /// `ServiceGone` says so until it is followed again; `None` when that is already the
    /// reason last said (the same panic again, with no snapshot in between). The iPhones seen
    /// so far are kept, so the ones still there aren't taken for plugged in.
    fn crashed(&mut self, detail: String) -> Option<Event> {
        self.shared.keep(None);
        self.view = None;
        self.forget_apple();
        let down = ServiceDown::new(DownReason::Internal { detail });
        if self
            .down
            .as_ref()
            .is_some_and(|said| said.same_reason(&down))
        {
            return None;
        }
        let event = gone(&down);
        self.down = Some(down);
        Some(event)
    }

    fn tick(&mut self, now: Timestamp, tz: &TimeZone) -> Vec<Event> {
        let Some(snapshot) = self.shared.snapshot() else {
            return Vec::new();
        };
        let view = self.make_view(&snapshot, now, tz);
        self.show(view).into_iter().collect()
    }

    /// usbmuxd answers (or the service is away): what the doctor said about Apple Devices no
    /// longer holds, and the next time usbmuxd is unreachable it is asked again at once.
    fn forget_apple(&mut self) {
        self.apple = AppleWord::Other;
        self.doctor_asked = None;
    }

    /// Whether to ask the doctor now: usbmuxd isn't reachable, no request is out, and it
    /// wasn't asked in the last [`DOCTOR_EVERY`] ([`DOCTOR_EVERY_MISSING`] after it said Apple's
    /// device service isn't installed). Yes means it counts as asked.
    fn wants_doctor(&mut self, instant: Instant) -> bool {
        let unreachable = self
            .shared
            .snapshot()
            .is_some_and(|s| s.state == ConnState::NoUsbService);
        let due = self
            .doctor_asked
            .is_none_or(|asked| instant.saturating_duration_since(asked) >= self.doctor_every());
        if !unreachable || self.doctor_out || !due {
            return false;
        }
        self.doctor_asked = Some(instant);
        self.doctor_out = true;
        true
    }

    /// The doctor's answer (`None`: it couldn't be asked, so the last word stands). It counts
    /// only while usbmuxd is still unreachable.
    fn doctor_every(&self) -> Duration {
        if self.apple == AppleWord::Missing {
            DOCTOR_EVERY_MISSING
        } else {
            DOCTOR_EVERY
        }
    }

    fn doctor(&mut self, word: Option<AppleWord>, now: Timestamp, tz: &TimeZone) -> Vec<Event> {
        self.doctor_out = false;
        let unreachable = self
            .shared
            .snapshot()
            .is_some_and(|s| s.state == ConnState::NoUsbService);
        match word {
            Some(word) if unreachable => self.apple = word,
            _ => return Vec::new(),
        }
        self.tick(now, tz)
    }

    /// The language changed: the last thing said, again, in the new language.
    fn relabel(&mut self, now: Timestamp, tz: &TimeZone) -> Vec<Event> {
        if let Some(down) = &self.down {
            let down = down.retranslated();
            let event = gone(&down);
            self.down = Some(down);
            return vec![event];
        }
        self.view = None;
        self.tick(now, tz)
    }

    /// `State` for a view that differs from the last one sent.
    fn show(&mut self, view: OverviewView) -> Option<Event> {
        if self.view.as_ref() == Some(&view) {
            return None;
        }
        self.view = Some(view.clone());
        self.recovered = true;
        Some(Event::State {
            view: Box::new(view),
        })
    }
}

/// `ServiceGone` for `down`, with what the tray and the sidebar show meanwhile.
pub(crate) fn gone(down: &ServiceDown) -> Event {
    Event::ServiceGone {
        text: down.text.clone(),
        not_in_group: down.not_in_group,
        chrome: views::chrome(None, Some(down)),
    }
}

/// `Command::Toggle`: connect or disconnect, as the last snapshot's wish calls for.
pub(crate) async fn toggle(endpoint: &Endpoint, shared: &Shared) -> ReplyResult {
    match shared.snapshot() {
        Some(snapshot) => {
            crate::requests::request(endpoint, describe::toggle_request(&snapshot)).await
        }
        None => ReplyResult::err(tr("gui.waiting_service", &[])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{connected_snapshot, disconnected_snapshot};
    use cg_ipc::health::IssueCause;
    use cg_ipc::{Check, CheckId};
    use std::time::Duration;

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(1_793_000_000 + seconds).unwrap()
    }

    /// The service unreachable, the OS saying `error`.
    fn unreachable(error: &str) -> ServiceDown {
        ServiceDown::new(DownReason::Unreachable {
            check: Check::new(CheckId::Service, false).with("error", error),
        })
    }

    fn stopped() -> ServiceDown {
        ServiceDown::new(DownReason::Gone)
    }

    fn kinds(events: &[Event]) -> Vec<&'static str> {
        events
            .iter()
            .map(|e| match e {
                Event::State { .. } => "state",
                Event::ServiceGone { .. } => "gone",
                Event::PhonePlugged { .. } => "plugged",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn a_plugged_phone_follows_its_state_and_the_first_snapshot_plugs_nothing() {
        let _g = cg_i18n::lock_for_tests();
        let t0 = Instant::now();
        let mut f = Follower::new(Arc::default());
        let mut s = disconnected_snapshot();
        assert_eq!(
            kinds(&f.snapshot(s.clone(), at(0), &TimeZone::UTC, t0)),
            ["state"]
        );
        s.devices.push("B".into());
        let events = f.snapshot(s.clone(), at(1), &TimeZone::UTC, t0);
        assert_eq!(kinds(&events), ["state", "plugged"]);
        assert_eq!(events[1], Event::PhonePlugged { serial: "B".into() });
        // The same snapshot again: nothing new to say.
        assert!(f.snapshot(s, at(1), &TimeZone::UTC, t0).is_empty());
    }

    #[test]
    fn the_service_going_is_said_once_and_keeps_the_phones_it_saw() {
        let _g = cg_i18n::lock_for_tests();
        let t0 = Instant::now();
        let mut f = Follower::new(Arc::default());
        let s = disconnected_snapshot();
        f.snapshot(s.clone(), at(0), &TimeZone::UTC, t0);
        assert_eq!(kinds(&f.down(stopped())), ["gone"]);
        assert!(f.down(stopped()).is_empty(), "not again on every retry");
        assert_eq!(
            kinds(&f.down(unreachable("busy"))),
            ["gone"],
            "another reason"
        );
        assert!(
            f.tick(at(5), &TimeZone::UTC).is_empty(),
            "no state while away"
        );
        // Back, first listing no iPhones, then the one it had and a new one: the phones seen
        // before the service went are not plugged in again, the new one is; and the same view
        // as before the service went is sent again.
        let none = Snapshot {
            devices: Vec::new(),
            ..s.clone()
        };
        let later = t0 + Duration::from_secs(120);
        assert_eq!(
            kinds(&f.snapshot(none, at(6), &TimeZone::UTC, later)),
            ["state"]
        );
        let more = Snapshot {
            devices: vec![crate::testing::SERIAL.into(), "B".into()],
            ..s
        };
        let events = f.snapshot(more, at(7), &TimeZone::UTC, later);
        assert_eq!(kinds(&events), ["state", "plugged"]);
        assert_eq!(events[1], Event::PhonePlugged { serial: "B".into() });
        assert_eq!(
            kinds(&f.down(stopped())),
            ["gone"],
            "said again after a snapshot"
        );
    }

    /// The service's snapshots while usbmuxd isn't reachable, once it is but lists no iPhone,
    /// and once it lists ours.
    fn no_usb_service() -> Snapshot {
        Snapshot {
            state: cg_ipc::ConnState::NoUsbService,
            devices: Vec::new(),
            ..disconnected_snapshot()
        }
    }

    fn no_phone() -> Snapshot {
        Snapshot {
            state: cg_ipc::ConnState::NoPhone,
            devices: Vec::new(),
            ..disconnected_snapshot()
        }
    }

    fn plugged(f: &mut Follower, snapshot: Snapshot, instant: Instant) -> Vec<Event> {
        f.snapshot(snapshot, at(0), &TimeZone::UTC, instant)
            .into_iter()
            .filter(|e| matches!(e, Event::PhonePlugged { .. }))
            .collect()
    }

    #[test]
    fn a_phone_usbmuxd_finds_once_it_starts_after_the_app_was_not_plugged_in() {
        // W4 checklist i: at sign-in the app starts before Apple Devices' usbmuxd, which then
        // lists no iPhone at first and finds the one plugged in all along about 3 s later.
        let _g = cg_i18n::lock_for_tests();
        let t0 = Instant::now();
        let s = |secs: u64| t0 + Duration::from_secs(secs);
        let mut f = Follower::new(Arc::default());
        assert!(plugged(&mut f, no_usb_service(), s(0)).is_empty());
        assert!(plugged(&mut f, no_usb_service(), s(8)).is_empty());
        assert!(plugged(&mut f, no_phone(), s(9)).is_empty());
        assert!(plugged(&mut f, disconnected_snapshot(), s(12)).is_empty());
        // Or listed at once, in usbmuxd's first list.
        let mut f = Follower::new(Arc::default());
        assert!(plugged(&mut f, no_usb_service(), s(0)).is_empty());
        assert!(plugged(&mut f, disconnected_snapshot(), s(9)).is_empty());
    }

    #[test]
    fn a_phone_that_appears_while_usbmuxd_runs_is_plugged_in() {
        let _g = cg_i18n::lock_for_tests();
        let t0 = Instant::now();
        let s = |secs: u64| t0 + Duration::from_secs(secs);
        // usbmuxd came up after the app and has been running a while; no iPhone, then one.
        let mut f = Follower::new(Arc::default());
        assert!(plugged(&mut f, no_usb_service(), s(0)).is_empty());
        assert!(plugged(&mut f, no_phone(), s(9)).is_empty());
        assert_eq!(
            plugged(&mut f, disconnected_snapshot(), s(40)),
            [Event::PhonePlugged {
                serial: crate::testing::SERIAL.into()
            }]
        );
        // usbmuxd reachable from the start.
        let mut f = Follower::new(Arc::default());
        assert!(plugged(&mut f, no_phone(), s(0)).is_empty());
        assert_eq!(plugged(&mut f, disconnected_snapshot(), s(30)).len(), 1);
    }

    #[test]
    fn usbmuxd_restarting_while_the_phone_stays_plugged_in_plugs_nothing() {
        let _g = cg_i18n::lock_for_tests();
        let t0 = Instant::now();
        let s = |secs: u64| t0 + Duration::from_secs(secs);
        let mut f = Follower::new(Arc::default());
        assert!(plugged(&mut f, connected_snapshot(), s(0)).is_empty());
        // usbmuxd's connection closes: the service drops its phones, then can't reach it
        // again for a minute and a half.
        assert!(plugged(&mut f, no_phone(), s(1)).is_empty());
        assert!(plugged(&mut f, no_usb_service(), s(5)).is_empty());
        assert!(plugged(&mut f, no_usb_service(), s(85)).is_empty());
        // Back, listing nothing at first, then the phone that never left.
        assert!(plugged(&mut f, no_phone(), s(90)).is_empty());
        assert!(plugged(&mut f, disconnected_snapshot(), s(93)).is_empty());
        // A real replug later still counts.
        assert!(plugged(&mut f, no_phone(), s(200)).is_empty());
        assert_eq!(plugged(&mut f, disconnected_snapshot(), s(300)).len(), 1);
    }

    /// The view of the one `State` in `events`.
    fn view_of(events: &[Event]) -> &OverviewView {
        let [Event::State { view }] = events else {
            panic!("{events:?}");
        };
        view
    }

    #[test]
    fn the_doctor_is_asked_while_usbmuxd_is_unreachable_and_apple_devices_is_offered() {
        let _g = cg_i18n::lock_for_tests();
        cg_i18n::set(cg_i18n::Lang::En);
        let t0 = Instant::now();
        let s = |secs: u64| t0 + Duration::from_secs(secs);
        let mut f = Follower::new(Arc::default());
        // usbmuxd answers: nothing to ask.
        f.snapshot(disconnected_snapshot(), at(0), &TimeZone::UTC, s(0));
        assert!(!f.wants_doctor(s(0)));
        // Unreachable: asked at once, and only once while the answer is out.
        let events = f.snapshot(no_usb_service(), at(1), &TimeZone::UTC, s(1));
        assert_eq!(
            view_of(&events).apple_devices,
            None,
            "not before the doctor said"
        );
        assert!(f.wants_doctor(s(1)));
        assert!(!f.wants_doctor(s(2)));
        // The Apple Devices app is installed but not answering: offered, and started.
        let events = f.doctor(Some(AppleWord::Stopped), at(3), &TimeZone::UTC);
        let view = view_of(&events);
        assert_eq!(view.apple_devices, Some(views::apple_devices()));
        assert!(view.start_apple_devices);
        // The same word again changes nothing; ticks keep it.
        assert!(
            f.doctor(Some(AppleWord::Stopped), at(3), &TimeZone::UTC)
                .is_empty()
        );
        assert!(f.tick(at(8), &TimeZone::UTC).is_empty());
        // Asked again a minute after the last time, not before.
        assert!(!f.wants_doctor(s(60)));
        assert!(f.wants_doctor(s(61)));
        // The doctor couldn't be asked: the last word stands.
        assert!(f.doctor(None, at(62), &TimeZone::UTC).is_empty());
        assert!(f.wants_doctor(s(121)));
        // Not the app (iTunes, or uninstalled meanwhile): no button.
        let events = f.doctor(Some(AppleWord::Other), at(122), &TimeZone::UTC);
        assert_eq!(view_of(&events).apple_devices, None);
        assert!(!view_of(&events).start_apple_devices);
    }

    #[test]
    fn without_apple_s_device_service_the_doctor_is_asked_every_ten_minutes() {
        let _g = cg_i18n::lock_for_tests();
        cg_i18n::set(cg_i18n::Lang::En);
        let t0 = Instant::now();
        let s = |secs: u64| t0 + Duration::from_secs(secs);
        let mut f = Follower::new(Arc::default());
        f.snapshot(no_usb_service(), at(0), &TimeZone::UTC, s(0));
        assert!(f.wants_doctor(s(0)));
        let events = f.doctor(Some(AppleWord::Missing), at(1), &TimeZone::UTC);
        assert!(events.is_empty(), "nothing to offer, nothing changed");
        assert!(!f.wants_doctor(s(60)));
        assert!(!f.wants_doctor(s(599)));
        assert!(f.wants_doctor(s(600)));
        // Installed meanwhile: offered, and back to every minute.
        let events = f.doctor(Some(AppleWord::Stopped), at(601), &TimeZone::UTC);
        assert!(view_of(&events).start_apple_devices);
        assert!(!f.wants_doctor(s(659)));
        assert!(f.wants_doctor(s(660)));
        f.doctor(None, at(661), &TimeZone::UTC);
        // usbmuxd answering forgets it all: the next stretch asks at once.
        f.snapshot(no_phone(), at(700), &TimeZone::UTC, s(700));
        f.snapshot(no_usb_service(), at(701), &TimeZone::UTC, s(701));
        assert!(f.wants_doctor(s(701)));
    }

    #[test]
    fn usbmuxd_answering_or_the_service_going_forgets_what_the_doctor_said() {
        let _g = cg_i18n::lock_for_tests();
        cg_i18n::set(cg_i18n::Lang::En);
        let t0 = Instant::now();
        let s = |secs: u64| t0 + Duration::from_secs(secs);
        let mut f = Follower::new(Arc::default());
        f.snapshot(no_usb_service(), at(0), &TimeZone::UTC, s(0));
        assert!(f.wants_doctor(s(0)));
        assert!(
            view_of(&f.doctor(Some(AppleWord::Stopped), at(1), &TimeZone::UTC)).start_apple_devices
        );
        // Apple Devices started: usbmuxd answers, the button goes.
        let events = f.snapshot(no_phone(), at(5), &TimeZone::UTC, s(5));
        assert_eq!(view_of(&events).apple_devices, None);
        assert!(!f.wants_doctor(s(5)));
        // Unreachable again within the minute: not offered until the doctor says so again,
        // and it is asked at once.
        let events = f.snapshot(no_usb_service(), at(10), &TimeZone::UTC, s(10));
        assert_eq!(view_of(&events).apple_devices, None);
        assert!(f.wants_doctor(s(10)));
        // An answer that comes after usbmuxd is back counts for nothing.
        f.snapshot(no_phone(), at(11), &TimeZone::UTC, s(11));
        assert!(
            f.doctor(Some(AppleWord::Stopped), at(12), &TimeZone::UTC)
                .is_empty()
        );
        let events = f.snapshot(no_usb_service(), at(13), &TimeZone::UTC, s(13));
        assert_eq!(view_of(&events).apple_devices, None);
        // The service going forgets it too.
        assert!(f.wants_doctor(s(13)));
        f.doctor(Some(AppleWord::Stopped), at(14), &TimeZone::UTC);
        f.down(stopped());
        assert!(!f.wants_doctor(s(15)), "no snapshot, nothing to ask");
        let events = f.snapshot(no_usb_service(), at(16), &TimeZone::UTC, s(16));
        assert_eq!(view_of(&events).apple_devices, None);
        assert!(f.wants_doctor(s(16)));
    }

    #[test]
    fn the_same_panic_again_is_not_said_again_until_a_state_was_sent() {
        let _g = cg_i18n::lock_for_tests();
        let mut f = Follower::new(Arc::default());
        f.snapshot(connected_snapshot(), at(0), &TimeZone::UTC, Instant::now());
        assert!(std::mem::take(&mut f.recovered), "a State was sent");
        assert_eq!(
            kinds(&f.crashed("boom".into()).into_iter().collect::<Vec<_>>()),
            ["gone"]
        );
        assert!(f.crashed("boom".into()).is_none(), "the same panic again");
        assert!(f.crashed("bang".into()).is_some(), "another panic");
        assert!(!f.recovered);
        // The service seen again: the next panic is said, even the same one.
        f.snapshot(connected_snapshot(), at(1), &TimeZone::UTC, Instant::now());
        assert!(f.recovered);
        assert!(f.crashed("bang".into()).is_some());
    }

    #[test]
    fn after_a_crash_another_reason_for_the_service_being_away_is_said() {
        let _g = cg_i18n::lock_for_tests();
        let mut f = Follower::new(Arc::default());
        f.snapshot(connected_snapshot(), at(0), &TimeZone::UTC, Instant::now());
        assert!(f.crashed("boom".into()).is_some());
        // The retry finds the service stopped: a new reason, said.
        let events = f.down(stopped());
        let [Event::ServiceGone { text, .. }] = &events[..] else {
            panic!("{events:?}");
        };
        assert_eq!(*text, stopped().text);
        assert!(f.down(stopped()).is_empty(), "and only once");
        // And the same panic after that is a new reason again.
        assert!(f.crashed("boom".into()).is_some());
    }

    #[test]
    fn a_tick_sends_the_view_only_when_time_changed_it() {
        let _g = cg_i18n::lock_for_tests();
        cg_i18n::set(cg_i18n::Lang::En);
        let t0 = Instant::now();
        let mut f = Follower::new(Arc::default());
        let mut s = connected_snapshot();
        s.health.cause = Some(IssueCause::PhoneNetwork);
        s.health.since = Some(at(0));
        f.snapshot(s, at(0), &TimeZone::UTC, t0);
        assert!(f.tick(at(0), &TimeZone::UTC).is_empty());
        // The issue's duration in the health line moves on.
        assert_eq!(kinds(&f.tick(at(5), &TimeZone::UTC)), ["state"]);
        assert!(f.tick(at(5), &TimeZone::UTC).is_empty());
        // Without an issue time changes nothing on the page.
        let mut f = Follower::new(Arc::default());
        f.snapshot(connected_snapshot(), at(0), &TimeZone::UTC, t0);
        assert!(f.tick(at(600), &TimeZone::UTC).is_empty());
    }

    #[test]
    fn os_detail_that_alternates_is_not_a_new_reason() {
        let _g = cg_i18n::lock_for_tests();
        let mut f = Follower::new(Arc::default());
        let mut gone = 0;
        for retry in 0..6 {
            let detail = if retry % 2 == 0 {
                "All pipe instances are busy."
            } else {
                "The system cannot find the file specified."
            };
            gone += f.down(unreachable(detail)).len();
        }
        assert_eq!(gone, 1);
        // Not in the group is another reason, and its own dot.
        let events = f.down(ServiceDown::new(DownReason::NotInGroup));
        let [
            Event::ServiceGone {
                not_in_group,
                chrome,
                ..
            },
        ] = &events[..]
        else {
            panic!("{events:?}");
        };
        assert!(*not_in_group);
        assert_eq!(chrome.badges.settings, ui::Badge::Warning);
    }

    #[test]
    fn service_gone_carries_the_chrome_for_its_reason() {
        let _g = cg_i18n::lock_for_tests();
        let mut f = Follower::new(Arc::default());
        let down = stopped();
        let events = f.down(down.clone());
        let [Event::ServiceGone { text, chrome, .. }] = &events[..] else {
            panic!("{events:?}");
        };
        assert_eq!(*text, down.text);
        assert_eq!(*chrome, views::chrome(None, Some(&down)));
        assert_eq!(chrome.tray.title, down.text);
    }

    #[test]
    fn a_new_language_says_the_last_thing_again() {
        let _g = cg_i18n::lock_for_tests();
        let t0 = Instant::now();
        cg_i18n::set(cg_i18n::Lang::En);
        let shared = Arc::<Shared>::default();
        let mut f = Follower::new(shared.clone());
        f.snapshot(connected_snapshot(), at(0), &TimeZone::UTC, t0);
        cg_i18n::set(cg_i18n::Lang::ZhCn);
        let events = f.relabel(at(0), &TimeZone::UTC);
        let [Event::State { view }] = &events[..] else {
            panic!("{events:?}");
        };
        assert_eq!(view.button_label, tr("gui.disconnect_long", &[]));
        // Even when nothing on the page reads differently, the State is sent again.
        assert_eq!(kinds(&f.relabel(at(0), &TimeZone::UTC)), ["state"]);
        // While the service is away, ServiceGone is said again in the new language.
        cg_i18n::set(cg_i18n::Lang::En);
        f.down(stopped());
        cg_i18n::set(cg_i18n::Lang::ZhCn);
        let events = f.relabel(at(1), &TimeZone::UTC);
        let [Event::ServiceGone { text, chrome, .. }] = &events[..] else {
            panic!("{events:?}");
        };
        assert_eq!(*text, tr("gui.service_gone", &[]));
        assert_eq!(chrome.menu[2].label, tr("tray.connect", &[]));
        assert!(shared.snapshot().is_none());
        cg_i18n::set(cg_i18n::Lang::En);
    }

    #[test]
    fn the_snapshot_is_kept_in_one_place() {
        let _g = cg_i18n::lock_for_tests();
        let shared = Arc::<Shared>::default();
        let mut f = Follower::new(shared.clone());
        f.snapshot(connected_snapshot(), at(0), &TimeZone::UTC, Instant::now());
        assert_eq!(shared.snapshot(), Some(connected_snapshot()));
        f.down(stopped());
        assert_eq!(shared.snapshot(), None);
    }

    /// A runtime that reaches no service, and what it says.
    fn offline_runtime() -> (
        crate::runtime::Runtime,
        Arc<std::sync::Mutex<Vec<Event>>>,
        tempfile::TempDir,
    ) {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let endpoint = Endpoint::Unix(dir.path().join("nobody.sock"));
        #[cfg(windows)]
        let endpoint = Endpoint::Pipe(format!(
            "{}ffi-unit-nobody-{}",
            cg_ipc::TEST_PIPE_PREFIX,
            std::process::id()
        ));
        let config = crate::runtime::Config {
            endpoint,
            prefs_path: dir.path().join("prefs.json"),
            history_path: dir.path().join("speedtests.json"),
            download_dir: None,
            geoip_dir: dir.path().join("GeoIP"),
            retry: std::time::Duration::from_millis(50),
            tick: std::time::Duration::from_millis(50),
            ..crate::runtime::Config::production()
        };
        let events: Arc<std::sync::Mutex<Vec<Event>>> = Arc::default();
        let kept = events.clone();
        let rt =
            crate::runtime::Runtime::start(config, Box::new(move |e| kept.lock().unwrap().push(e)));
        (rt, events, dir)
    }

    fn wait_until(events: &std::sync::Mutex<Vec<Event>>, pred: impl Fn(&[Event]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !pred(&events.lock().unwrap()) {
            assert!(Instant::now() < deadline, "{:#?}", events.lock().unwrap());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_panicking_subscription_is_a_fault_then_follows_again_by_itself() {
        let _g = cg_i18n::lock_for_tests();
        let (rt, events, _dir) = offline_runtime();
        let shared = rt.shared();
        // A snapshot from before (as if the service had been there): the panic drops it.
        shared.keep(Some(connected_snapshot()));
        shared.panic_left.store(1, Ordering::SeqCst);
        rt.send(crate::api::Command::Subscribe);
        wait_until(&events, |e| {
            e.iter()
                .any(|e| matches!(e, Event::ServiceGone { text, .. } if text.contains("panic")))
        });
        assert_eq!(
            shared.snapshot(),
            None,
            "a panicked subscription keeps no snapshot"
        );
        {
            let events = events.lock().unwrap();
            let said: Vec<&Event> = events
                .iter()
                .filter(|e| matches!(e, Event::Fault { .. } | Event::ServiceGone { .. }))
                .collect();
            assert!(
                matches!(&said[..2], [Event::Fault { message }, Event::ServiceGone { text, .. }]
                    if message.contains("panic")
                        && *text == tr("reason.internal", &[("detail", message)])),
                "{events:#?}"
            );
        }
        // Still subscribed: after `retry` the (missing) service is followed again, and the
        // real reason is said.
        assert!(shared.subscribed.load(Ordering::SeqCst));
        wait_until(&events, |e| {
            e.iter()
                .any(|e| matches!(e, Event::ServiceGone { text, .. } if !text.contains("panic")))
        });
        rt.shutdown();
    }

    fn wireless_on() -> Snapshot {
        let mut s = disconnected_snapshot();
        s.settings.wireless_enabled = true;
        s
    }

    fn paired(password: &str) -> cg_ipc::wireless::WirelessInfo {
        cg_ipc::wireless::WirelessInfo {
            available: Some(true),
            unavailable: None,
            ssid: "CellGlide-AB12".into(),
            passphrase: password.into(),
            paired: vec![cg_ipc::wireless::PairedPhone {
                peer_id: "A1".into(),
                name: "Anna's iPhone".into(),
                method: cg_ipc::wireless::PairingMethod::Code,
                stale: false,
                created_at: 1,
            }],
        }
    }

    fn paired_count(events: &[Event]) -> Option<usize> {
        events.iter().find_map(|e| match e {
            Event::State { view } => Some(view.settings.wireless.paired.len()),
            _ => None,
        })
    }

    #[test]
    fn the_paired_iphones_are_asked_for_only_while_the_switch_is_on() {
        let _g = cg_i18n::lock_for_tests();
        let t0 = Instant::now();
        let mut f = Follower::new(Arc::default());
        assert_eq!(f.wants_wireless_info(), None, "no snapshot yet");
        f.snapshot(disconnected_snapshot(), at(0), &TimeZone::UTC, t0);
        assert_eq!(f.wants_wireless_info(), None, "the switch is off");
        f.snapshot(wireless_on(), at(1), &TimeZone::UTC, t0);
        let ask = f.wants_wireless_info().expect("asked once it is on");
        assert_eq!(
            f.wants_wireless_info(),
            None,
            "not again for the same state"
        );
        let events = f.wireless_info(ask, Some(paired("test-pass-0000")), at(2), &TimeZone::UTC);
        assert_eq!(paired_count(&events), Some(1));
        // The password is not kept.
        assert_eq!(f.info.as_ref().map(|i| i.passphrase.as_str()), Some(""));
        // A new phase asks again (a pairing may have been saved or gone stale).
        let mut s = wireless_on();
        s.wireless = Some(cg_ipc::wireless::WirelessStatus {
            phase: cg_ipc::wireless::WirelessPhaseView::Connecting,
            ssid: None,
            weak: false,
            name_clash: false,
            last_error: None,
            hint: None,
        });
        f.snapshot(s.clone(), at(3), &TimeZone::UTC, t0);
        assert!(f.wants_wireless_info().is_some());
        // A command that changed the list asks again.
        f.wireless_changed();
        assert!(f.wants_wireless_info().is_some());
        // So does the service coming back.
        f.down(stopped());
        f.snapshot(s, at(4), &TimeZone::UTC, t0);
        assert!(f.wants_wireless_info().is_some());
    }

    #[test]
    fn only_the_last_asks_answer_counts() {
        let _g = cg_i18n::lock_for_tests();
        let t0 = Instant::now();
        let mut f = Follower::new(Arc::default());
        f.snapshot(wireless_on(), at(0), &TimeZone::UTC, t0);
        let first = f.wants_wireless_info().unwrap();
        f.wireless_changed();
        let second = f.wants_wireless_info().unwrap();
        // The older answer comes late: dropped.
        assert!(
            f.wireless_info(first, Some(paired("x")), at(1), &TimeZone::UTC)
                .is_empty()
        );
        assert_eq!(f.info, None);
        // An ask that failed leaves the list as it was.
        assert!(
            f.wireless_info(second, None, at(2), &TimeZone::UTC)
                .is_empty()
        );
        let events = f.wireless_info(second, Some(paired("x")), at(3), &TimeZone::UTC);
        assert_eq!(paired_count(&events), Some(1));
    }
}
