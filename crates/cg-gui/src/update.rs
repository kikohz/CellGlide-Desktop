//! The update reminder: what the last check found, when the next is due, and the dialog with the
//! command that upgrades. A check is one GET of `/linux/latest.json` from `pkg.cellglide.com`,
//! made by this (the user's) process with only the User-Agent; nothing is downloaded or
//! installed, and no network setting is touched. The words are shared with Windows
//! (`cg_tools::update`).
//!
//! One check runs at a time: a press on "Check for Updates" while an automatic one is out takes
//! it over. A failed automatic check shows nothing.

use crate::effect::{AfterMsg, Effect};
use crate::widgets::kit::{self, SEMIBOLD};
use cg_i18n::tr;
use cg_tools::https::Target;
use cg_tools::update::{
    self, Installer, Latest, RETRY, Record, UpdateDialogView, UpdatePhase, UpdateView, is_newer,
    update_target,
};
use iced::widget::{button, column, row, space, text};
use iced::{Alignment, Element, Font, Length};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How often the app looks whether a check is due; the first look is this long after the start.
/// The day between checks is measured by the clock, so time asleep counts.
pub const LOOK: Duration = update::FIRST_DELAY;

/// `CELLGLIDE_UPDATE_BASE` points the check at a local fake; anything but a loopback address is
/// ignored (`cg_tools::update::update_target`).
const BASE_VARIABLE: &str = "CELLGLIDE_UPDATE_BASE";

#[derive(Debug)]
pub struct State {
    phase: UpdatePhase,
    /// What `update.json` holds (or will once written).
    record: Record,
    path: PathBuf,
    target: Target,
    installer: Installer,
    /// The check that is out; `true` when the user asked for it.
    checking: Option<bool>,
    /// No automatic check before this, after one failed.
    retry_at: Option<Instant>,
    /// The dialog is on screen.
    open: bool,
    copied: bool,
}

impl Default for State {
    fn default() -> State {
        State {
            phase: UpdatePhase::Unknown,
            record: Record::default(),
            path: PathBuf::new(),
            target: update_target(None),
            installer: Installer::Apt,
            checking: None,
            retry_at: None,
            open: false,
            copied: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// Every [`LOOK`]: check if one is due.
    Look(Instant),
    /// "Check for Updates".
    Check,
    /// The check that was out ended; `None` when it failed.
    Checked(Option<Latest>),
    Open,
    Close,
    /// Don't remind of this version again.
    Skip,
    Copy,
    /// "Copied" turns back into "Copy".
    CopiedEnd,
    Link(String),
}

impl Msg {
    /// Something the user pressed, rather than a timer or a result.
    pub fn is_press(&self) -> bool {
        !matches!(self, Msg::Look(_) | Msg::Checked(_) | Msg::CopiedEnd)
    }
}

impl State {
    /// From the record of the last check: a release already found shows at once.
    pub fn load(config_home: &Path) -> State {
        let path = config_home.join("cellglide").join("update.json");
        let record = update::load(&path);
        State {
            phase: if record.latest.is_some() {
                UpdatePhase::Available
            } else {
                UpdatePhase::Unknown
            },
            record,
            path,
            target: update_target(std::env::var(BASE_VARIABLE).ok().as_deref()),
            installer: Installer::detect(Path::new("/")),
            ..State::default()
        }
    }

    /// What to show now; `auto` is the "check automatically" switch.
    pub fn view(&self, auto: bool) -> UpdateView {
        update::update(
            self.phase,
            self.record.latest.as_ref(),
            VERSION,
            self.record.skipped.as_deref(),
            auto,
            self.installer,
        )
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    fn known_newer(&self) -> Option<&Latest> {
        self.record
            .latest
            .as_ref()
            .filter(|latest| is_newer(&latest.version, VERSION))
    }

    fn save(&self) -> Effect {
        Effect::SaveUpdate(self.path.clone(), self.record.clone())
    }

    fn check_due(&self, now: Instant, clock: SystemTime) -> bool {
        self.checking.is_none()
            && self.retry_at.is_none_or(|at| now >= at)
            && update::wait(&self.record, clock).is_zero()
    }

    fn checked(&mut self, result: Option<Latest>, auto: bool, now: Instant, clock: SystemTime) {
        let asked = self.checking.take().unwrap_or(false);
        let Some(latest) = result else {
            self.retry_at = Some(now + RETRY);
            if asked {
                self.phase = UpdatePhase::Failed;
            }
            return;
        };
        self.retry_at = None;
        self.phase = if is_newer(&latest.version, VERSION) {
            UpdatePhase::Available
        } else {
            UpdatePhase::Current
        };
        self.record.latest = Some(latest);
        self.record.checked_at = Some(
            clock
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        );
        if self.known_newer().is_none() {
            self.open = false;
        } else if asked && !auto {
            // With the reminders off, a release found by hand is shown right there.
            self.open = true;
        }
    }

    pub fn update(&mut self, message: Msg, auto: bool) -> Effect {
        self.update_at(message, auto, Instant::now(), SystemTime::now())
    }

    fn update_at(&mut self, message: Msg, auto: bool, now: Instant, clock: SystemTime) -> Effect {
        match message {
            Msg::Look(_) if auto && self.check_due(now, clock) => {
                self.checking = Some(false);
                Effect::CheckUpdate(self.target.clone())
            }
            Msg::Look(_) => Effect::None,
            Msg::Check => {
                self.phase = UpdatePhase::Checking;
                if self.checking.replace(true).is_some() {
                    return Effect::None;
                }
                Effect::CheckUpdate(self.target.clone())
            }
            Msg::Checked(result) => {
                let found = result.is_some();
                self.checked(result, auto, now, clock);
                if found { self.save() } else { Effect::None }
            }
            Msg::Open => {
                self.open = self.known_newer().is_some();
                // The repository may have been set up since the start.
                self.installer = Installer::detect(Path::new("/"));
                Effect::None
            }
            Msg::Close => {
                self.open = false;
                Effect::None
            }
            Msg::Skip => {
                self.open = false;
                let Some(version) = self.known_newer().map(|latest| latest.version.clone()) else {
                    return Effect::None;
                };
                self.record.skipped = Some(version);
                self.save()
            }
            Msg::Copy => {
                self.copied = true;
                Effect::Batch(vec![
                    Effect::Copy(self.installer.command().into()),
                    Effect::After(Duration::from_secs(2), AfterMsg::UpdateCopied),
                ])
            }
            Msg::CopiedEnd => {
                self.copied = false;
                Effect::None
            }
            Msg::Link(url) => Effect::OpenUrl(url),
        }
    }

    /// `page` with the dialog over it, while it is open.
    pub fn over<'a, M: Clone + 'a>(
        &self,
        page: Element<'a, M>,
        wrap: fn(Msg) -> M,
    ) -> Element<'a, M> {
        // The dialog doesn't depend on the switch: only the reminders do.
        match self.view(true).dialog.filter(|_| self.open) {
            Some(view) => kit::overlay(page, self.dialog(view).map(wrap), 560.0),
            None => page,
        }
    }

    fn dialog<'a>(&self, view: UpdateDialogView) -> Element<'a, Msg> {
        let small = |label: String| button(text(label).size(13));
        let copy = if self.copied {
            tr("common.copied", &[])
        } else {
            view.copy
        };
        let skipped = self
            .known_newer()
            .is_some_and(|latest| self.record.skipped.as_ref() == Some(&latest.version));
        let mut buttons = row![
            small(view.changelog_label)
                .on_press(Msg::Link(view.changelog_url))
                .style(button::secondary),
            small(view.download_label)
                .on_press(Msg::Link(view.download_url))
                .style(button::secondary),
            space::horizontal(),
        ]
        .spacing(8);
        if !skipped {
            buttons = buttons.push(
                small(view.skip)
                    .on_press(Msg::Skip)
                    .style(button::secondary),
            );
        }
        column![
            text(view.title).size(16).font(SEMIBOLD),
            text(view.body).size(13),
            row![
                kit::field(text(view.command).font(Font::MONOSPACE).size(12)),
                small(copy).on_press(Msg::Copy),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            kit::secondary(view.note),
            buttons.push(small(view.close).on_press(Msg::Close)),
        ]
        .spacing(14)
        .width(Length::Fill)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 3600);

    fn latest(version: &str) -> Latest {
        Latest {
            version: version.into(),
            test_build: false,
        }
    }

    fn found() -> State {
        State {
            phase: UpdatePhase::Available,
            record: Record {
                latest: Some(latest("99.0.0")),
                ..Record::default()
            },
            ..State::default()
        }
    }

    fn is_check(effect: &Effect) -> bool {
        matches!(effect, Effect::CheckUpdate(_))
    }

    #[test]
    fn a_check_is_made_once_a_day_and_an_hour_after_a_failure() {
        let (t0, c0) = (Instant::now(), SystemTime::now());
        let hour = Duration::from_secs(3600);
        let mut state = State::default();
        let look = |state: &mut State, after: Duration| {
            is_check(&state.update_at(Msg::Look(t0), true, t0 + after, c0 + after))
        };
        assert!(look(&mut state, LOOK));
        // One at a time.
        assert!(!look(&mut state, LOOK * 2));
        // Failed: nothing shown or saved, and an hour's pause.
        let effect = state.update_at(Msg::Checked(None), true, t0, c0);
        assert_eq!(effect, Effect::None);
        assert_eq!(state.view(true).about, "");
        assert!(!look(&mut state, hour - LOOK));
        assert!(look(&mut state, hour));
        // Succeeded: saved, and quiet for a day.
        let effect = state.update_at(Msg::Checked(Some(latest("99.0.0"))), true, t0, c0);
        let Effect::SaveUpdate(_, record) = effect else {
            panic!("{effect:?}");
        };
        assert_eq!(record.latest, Some(latest("99.0.0")));
        assert!(record.checked_at.is_some());
        assert!(!look(&mut state, DAY - hour));
        assert!(look(&mut state, DAY + LOOK));
    }

    #[test]
    fn the_switch_stops_automatic_checks_and_reminders_only() {
        let mut state = State::default();
        let look = Msg::Look(Instant::now());
        assert_eq!(state.update(look, false), Effect::None);
        assert!(is_check(&state.update(Msg::Check, false)));
        assert_eq!(state.view(false).phase, UpdatePhase::Checking);
        let _ = state.update(Msg::Checked(Some(latest("99.0.0"))), false);
        // Found by hand: the dialog opens at once, and About names it.
        assert!(state.is_open());
        let view = state.view(false);
        assert_eq!((view.banner, view.tray), (None, None));
        assert!(view.about.contains("99.0.0"));
        // With the switch on, the reminders show and nothing pops up.
        let mut state = State::default();
        let _ = state.update(Msg::Check, true);
        let _ = state.update(Msg::Checked(Some(latest("99.0.0"))), true);
        assert!(!state.is_open());
        let view = state.view(true);
        assert!(view.banner.is_some() && view.tray.is_some());
    }

    #[test]
    fn a_press_takes_over_the_automatic_check() {
        let mut state = State::default();
        assert!(is_check(&state.update(Msg::Look(Instant::now()), true)));
        // No second request, but the failure is now the user's to see.
        assert_eq!(state.update(Msg::Check, true), Effect::None);
        let _ = state.update(Msg::Checked(None), true);
        assert_eq!(state.view(true).phase, UpdatePhase::Failed);
    }

    #[test]
    fn a_skipped_version_stays_quiet_until_a_newer_one() {
        let mut state = found();
        let _ = state.update(Msg::Open, true);
        assert!(state.is_open());
        let effect = state.update(Msg::Skip, true);
        let Effect::SaveUpdate(_, record) = effect else {
            panic!("{effect:?}");
        };
        assert_eq!(record.skipped.as_deref(), Some("99.0.0"));
        assert!(!state.is_open());
        assert_eq!(state.view(true).banner, None);
        assert!(state.view(true).about.contains("99.0.0"));
        let _ = state.update(Msg::Checked(Some(latest("99.0.1"))), true);
        assert!(state.view(true).banner.is_some());
    }

    #[test]
    fn nothing_opens_without_a_newer_release() {
        let mut state = State::default();
        let _ = state.update(Msg::Open, true);
        assert!(!state.is_open());
        assert_eq!(state.update(Msg::Skip, true), Effect::None);
        // An open dialog goes away for good when a check finds this build current.
        let mut state = found();
        let _ = state.update(Msg::Open, true);
        let _ = state.update(Msg::Checked(Some(latest(VERSION))), true);
        assert!(!state.is_open());
        assert_eq!(state.view(true).phase, UpdatePhase::Current);
    }

    #[test]
    fn the_saved_record_shows_at_the_next_start() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(State::load(home.path()).view(true).banner, None);
        let mut state = State::load(home.path());
        let effect = state.update(Msg::Checked(Some(latest("99.0.0"))), true);
        let Effect::SaveUpdate(path, record) = effect else {
            panic!("{effect:?}");
        };
        assert_eq!(path, home.path().join("cellglide/update.json"));
        update::save(&path, &record).unwrap();
        assert!(State::load(home.path()).view(true).banner.is_some());
    }

    #[test]
    fn copy_takes_the_command_shown() {
        let mut state = found();
        let command = state.view(true).dialog.unwrap().command;
        assert_eq!(
            state.update(Msg::Copy, true),
            Effect::Batch(vec![
                Effect::Copy(command),
                Effect::After(Duration::from_secs(2), AfterMsg::UpdateCopied),
            ])
        );
        let _ = state.over(iced::widget::Column::new().into(), |m| m);
        let _ = state.update(Msg::Open, true);
        let _ = state.over(iced::widget::Column::new().into(), |m| m);
    }
}
