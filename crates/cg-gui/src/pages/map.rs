//! The destination map page, after the Windows `MapPage` (and the Mac's): the globe with its
//! legend, and beside it the exit, the services moving data (or every one, in grey, while nothing
//! is) and DB-IP's credit. What it shows comes from `cg_tools::map`, which both apps share; while
//! the page is open, [`updates`] keeps it current (the app subscribes to it). Hovering a row
//! brings its place forward on the globe; clicking it turns the globe there.

use super::Ctx;
use crate::effect::Effect;
use crate::widgets::globe::{self, DragMsg, Globe, Spin};
use crate::widgets::kit::{self, SEMIBOLD, ToneColor};
use cg_i18n::tr;
use cg_ipc::Endpoint;
use cg_tools::map::{GlobeData, MapPhase, MapState, MapView, PlaceRowView, Source};
use futures::{FutureExt, Stream};
use iced::widget::{
    button, center, column, container, mouse_area, progress_bar, row, rule, space, text,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Theme};
use jiff::tz::TimeZone;
use std::panic::AssertUnwindSafe;
use std::time::{Duration, Instant};

/// How large the globe is, as on Windows.
const GLOBE: f32 = 300.0;
/// How often the globe moves: 30 frames a second, as globe.js.
pub const FRAME: Duration = Duration::from_millis(33);
/// The page is wider than the others, to fit the globe beside the list.
const WIDTH: f32 = 860.0;

/// No data yet: the globe still turns.
static NOTHING: GlobeData = GlobeData {
    exits: Vec::new(),
    places: Vec::new(),
};

#[derive(Debug)]
pub struct State {
    /// The last page `cg_tools::map` sent; `None` until the first, after the page opens.
    view: Option<MapView>,
    /// Which run of [`updates`] the app subscribes to: Try Again starts another.
    pub run: u64,
    hovered: Option<String>,
    spin: Spin,
    /// The last frame's time.
    now: Instant,
    /// Where the flowing data's clock starts.
    epoch: Instant,
}

impl Default for State {
    fn default() -> State {
        let now = Instant::now();
        State {
            view: None,
            run: 0,
            hovered: None,
            spin: Spin::new(now),
            now,
            epoch: now,
        }
    }
}

impl State {
    /// The page was opened: it starts over, as the Windows page does on `MapStart` (no rates
    /// carried over, and nothing shown from the last time until the first refresh).
    pub fn entered(&mut self, now: Instant) {
        self.view = None;
        self.hovered = None;
        self.spin = Spin::new(now);
        self.now = now;
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    View(Box<MapView>),
    Retry,
    /// A row's place under the pointer, or none.
    Hover(Option<String>),
    /// A row was clicked: turn to its place.
    Focus(String),
    Drag(DragMsg),
    Frame(Instant),
    OpenCredit,
}

pub fn update(state: &mut State, message: Msg, _ctx: &Ctx) -> Effect {
    match message {
        Msg::View(view) => {
            state.spin.follow(&view.globe, state.now);
            // A place that went away is no longer highlighted.
            if let Some(id) = &state.hovered
                && !view.rows.iter().any(|r| &r.id == id)
            {
                state.hovered = None;
            }
            state.view = Some(*view);
        }
        Msg::Retry => {
            state.run += 1;
            state.view = None;
        }
        Msg::Hover(id) => state.hovered = id,
        Msg::Focus(id) => {
            if let Some(place) = state
                .view
                .as_ref()
                .and_then(|v| v.globe.places.iter().find(|p| p.id == id))
            {
                state.spin.focus(place, state.now);
            }
        }
        Msg::Drag(DragMsg::Press(at)) => state.spin.press(at, state.now),
        Msg::Drag(DragMsg::Move(at)) => state.spin.drag_to(at),
        Msg::Drag(DragMsg::Release) => state.spin.release(state.now),
        Msg::Frame(now) => state.now = now,
        Msg::OpenCredit => {
            if let Some(view) = &state.view {
                return Effect::OpenUrl(view.credit_url.clone());
            }
        }
    }
    Effect::None
}

/// The page kept current while the app subscribes (the page is open); `run` only tells runs
/// apart. A panic in the run shows `Failed`, with its Try Again, rather than the last frame.
pub fn updates(_run: &u64) -> impl Stream<Item = Msg> + use<> {
    iced::stream::channel(16, async move |output| {
        let source = Source {
            endpoint: Endpoint::system(),
            target: cg_tools::map::geoip_target(),
            dir: cg_tools::map::geoip_dir(),
        };
        let show = |view: MapView| {
            // A full queue drops this one; the next comes two seconds later.
            let _ = output.clone().try_send(Msg::View(Box::new(view)));
        };
        let ran = AssertUnwindSafe(cg_tools::map::run(&source, show))
            .catch_unwind()
            .await;
        if ran.is_err() {
            let failed = cg_tools::map::map(MapState::Failed, &TimeZone::system());
            let _ = output.clone().try_send(Msg::View(Box::new(failed)));
        }
        // The run ended (no database): the page stays as it is until Try Again or it closes.
        std::future::pending::<()>().await;
    })
}

pub fn view<'a>(state: &'a State, _ctx: &Ctx<'a>) -> Element<'a, Msg> {
    let view = state.view.as_ref();
    let title = view.map_or_else(|| tr("map.title", &[]), |v| v.title.clone());
    let (phi, theta) = state.spin.angles(state.now);
    let globe = Globe {
        data: view.map_or(&NOTHING, |v| &v.globe),
        highlighted: state.hovered.as_deref(),
        phi,
        theta,
        seconds: state
            .now
            .saturating_duration_since(state.epoch)
            .as_secs_f64(),
    };
    let legend = row![
        container(space())
            .width(16)
            .height(2)
            .style(|_: &Theme| container::Style {
                background: Some(Background::Color(kit::Tone::Blue.color())),
                border: Border {
                    radius: 1.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            }),
        kit::secondary("iPhone").size(11),
    ]
    .spacing(5)
    .align_y(Alignment::Center);
    let globe_block = column![globe::view(globe, GLOBE).map(Msg::Drag), legend]
        .spacing(10)
        .align_x(Alignment::Center)
        .width(GLOBE);
    let body = row![globe_block, details(state, view)].spacing(24);
    kit::page_width(title, body, WIDTH)
}

/// The exit, the services (or a sentence in their place) and the credit.
fn details<'a>(state: &'a State, view: Option<&'a MapView>) -> Element<'a, Msg> {
    let heading = |s: &str| kit::secondary(s.to_string()).size(11).font(SEMIBOLD);
    let mut exits = column![heading(
        &view.map_or_else(|| tr("map.exits", &[]), |v| v.exits_title.clone())
    )]
    .spacing(7);
    let rows: Vec<(String, Option<String>)> = view.map_or_else(
        || vec![("iPhone".to_string(), None)],
        |v| {
            v.exits
                .iter()
                .map(|e| (e.label.clone(), e.location.clone()))
                .collect()
        },
    );
    for (label, location) in rows {
        exits = exits.push(
            row![
                text(label).size(13),
                space::horizontal(),
                kit::secondary(location.unwrap_or_else(|| "—".into())).size(13),
            ]
            .align_y(Alignment::Center),
        );
    }
    if let Some(v) = view
        && (v.idle_note.is_some() || v.since_note.is_some())
    {
        let mut notes = column![].spacing(2);
        if let Some(idle) = &v.idle_note {
            notes = notes.push(text(idle.clone()).size(13));
        }
        if let Some(since) = &v.since_note {
            notes = notes.push(kit::secondary(since.clone()));
        }
        exits = exits.push(container(notes).padding([8, 10]).width(Length::Fill).style(
            |theme: &Theme| {
                container::Style {
                    background: Some(Background::Color(
                        theme
                            .extended_palette()
                            .background
                            .weak
                            .color
                            .scale_alpha(0.6),
                    )),
                    border: Border {
                        radius: 8.0.into(),
                        ..Border::default()
                    },
                    ..container::Style::default()
                }
            },
        ));
    }
    let mut body = column![container(exits).padding([2, 8]), rule::horizontal(1)].spacing(10);

    match view {
        Some(v) if matches!(v.phase, MapPhase::Live | MapPhase::Idle) => {
            let count = v.rows.len().to_string();
            body = body.push(
                container(row![
                    heading(&v.services_title),
                    space::horizontal(),
                    heading(&count)
                ])
                .padding([0, 8]),
            );
            let mut list = column![].spacing(2);
            for r in &v.rows {
                list = list.push(place_row(r, state.hovered.as_deref() == Some(&r.id)));
            }
            body = body.push(list);
        }
        Some(v) => body = body.push(message(v)),
        None => body = body.push(space().height(160)),
    }

    if let Some(v) = view {
        body = body.push(rule::horizontal(1)).push(
            button(text(v.credit.clone()).size(11))
                .padding([0, 8])
                .style(|theme: &Theme, status| button::Style {
                    text_color: match status {
                        button::Status::Hovered | button::Status::Pressed => {
                            theme.extended_palette().primary.strong.color
                        }
                        _ => theme.extended_palette().primary.base.color,
                    },
                    ..button::Style::default()
                })
                .on_press(Msg::OpenCredit),
        );
    }
    body.width(Length::Fill).into()
}

/// Loading, failed, not connected, empty, no access: a sentence in the list's place.
fn message(v: &MapView) -> Element<'_, Msg> {
    let mut block = column![].spacing(8).align_x(Alignment::Center);
    if let Some(progress) = v.progress {
        block = block.push(container(progress_bar(0.0..=1.0, progress).girth(4)).width(160));
    }
    if let Some(message) = &v.message {
        block = block.push(text(message.clone()).size(15).font(SEMIBOLD).center());
    }
    if let Some(detail) = &v.detail {
        block =
            block.push(container(kit::secondary(detail.clone()).size(13).center()).max_width(300));
    }
    if let Some(retry) = &v.retry {
        block = block.push(button(text(retry.clone()).size(13)).on_press(Msg::Retry));
    }
    container(center(block).height(Length::Shrink))
        .padding(20)
        .height(Length::Shrink)
        .width(Length::Fill)
        .into()
}

/// One service in one region: hovering it brings its place forward, clicking turns the globe there.
fn place_row(r: &PlaceRowView, hovered: bool) -> Element<'_, Msg> {
    let badge = container(
        text(r.monogram.clone())
            .size(11)
            .font(SEMIBOLD)
            .color(Color::WHITE),
    )
    .center(28)
    .style({
        let color = hex(&r.color);
        move |_: &Theme| container::Style {
            background: Some(Background::Color(color)),
            border: Border {
                radius: 14.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        }
    });
    let names = column![
        text(r.service.clone())
            .size(13)
            .wrapping(text::Wrapping::None),
        kit::secondary(r.subtitle.clone())
            .size(11)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(1)
    .width(Length::Fill)
    .clip(true);
    // Idle (every place, in grey): the total fainter, as the Mac's tertiary.
    let active = r.active;
    let bytes = text(r.bytes_text.clone())
        .size(13)
        .style(move |theme: &Theme| {
            let faint = if active { 0.6 } else { 0.35 };
            text::Style {
                color: Some(theme.palette().text.scale_alpha(faint)),
            }
        });
    let content = row![badge, names, bytes]
        .spacing(10)
        .align_y(Alignment::Center);
    let row_button = button(content)
        .padding([6, 8])
        .width(Length::Fill)
        .style(move |theme: &Theme, status| {
            let lit =
                hovered || matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: lit.then(|| {
                    Background::Color(
                        theme
                            .extended_palette()
                            .background
                            .weak
                            .color
                            .scale_alpha(0.6),
                    )
                }),
                text_color: theme.palette().text,
                border: Border {
                    radius: 7.0.into(),
                    ..Border::default()
                },
                ..button::Style::default()
            }
        })
        .on_press(Msg::Focus(r.id.clone()));
    mouse_area(row_button)
        .on_enter(Msg::Hover(Some(r.id.clone())))
        .on_exit(Msg::Hover(None))
        .into()
}

/// `#rrggbb`; grey for anything else.
fn hex(color: &str) -> Color {
    color
        .strip_prefix('#')
        .filter(|h| h.len() == 6)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .map_or(Color::from_rgb8(0x8e, 0x8e, 0x93), |v| {
            Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_tools::map::{ExitRowView, GlobeExit, GlobePlace};

    fn live() -> MapView {
        let mut view = cg_tools::map::map(MapState::Failed, &TimeZone::UTC);
        view.phase = MapPhase::Live;
        view.message = None;
        view.retry = None;
        view.exits = vec![ExitRowView {
            label: "iPhone".into(),
            location: Some("California, US".into()),
        }];
        view.rows = vec![PlaceRowView {
            id: "phone|youtube|DE".into(),
            service: "YouTube".into(),
            subtitle: "Hesse, DE — iPhone".into(),
            bytes_text: "3.4 MB".into(),
            monogram: "YT".into(),
            color: "#ff0000".into(),
            active: true,
        }];
        view.globe = GlobeData {
            exits: vec![GlobeExit {
                lat: 37.0,
                lon: -120.0,
                kind: "phone".into(),
            }],
            places: vec![GlobePlace {
                id: "phone|youtube|DE".into(),
                lat: 50.1,
                lon: 8.7,
                weight: 1.0,
                upload_rate: 0.0,
                download_rate: 2_000.0,
                active: true,
            }],
        };
        view
    }

    #[test]
    fn a_page_arrives_and_the_credit_opens_db_ip() {
        let ctx = Ctx::for_test(None);
        let mut state = State::default();
        assert_eq!(update(&mut state, Msg::OpenCredit, &ctx), Effect::None);
        update(&mut state, Msg::View(Box::new(live())), &ctx);
        assert_eq!(
            update(&mut state, Msg::OpenCredit, &ctx),
            Effect::OpenUrl("https://db-ip.com".into())
        );
    }

    #[test]
    fn try_again_starts_another_run_and_opening_starts_over() {
        let ctx = Ctx::for_test(None);
        let mut state = State::default();
        update(&mut state, Msg::View(Box::new(live())), &ctx);
        update(&mut state, Msg::Retry, &ctx);
        assert_eq!(state.run, 1);
        assert!(state.view.is_none());
        update(&mut state, Msg::View(Box::new(live())), &ctx);
        update(
            &mut state,
            Msg::Hover(Some("phone|youtube|DE".into())),
            &ctx,
        );
        state.entered(Instant::now());
        assert!(state.view.is_none() && state.hovered.is_none());
        assert_eq!(state.run, 1, "opening the page needs no new run");
    }

    #[test]
    fn hover_follows_the_rows_and_a_click_turns_the_globe() {
        let ctx = Ctx::for_test(None);
        let mut state = State::default();
        update(&mut state, Msg::View(Box::new(live())), &ctx);
        let before = state.spin.angles(state.now);
        update(
            &mut state,
            Msg::Hover(Some("phone|youtube|DE".into())),
            &ctx,
        );
        assert_eq!(state.hovered.as_deref(), Some("phone|youtube|DE"));
        update(&mut state, Msg::Focus("phone|youtube|DE".into()), &ctx);
        assert_ne!(state.spin.angles(state.now), before);
        // The place went away: nothing is highlighted.
        let mut gone = live();
        gone.rows.clear();
        update(&mut state, Msg::View(Box::new(gone)), &ctx);
        assert!(state.hovered.is_none());
    }

    #[test]
    fn badge_colours() {
        assert_eq!(hex("#ff0000"), Color::from_rgb8(0xff, 0, 0));
        assert_eq!(hex("#8e8e93"), Color::from_rgb8(0x8e, 0x8e, 0x93));
        assert_eq!(hex("red"), Color::from_rgb8(0x8e, 0x8e, 0x93));
    }

    #[test]
    fn every_phase_draws() {
        let ctx = Ctx::for_test(None);
        let mut state = State::default();
        let _ = view(&state, &ctx);
        for v in [
            live(),
            cg_tools::map::map(MapState::Loading(0.5), &TimeZone::UTC),
            cg_tools::map::map(MapState::Unreachable("down"), &TimeZone::UTC),
        ] {
            update(&mut state, Msg::View(Box::new(v)), &ctx);
            let _ = view(&state, &ctx);
        }
    }
}
