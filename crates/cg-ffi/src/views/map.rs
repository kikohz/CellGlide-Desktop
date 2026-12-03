//! The destination map page: where this session's traffic went, after the Mac's `MapPage`. The
//! list is the page's own (XAML); `globe` is handed to the globe as it is.

use cg_i18n::{Lang, tr};
use cg_ipc::DestinationsSnapshot;
use cg_ipc::describe;
use cg_map::catalog;
use cg_map::geoip::Region;
use cg_map::places::Place;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

/// DB-IP's licence (CC BY 4.0) asks for this credit, linked, wherever its data is shown.
const CREDIT_URL: &str = "https://db-ip.com";
/// The phone's way out, as the Mac names it in the list and the legend (never translated).
const PHONE: &str = "iPhone";
/// A badge without a service's own colour: the Mac's system grey.
const GREY: &str = "#8e8e93";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MapView {
    pub phase: MapPhase,
    /// How far the location data has downloaded (0–1), while `Loading`.
    pub progress: Option<f32>,
    pub title: String,
    /// "Exits" above `exits`.
    pub exits_title: String,
    /// The phone's exit: always one row, its region once known.
    pub exits: Vec<ExitRowView>,
    /// "Services" above `rows`.
    pub services_title: String,
    /// `Live`: the places moving data now; `Idle`: every place, drawn in grey.
    pub rows: Vec<PlaceRowView>,
    /// `Idle`: "Nothing is moving data right now", under the exits.
    pub idle_note: Option<String>,
    /// `Idle`: since when the totals count, at the session's start in this computer's zone.
    pub since_note: Option<String>,
    /// The sentence in the list's place (every phase but `Live` and `Idle`).
    pub message: Option<String>,
    /// A line under `message`.
    pub detail: Option<String>,
    /// `Failed`: the button that starts the map again (`Command::MapStart`).
    pub retry: Option<String>,
    pub credit: String,
    pub credit_url: String,
    /// In the globe's place when the WebView2 runtime is missing.
    pub webview_missing: String,
    pub globe: GlobeData,
}

/// The Mac's `Phase`, with Windows' own states: no session, and a client that may not read the map.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MapPhase {
    Loading,
    Failed,
    NotConnected,
    Empty,
    Live,
    Idle,
    NoAccess,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ExitRowView {
    pub label: String,
    /// "California, US"; `None` until it is known (the app shows a dash).
    pub location: Option<String>,
}

/// One service in one region.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PlaceRowView {
    /// The place's identity across refreshes, as in `globe.places`.
    pub id: String,
    pub service: String,
    /// "California, US — iPhone"; an unidentified place leads with its busiest address.
    pub subtitle: String,
    pub bytes_text: String,
    /// The letters on the badge.
    pub monogram: String,
    /// The badge's colour, `#rrggbb`.
    pub color: String,
    pub active: bool,
}

/// What the globe draws.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct GlobeData {
    pub exits: Vec<GlobeExit>,
    /// Every place shown (moving or not); arcs go to the active ones.
    pub places: Vec<GlobePlace>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GlobeExit {
    pub lat: f64,
    pub lon: f64,
    /// `phone`.
    pub kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GlobePlace {
    pub id: String,
    pub lat: f64,
    pub lon: f64,
    /// The marker's size, 0–1.
    pub weight: f64,
    /// Bytes a second.
    pub upload_rate: f64,
    pub download_rate: f64,
    pub active: bool,
}

/// What the page knows: first the location data, then what the service said.
#[derive(Clone, Copy, Debug)]
pub(crate) enum MapState<'a> {
    /// The location data is downloading; how far.
    Loading(f32),
    /// No location data: the download failed and there is no earlier one.
    Failed,
    /// The service refused: only a full client may read the map.
    NoAccess,
    /// The service couldn't be asked; why, for the user.
    Unreachable(&'a str),
    Ready(Located<'a>),
}

/// The service's answer, located.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Located<'a> {
    pub(crate) snapshot: &'a DestinationsSnapshot,
    /// `cg_map::places::places` of the snapshot: the busiest places, with their rates.
    pub(crate) places: &'a [Place],
    /// Where the phone's exit address is.
    pub(crate) exit: Option<&'a Region>,
}

pub(crate) fn map(state: MapState<'_>, tz: &TimeZone) -> MapView {
    let mut view = MapView {
        phase: MapPhase::Loading,
        progress: None,
        title: tr("map.title", &[]),
        exits_title: tr("map.exits", &[]),
        exits: vec![ExitRowView {
            label: PHONE.into(),
            location: None,
        }],
        services_title: tr("map.services", &[]),
        rows: Vec::new(),
        idle_note: None,
        since_note: None,
        message: None,
        detail: None,
        retry: None,
        credit: tr("map.credit", &[]),
        credit_url: CREDIT_URL.into(),
        webview_missing: tr("map.webview_missing", &[]),
        globe: GlobeData::default(),
    };
    let message = |key| Some(tr(key, &[]));
    match state {
        MapState::Loading(progress) => {
            view.progress = Some(progress.clamp(0.0, 1.0));
            view.message = message("map.loading");
        }
        MapState::Failed => {
            view.phase = MapPhase::Failed;
            view.message = message("map.failed");
            view.retry = message("map.retry");
        }
        MapState::NoAccess => {
            view.phase = MapPhase::NoAccess;
            view.message = message("map.no_access");
        }
        MapState::Unreachable(why) => {
            view.phase = MapPhase::NotConnected;
            // The service, not the iPhone, is what is missing: as the tray says it.
            view.message = message("gui.service_gone");
            view.detail = Some(why.to_string());
        }
        MapState::Ready(located) => ready(&mut view, located, tz),
    }
    view
}

fn ready(view: &mut MapView, located: Located<'_>, tz: &TimeZone) {
    let Located {
        snapshot,
        places,
        exit,
    } = located;
    if snapshot.session.is_none() {
        view.phase = MapPhase::NotConnected;
        view.message = Some(tr("map.not_connected", &[]));
        return;
    }
    if let Some(region) = exit {
        view.exits[0].location = Some(region.label());
        view.globe.exits.push(GlobeExit {
            lat: region.latitude,
            lon: region.longitude,
            kind: "phone".into(),
        });
    }
    view.globe.places = places.iter().map(globe_place).collect();
    if places.is_empty() {
        view.phase = MapPhase::Empty;
        view.message = Some(tr("map.empty", &[]));
        view.detail = Some(tr("map.empty_detail", &[]));
        return;
    }
    let chinese = cg_i18n::current() == Lang::ZhCn;
    // As on the iPhone, only what is moving data now; while nothing is, every place in grey.
    if places.iter().any(Place::active) {
        view.phase = MapPhase::Live;
        view.rows = places
            .iter()
            .filter(|p| p.active())
            .map(|p| row(p, chinese))
            .collect();
    } else {
        view.phase = MapPhase::Idle;
        view.rows = places.iter().map(|p| row(p, chinese)).collect();
        view.idle_note = Some(tr("map.idle", &[]));
        view.since_note = snapshot
            .started_at
            .map(|t| tr("map.since", &[("time", &describe::clock(t, tz))]));
    }
}

fn globe_place(place: &Place) -> GlobePlace {
    GlobePlace {
        id: place.id.clone(),
        lat: place.lat,
        lon: place.lon,
        weight: place.weight,
        upload_rate: place.upload_rate,
        download_rate: place.download_rate,
        active: place.active(),
    }
}

fn row(place: &Place, chinese: bool) -> PlaceRowView {
    let known = (!place.site.is_empty())
        .then(|| catalog::match_site(&place.site))
        .flatten();
    let service = match known {
        Some(service) => service.display_name(chinese).to_string(),
        None if place.site.is_empty() => tr("map.unknown", &[]),
        None => place.site.clone(),
    };
    let monogram = match known {
        Some(service) if !service.monogram.is_empty() => service.monogram.to_string(),
        _ if place.site.is_empty() => "?".into(),
        _ => service
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "?".into()),
    };
    let color = known.map_or_else(|| GREY.to_string(), |s| format!("#{:06x}", s.hex));
    PlaceRowView {
        id: place.id.clone(),
        service,
        subtitle: format!("{} — {PHONE}", whereabouts(place)),
        bytes_text: size(place.bytes),
        monogram,
        color,
        active: place.active(),
    }
}

/// Where a place is; an unidentified one leads with its busiest address, the only clue it has
/// (the Mac's `MapPage.subtitle`).
fn whereabouts(place: &Place) -> String {
    if !place.site.is_empty() || place.address.is_empty() {
        return place.location.clone();
    }
    let address = place.address.as_str();
    let location = place.location.as_str();
    if place.addresses > 1 {
        let count = place.addresses.to_string();
        tr(
            "map.addresses",
            &[
                ("address", address),
                ("count", &count),
                ("location", location),
            ],
        )
    } else {
        tr(
            "map.address",
            &[("address", address), ("location", location)],
        )
    }
}

/// "812 B", "3.4 MB", "27 GB": decimal units, one decimal below ten (the Mac's `MapPlace.size`).
fn size(bytes: i64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes.max(0) as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if value < 10.0 && unit > 0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cg_map::places::Path;
    use jiff::Timestamp;

    fn lang(lang: Lang) -> std::sync::MutexGuard<'static, ()> {
        let guard = cg_i18n::lock_for_tests();
        cg_i18n::set(lang);
        guard
    }

    fn en() -> std::sync::MutexGuard<'static, ()> {
        lang(Lang::En)
    }

    pub(crate) fn place(id: &str, site: &str, rate: f64) -> Place {
        Place {
            id: id.into(),
            service: site.into(),
            site: site.into(),
            location: "California, US".into(),
            lat: 37.0,
            lon: -120.0,
            bytes: 3_400_000,
            upload_rate: 0.0,
            download_rate: rate,
            path: Path::Phone,
            address: String::new(),
            addresses: 0,
            weight: 1.0,
        }
    }

    fn snapshot(session: Option<u64>) -> DestinationsSnapshot {
        DestinationsSnapshot {
            session,
            started_at: session.map(|_| "2026-10-30T01:05:00Z".parse::<Timestamp>().unwrap()),
            exit_ip: None,
            totals: Vec::new(),
        }
    }

    fn california() -> Region {
        Region {
            country: "US".into(),
            name: "California".into(),
            latitude: 37.0,
            longitude: -120.0,
        }
    }

    fn ready<'a>(snapshot: &'a DestinationsSnapshot, places: &'a [Place]) -> MapState<'a> {
        MapState::Ready(Located {
            snapshot,
            places,
            exit: None,
        })
    }

    #[test]
    fn phase_loading_shows_the_progress() {
        let _g = en();
        let v = map(MapState::Loading(0.5), &TimeZone::UTC);
        assert_eq!(v.phase, MapPhase::Loading);
        assert_eq!(v.progress, Some(0.5));
        assert_eq!(v.message.as_deref(), Some("Loading location data…"));
        assert_eq!(
            v.exits,
            [ExitRowView {
                label: "iPhone".into(),
                location: None
            }]
        );
        assert!(v.rows.is_empty() && v.globe == GlobeData::default() && v.retry.is_none());
        assert_eq!(crate::testing::plain_shape(&v), Ok(()));
    }

    #[test]
    fn phase_failed_offers_to_try_again() {
        let _g = en();
        let v = map(MapState::Failed, &TimeZone::UTC);
        assert_eq!(v.phase, MapPhase::Failed);
        assert_eq!(
            v.message.as_deref(),
            Some(
                "Couldn’t download location data. Connect to the internet and open the map again."
            )
        );
        assert_eq!(v.retry.as_deref(), Some("Try Again"));
        assert_eq!(v.progress, None);
    }

    #[test]
    fn phase_not_connected_without_a_session() {
        let _g = en();
        let none = snapshot(None);
        let v = map(ready(&none, &[]), &TimeZone::UTC);
        assert_eq!(v.phase, MapPhase::NotConnected);
        assert_eq!(v.message, Some(tr("map.not_connected", &[])));
        assert_eq!(v.detail, None);
        // The service out of reach: the same phase, saying that the service is missing, and why.
        let v = map(
            MapState::Unreachable("The service is not running"),
            &TimeZone::UTC,
        );
        assert_eq!(v.phase, MapPhase::NotConnected);
        assert_eq!(v.message.as_deref(), Some("The CellGlide service stopped"));
        assert_eq!(v.detail.as_deref(), Some("The service is not running"));
    }

    #[test]
    fn phase_empty_with_a_session_and_no_totals() {
        let _g = en();
        let session = snapshot(Some(3));
        let v = map(
            MapState::Ready(Located {
                snapshot: &session,
                places: &[],
                exit: Some(&california()),
            }),
            &TimeZone::UTC,
        );
        assert_eq!(v.phase, MapPhase::Empty);
        assert_eq!(
            v.message.as_deref(),
            Some("Nothing visited in this session yet")
        );
        assert_eq!(
            v.detail.as_deref(),
            Some("Websites and apps your computer connects to will appear here.")
        );
        assert_eq!(v.exits[0].location.as_deref(), Some("California, US"));
        assert_eq!(v.globe.exits.len(), 1);
        assert_eq!(v.globe.exits[0].kind, "phone");
    }

    #[test]
    fn phase_live_lists_only_what_moves() {
        let _g = en();
        let session = snapshot(Some(3));
        let places = [
            place("phone|youtube|CA", "youtube.com", 2_000.0),
            place("phone|github|CA", "github.com", 0.0),
        ];
        let v = map(ready(&session, &places), &TimeZone::UTC);
        assert_eq!(v.phase, MapPhase::Live);
        assert_eq!(v.rows.len(), 1);
        let row = &v.rows[0];
        assert_eq!(row.service, "YouTube");
        assert_eq!(row.subtitle, "California, US — iPhone");
        assert_eq!(row.bytes_text, "3.4 MB");
        assert_eq!(
            (row.monogram.as_str(), row.color.as_str()),
            ("YT", "#ff0000")
        );
        assert!(row.active);
        assert!(v.idle_note.is_none() && v.since_note.is_none() && v.message.is_none());
        // The globe has every place, moving or not.
        assert_eq!(v.globe.places.len(), 2);
        assert_eq!(v.globe.places[0].download_rate, 2_000.0);
        assert!(v.globe.places[0].active && !v.globe.places[1].active);
        assert_eq!(crate::testing::plain_shape(&v), Ok(()));
    }

    #[test]
    fn phase_idle_greys_every_place_and_says_since_when_in_local_time() {
        let _g = en();
        let session = snapshot(Some(3));
        let places = [
            place("phone|youtube|CA", "youtube.com", 0.0),
            place("phone|github|CA", "github.com", 0.0),
        ];
        let shanghai = TimeZone::get("Asia/Shanghai").unwrap();
        let v = map(ready(&session, &places), &shanghai);
        assert_eq!(v.phase, MapPhase::Idle);
        assert_eq!(v.rows.len(), 2);
        assert!(v.rows.iter().all(|r| !r.active));
        assert_eq!(
            v.idle_note.as_deref(),
            Some("Nothing is moving data right now")
        );
        // 01:05 UTC is 09:05 in Shanghai.
        assert_eq!(
            v.since_note.as_deref(),
            Some("Showing totals since you connected at 09:05.")
        );
    }

    #[test]
    fn phase_no_access_for_a_read_only_client() {
        let _g = en();
        let v = map(MapState::NoAccess, &TimeZone::UTC);
        assert_eq!(v.phase, MapPhase::NoAccess);
        assert_eq!(v.message, Some(tr("map.no_access", &[])));
        assert!(v.rows.is_empty() && v.globe.places.is_empty());
        assert_eq!(serde_json::to_value(v.phase).unwrap(), "no_access");
        assert_eq!(
            serde_json::to_value(MapPhase::NotConnected).unwrap(),
            "not_connected"
        );
    }

    #[test]
    fn unidentified_and_unlisted_places() {
        let _g = en();
        let session = snapshot(Some(3));
        let mut many = place("phone||CA", "", 5.0);
        many.address = "192.0.2.7".into();
        many.addresses = 3;
        let mut one = place("phone||DE", "", 5.0);
        one.address = "2001:db8::9".into();
        one.addresses = 1;
        one.location = "DE".into();
        let unlisted = place("phone|example.org|CA", "example.org", 5.0);
        let places = [many, one, unlisted];
        let v = map(ready(&session, &places), &TimeZone::UTC);
        assert_eq!(v.rows[0].service, "Unidentified");
        assert_eq!(
            v.rows[0].subtitle,
            "192.0.2.7 · busiest of 3 addresses · California, US — iPhone"
        );
        assert_eq!(
            (v.rows[0].monogram.as_str(), v.rows[0].color.as_str()),
            ("?", GREY)
        );
        assert_eq!(v.rows[1].subtitle, "2001:db8::9 · DE — iPhone");
        assert_eq!(v.rows[2].service, "example.org");
        assert_eq!(
            (v.rows[2].monogram.as_str(), v.rows[2].color.as_str()),
            ("E", GREY)
        );
        cg_i18n::set(Lang::ZhCn);
        let v = map(ready(&session, &places), &TimeZone::UTC);
        assert_eq!(v.rows[0].service, "未识别");
        assert_eq!(
            v.rows[0].subtitle,
            "192.0.2.7 等 3 个地址 · California, US — iPhone"
        );
    }

    #[test]
    fn strings_in_both_languages() {
        let _g = lang(Lang::ZhCn);
        let v = map(MapState::Failed, &TimeZone::UTC);
        assert_eq!(v.title, "访问地图");
        assert_eq!(v.credit, "IP Geolocation by DB-IP");
        assert_eq!(v.credit_url, "https://db-ip.com");
        assert_eq!(
            (v.exits_title.as_str(), v.services_title.as_str()),
            ("出口", "服务")
        );
        assert_eq!(v.retry.as_deref(), Some("重试"));
        assert_eq!(v.webview_missing, "地球需要 Microsoft Edge WebView2 运行时");
        cg_i18n::set(Lang::En);
        let v = map(MapState::Failed, &TimeZone::UTC);
        assert_eq!(v.title, "Destination map");
        assert_eq!(v.credit, "IP Geolocation by DB-IP");
        assert_eq!(
            (v.exits_title.as_str(), v.services_title.as_str()),
            ("Exits", "Services")
        );
        assert_eq!(
            v.webview_missing,
            "The globe needs the Microsoft Edge WebView2 Runtime"
        );
    }

    #[test]
    fn chinese_service_names() {
        let _g = lang(Lang::ZhCn);
        let session = snapshot(Some(3));
        let places = [
            place("phone|microsoft|CA", "microsoft.com", 1.0),
            place("phone|youtube|CA", "youtube.com", 1.0),
        ];
        let v = map(ready(&session, &places), &TimeZone::UTC);
        let names: Vec<&str> = v.rows.iter().map(|r| r.service.as_str()).collect();
        // YouTube has no Chinese name of its own.
        assert_eq!(names, ["微软", "YouTube"]);
        cg_i18n::set(Lang::En);
        let v = map(ready(&session, &places), &TimeZone::UTC);
        assert_eq!(v.rows[0].service, "Microsoft");
    }

    #[test]
    fn sizes_as_on_the_mac() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1_000), "1.0 KB");
        assert_eq!(size(9_949), "9.9 KB");
        assert_eq!(size(12_345), "12 KB");
        assert_eq!(size(3_400_000), "3.4 MB");
        assert_eq!(size(27_000_000_000), "27 GB");
        assert_eq!(size(5_000_000_000_000_000), "5000 TB");
        assert_eq!(size(-5), "0 B");
    }
}
