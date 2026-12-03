//! The map's rows: the ledger's totals located, merged by service and region, and kept apart by
//! way out (phone or Wi-Fi). Ported from CellProxy Destinations.swift (`DestinationGroups`) and
//! DesktopCore MapPlaces.swift.

use crate::activity::{Activity, Totals};
use crate::geoip::{Database, Region};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::Instant;

/// The busiest places drawn and listed, as on the iPhone.
pub const SHOWN: usize = 24;

/// Which way the traffic left: the phone's cellular exit, or the computer's own Wi-Fi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Path {
    Phone,
    Wifi,
}

impl Path {
    fn as_str(self) -> &'static str {
        match self {
            Path::Phone => "phone",
            Path::Wifi => "wifi",
        }
    }
}

/// Bytes moved to one remote address for one site over one way out. Memory only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Total {
    pub site: String,
    pub address: String,
    pub path: Path,
    pub uploaded: u64,
    pub downloaded: u64,
}

impl Total {
    fn bytes(&self) -> u64 {
        self.uploaded.saturating_add(self.downloaded)
    }
}

/// One row: a service in one region over one way out, with everything sent and received there.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub path: Path,
    pub service: String,
    /// One of the service's sites (the first seen), to look up its icon.
    pub site: String,
    pub region: Region,
    pub uploaded: u64,
    pub downloaded: u64,
    /// For a group of unknown sites, its busiest address and how many it covers; empty and 0
    /// otherwise.
    pub address: String,
    pub addresses: u32,
}

impl Group {
    pub fn bytes(&self) -> u64 {
        self.uploaded.saturating_add(self.downloaded)
    }
}

/// One place on the map. `weight` (0..=1) sizes its marker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub id: String,
    pub service: String,
    /// A site of the service, for its icon; empty when unknown.
    pub site: String,
    pub location: String,
    pub lat: f64,
    pub lon: f64,
    pub bytes: i64,
    /// Bytes a second over the last few seconds; a place with neither is idle.
    pub upload_rate: f64,
    pub download_rate: f64,
    pub path: Path,
    /// For a place whose site is unknown, its busiest address and how many addresses it covers.
    /// Memory only, never logged.
    pub address: String,
    pub addresses: u32,
    pub weight: f64,
}

impl Place {
    pub fn active(&self) -> bool {
        self.upload_rate > 0.0 || self.download_rate > 0.0
    }
}

/// The unnamed addresses of one region: the busiest, and how many there are.
struct Unnamed {
    address: String,
    bytes: u64,
    count: u32,
}

/// Per region label, the busiest of one way out's unnamed addresses and how many there are.
fn unnamed_addresses(totals: &[&Total], db: &Database) -> HashMap<String, Unnamed> {
    let mut regions: HashMap<String, Unnamed> = HashMap::new();
    for total in totals {
        let bytes = total.bytes();
        if bytes == 0 {
            continue;
        }
        let Some(region) = db.region(&total.address) else {
            continue;
        };
        let entry = regions.entry(region.label()).or_insert_with(|| Unnamed {
            address: total.address.clone(),
            bytes,
            count: 0,
        });
        entry.count += 1;
        if bytes > entry.bytes || (bytes == entry.bytes && total.address < entry.address) {
            entry.address = total.address.clone();
            entry.bytes = bytes;
        }
    }
    regions
}

/// Locates each address and merges by way out, service (`name(site)`, "" is an unknown site) and
/// region. Addresses the database can't place (private networks, unlisted ranges) are left out.
/// Every group is returned, busiest first: rates compare like with like across refreshes, so a
/// place climbing into the shown set doesn't count its whole history as new traffic.
pub fn groups(totals: &[Total], db: &Database, name: impl Fn(&str) -> String) -> Vec<Group> {
    let mut all = Vec::new();
    for path in [Path::Phone, Path::Wifi] {
        let mine: Vec<&Total> = totals.iter().filter(|t| t.path == path).collect();
        let unnamed = unnamed_addresses(
            &mine
                .iter()
                .copied()
                .filter(|t| t.site.is_empty())
                .collect::<Vec<_>>(),
            db,
        );
        let mut order: Vec<Group> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut regions: HashMap<&str, Option<&Region>> = HashMap::new();
        for total in mine.iter().filter(|t| t.bytes() > 0) {
            let region = *regions
                .entry(total.address.as_str())
                .or_insert_with(|| db.region(&total.address));
            let Some(region) = region else { continue };
            let service = name(&total.site);
            let key = format!("{service}|{}", region.label());
            let at = *index.entry(key).or_insert_with(|| {
                order.push(Group {
                    path,
                    service,
                    site: total.site.clone(),
                    region: region.clone(),
                    uploaded: 0,
                    downloaded: 0,
                    address: String::new(),
                    addresses: 0,
                });
                order.len() - 1
            });
            order[at].uploaded = order[at].uploaded.saturating_add(total.uploaded);
            order[at].downloaded = order[at].downloaded.saturating_add(total.downloaded);
        }
        for mut group in order {
            if let Some(found) = group
                .site
                .is_empty()
                .then(|| unnamed.get(&group.region.label()))
                .flatten()
            {
                group.address = found.address.clone();
                group.addresses = found.count;
            }
            all.push(group);
        }
    }
    all.sort_by(|a, b| {
        b.bytes()
            .cmp(&a.bytes())
            .then_with(|| a.service.cmp(&b.service))
            .then_with(|| match (a.path, b.path) {
                (Path::Phone, Path::Wifi) => Ordering::Less,
                (Path::Wifi, Path::Phone) => Ordering::Greater,
                _ => Ordering::Equal,
            })
    });
    all
}

/// A place's identity across refreshes: "phone|<service>|<label>".
pub fn id(path: Path, group: &Group) -> String {
    format!(
        "{}|{}|{}",
        path.as_str(),
        group.service,
        group.region.label()
    )
}

/// The shown places, with rates from `activity` (which keeps this refresh) and marker weights.
pub fn places(groups: &[Group], activity: &mut Activity, now: Instant) -> Vec<Place> {
    let current: Totals = groups
        .iter()
        .map(|g| (id(g.path, g), (g.uploaded, g.downloaded)))
        .collect();
    let rates = activity.record(&current, now);
    Activity::weighted(
        groups
            .iter()
            .take(SHOWN)
            .map(|group| {
                let id = id(group.path, group);
                let (upload_rate, download_rate) = rates.get(&id).copied().unwrap_or((0.0, 0.0));
                Place {
                    id,
                    service: group.service.clone(),
                    site: group.site.clone(),
                    location: group.region.label(),
                    lat: group.region.latitude,
                    lon: group.region.longitude,
                    bytes: i64::try_from(group.bytes()).unwrap_or(i64::MAX),
                    upload_rate,
                    download_rate,
                    path: group.path,
                    address: group.address.clone(),
                    addresses: group.addresses,
                    weight: 0.0,
                }
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geoip::build_cgip;
    use std::time::Duration;

    /// Region 0 = California, US for 10.0.0.0/8; IPv6 2001:db8::/32 = DE; everything else unknown.
    fn database() -> Database {
        Database::from_bytes(build_cgip(
            &[("US", 3700, -12000, "California"), ("DE", 5000, 900, "")],
            &[(0, 0xFFFF), (0x0A00_0000, 0), (0x0B00_0000, 0xFFFF)],
            &[
                (0, 0xFFFF),
                (0x2001_0DB8_0000_0000, 1),
                (0x2001_0DB9_0000_0000, 0xFFFF),
            ],
            202610,
        ))
        .unwrap()
    }

    fn total(site: &str, address: &str, path: Path, up: u64, down: u64) -> Total {
        Total {
            site: site.into(),
            address: address.into(),
            path,
            uploaded: up,
            downloaded: down,
        }
    }

    /// Google Video is YouTube; an unknown site ("") is "?".
    fn name(site: &str) -> String {
        match site {
            "" => "?".into(),
            "googlevideo.com" | "youtube.com" => "YouTube".into(),
            other => other.into(),
        }
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn groups_by_service_and_region() {
        let totals = [
            total("googlevideo.com", "10.0.0.1", Path::Phone, 0, 300),
            total("youtube.com", "10.9.0.1", Path::Phone, 20, 180),
            total("youtube.com", "2001:db8::5", Path::Phone, 0, 40),
            total("github.com", "10.0.0.9", Path::Phone, 0, 90),
            total("lan", "192.168.1.2", Path::Phone, 0, 9_999),
        ];
        let groups = groups(&totals, &database(), name);
        let services: Vec<&str> = groups.iter().map(|g| g.service.as_str()).collect();
        assert_eq!(services, ["YouTube", "github.com", "YouTube"]);
        let bytes: Vec<u64> = groups.iter().map(Group::bytes).collect();
        assert_eq!(bytes, [500, 90, 40]);
        assert_eq!(groups[0].uploaded, 20);
        let sites: Vec<&str> = groups.iter().map(|g| g.site.as_str()).collect();
        assert_eq!(sites, ["googlevideo.com", "github.com", "youtube.com"]);
        let labels: Vec<String> = groups.iter().map(|g| g.region.label()).collect();
        assert_eq!(labels, ["California, US", "California, US", "DE"]);
    }

    #[test]
    fn groups_by_service_region_and_way_out() {
        let totals = [
            total("googlevideo.com", "10.0.0.1", Path::Phone, 0, 300),
            total("youtube.com", "10.9.0.1", Path::Phone, 20, 180),
            total("youtube.com", "10.9.0.1", Path::Wifi, 0, 900),
            total("youtube.com", "2001:db8::5", Path::Wifi, 0, 40),
            total("", "10.0.0.9", Path::Phone, 0, 90),
            total("lan", "192.168.1.2", Path::Wifi, 0, 9_999),
        ];
        let mut activity = Activity::new();
        let groups = groups(&totals, &database(), name);
        let places = places(&groups, &mut activity, Instant::now());
        let ids: Vec<&str> = places.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "wifi|YouTube|California, US",
                "phone|YouTube|California, US",
                "phone|?|California, US",
                "wifi|YouTube|DE"
            ]
        );
        let paths: Vec<Path> = places.iter().map(|p| p.path).collect();
        assert_eq!(paths, [Path::Wifi, Path::Phone, Path::Phone, Path::Wifi]);
        let bytes: Vec<i64> = places.iter().map(|p| p.bytes).collect();
        assert_eq!(bytes, [900, 500, 90, 40]);
        assert_eq!(places[1].site, "googlevideo.com");
        assert_eq!(places[1].location, "California, US");
        assert!((places[1].lat - 37.0).abs() < 0.01);
        assert_eq!(places[0].weight, 1.0);
        assert_eq!(places[3].weight, 0.0);
        assert!(
            places.iter().all(|p| !p.active()),
            "nothing is known before the first refresh"
        );
    }

    #[test]
    fn unnamed_places_carry_their_busiest_address() {
        let totals = [
            total("", "10.0.0.9", Path::Phone, 0, 90),
            total("", "10.0.0.7", Path::Phone, 10, 200),
            total("", "2001:db8::9", Path::Phone, 0, 5),
            total("youtube.com", "10.9.0.1", Path::Phone, 0, 900),
        ];
        let mut activity = Activity::new();
        let places = places(
            &groups(&totals, &database(), name),
            &mut activity,
            Instant::now(),
        );
        let by_id: HashMap<&str, &Place> = places.iter().map(|p| (p.id.as_str(), p)).collect();
        let ca = by_id["phone|?|California, US"];
        assert_eq!((ca.address.as_str(), ca.addresses), ("10.0.0.7", 2));
        let de = by_id["phone|?|DE"];
        assert_eq!((de.address.as_str(), de.addresses), ("2001:db8::9", 1));
        let named = by_id["phone|YouTube|California, US"];
        assert_eq!(
            (named.address.as_str(), named.addresses),
            ("", 0),
            "named places don't list addresses"
        );
    }

    #[test]
    fn unnamed_addresses_merge_per_region_with_busiest_address() {
        let totals = [
            total("", "10.0.0.2", Path::Phone, 0, 50),
            total("", "10.0.0.1", Path::Phone, 0, 50),
            total("", "10.0.0.3", Path::Phone, 0, 10),
            total("", "11.0.0.1", Path::Phone, 0, 500),
        ];
        let groups = groups(&totals, &database(), name);
        assert_eq!(groups.len(), 1, "the unplaced address is left out");
        assert_eq!(groups[0].bytes(), 110);
        // A tie in bytes goes to the smaller address.
        assert_eq!(
            (groups[0].address.as_str(), groups[0].addresses),
            ("10.0.0.1", 3)
        );
    }

    #[test]
    fn rates_per_place_and_way_out() {
        let db = database();
        let start = Instant::now();
        let mut activity = Activity::new();
        let before = [total("youtube.com", "10.0.0.1", Path::Wifi, 0, 1000)];
        places(&groups(&before, &db, name), &mut activity, start);
        let after = [
            total("youtube.com", "10.0.0.1", Path::Wifi, 600, 7000),
            total("youtube.com", "10.0.0.1", Path::Phone, 0, 50),
        ];
        let places = places(&groups(&after, &db, name), &mut activity, start + secs(2));
        let wifi = places.iter().find(|p| p.path == Path::Wifi).unwrap();
        let phone = places.iter().find(|p| p.path == Path::Phone).unwrap();
        assert_eq!((wifi.upload_rate, wifi.download_rate), (300.0, 3000.0));
        assert_eq!((phone.upload_rate, phone.download_rate), (0.0, 25.0));
        assert!(wifi.active() && phone.active());
    }

    #[test]
    fn shows_the_busiest_places() {
        let totals: Vec<Total> = (0..30u64)
            .map(|i| {
                let path = if i % 2 == 0 { Path::Phone } else { Path::Wifi };
                total(
                    &format!("s{i}.com"),
                    &format!("10.0.0.{i}"),
                    path,
                    0,
                    100 + i,
                )
            })
            .collect();
        let mut activity = Activity::new();
        let places = places(
            &groups(&totals, &database(), name),
            &mut activity,
            Instant::now(),
        );
        assert_eq!(places.len(), SHOWN);
        assert_eq!(SHOWN, 24);
        assert_eq!(places[0].service, "s29.com");
        assert_eq!(places[23].service, "s6.com");
        assert!(places.iter().all(|p| (0.0..=1.0).contains(&p.weight)));
    }

    #[test]
    fn ties_sort_by_service_then_phone_first() {
        let totals = [
            total("b.com", "10.0.0.1", Path::Phone, 0, 10),
            total("a.com", "10.0.0.2", Path::Wifi, 0, 10),
            total("a.com", "10.0.0.2", Path::Phone, 0, 10),
        ];
        let groups = groups(&totals, &database(), name);
        let order: Vec<(&str, Path)> = groups
            .iter()
            .map(|g| (g.service.as_str(), g.path))
            .collect();
        assert_eq!(
            order,
            [
                ("a.com", Path::Phone),
                ("a.com", Path::Wifi),
                ("b.com", Path::Phone)
            ]
        );
    }

    #[test]
    fn zero_byte_totals_make_no_group_and_sums_do_not_overflow() {
        let totals = [
            total("a.com", "10.0.0.1", Path::Phone, 0, 0),
            total("b.com", "10.0.0.1", Path::Phone, u64::MAX, u64::MAX),
        ];
        let groups = groups(&totals, &database(), name);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].bytes(), u64::MAX);
        let mut activity = Activity::new();
        assert_eq!(
            places(&groups, &mut activity, Instant::now())[0].bytes,
            i64::MAX
        );
    }

    #[test]
    fn id_and_path_serialization() {
        let totals = [total("a.com", "2001:db8::1", Path::Phone, 0, 1)];
        let groups = groups(&totals, &database(), name);
        assert_eq!(id(Path::Phone, &groups[0]), "phone|a.com|DE");
        assert_eq!(serde_json::to_string(&Path::Wifi).unwrap(), "\"wifi\"");
        assert_eq!(serde_json::to_string(&Path::Phone).unwrap(), "\"phone\"");
    }
}
