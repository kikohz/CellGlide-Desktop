//! The region-level IP location database (the `CGIP` file the app downloads, built from DB-IP's
//! free "IP to City Lite", CC BY 4.0): which state or province an address belongs to, with that
//! region's average position. Lookups stay on this computer.
//! Ported from CellProxy GeoIPDatabase.swift.
//!
//! Layout (little endian): `CGIP`, u16 version (1), u32 region count, u32 IPv4 range count,
//! u32 IPv6 range count, u16 month (+ 200000); the regions (2-byte country, i16 latitude and
//! longitude in hundredths of a degree, u8 name length, name); the IPv4 range starts (u32), their
//! region indexes (u16), the IPv6 range starts (the high 64 bits, u64) and their region indexes
//! (u16). Index 0xFFFF means "unknown". Starts are ascending.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

const MAGIC: &[u8; 4] = b"CGIP";
const HEADER_LEN: usize = 20;
/// Each region takes at least this many bytes.
const MIN_REGION_LEN: usize = 7;
const UNKNOWN: u16 = 0xFFFF;

/// Why a database or a download of one was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeoIpError {
    /// Not a valid database (also: not valid raw DEFLATE, or unpacking to more than the limit).
    Malformed,
    /// The download's length is not the manifest's `bytes`.
    Size,
    /// The download's SHA-256 is not the manifest's.
    Checksum,
    /// The unpacked database is for another month than the manifest says.
    Month,
    /// The file could not be written.
    Io(String),
}

impl fmt::Display for GeoIpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GeoIpError::Malformed => f.write_str("the IP location database is malformed"),
            GeoIpError::Size => f.write_str("the IP location download has the wrong size"),
            GeoIpError::Checksum => f.write_str("the IP location download has the wrong checksum"),
            GeoIpError::Month => f.write_str("the IP location database is for the wrong month"),
            GeoIpError::Io(message) => {
                write!(f, "the IP location database could not be saved: {message}")
            }
        }
    }
}

impl std::error::Error for GeoIpError {}

/// One region: a state or province (or just a country) with its average position.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    pub country: String,
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl Region {
    /// "California, US", or just "US" when the data names no region.
    pub fn label(&self) -> String {
        if self.name.is_empty() {
            self.country.clone()
        } else {
            format!("{}, {}", self.name, self.country)
        }
    }
}

/// The parsed database. Keeps the file's bytes and searches the range tables in place.
#[derive(Debug)]
pub struct Database {
    data: Vec<u8>,
    regions: Vec<Region>,
    v4_count: usize,
    v6_count: usize,
    v4_starts: usize,
    v4_regions: usize,
    v6_starts: usize,
    v6_regions: usize,
    month: u32,
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

impl Database {
    pub fn from_bytes(raw: Vec<u8>) -> Result<Database, GeoIpError> {
        let data = raw;
        if data.len() < HEADER_LEN || &data[..4] != MAGIC || u16_at(&data, 4) != 1 {
            return Err(GeoIpError::Malformed);
        }
        let region_count = u32_at(&data, 6) as usize;
        let v4_count = u32_at(&data, 10) as usize;
        let v6_count = u32_at(&data, 14) as usize;
        let month = u32::from(u16_at(&data, 18)) + 200_000;
        // A corrupt count must not reserve memory for billions of regions.
        if region_count > (data.len() - HEADER_LEN) / MIN_REGION_LEN {
            return Err(GeoIpError::Malformed);
        }
        let mut offset = HEADER_LEN;
        let mut regions = Vec::with_capacity(region_count);
        for _ in 0..region_count {
            if offset + MIN_REGION_LEN > data.len() {
                return Err(GeoIpError::Malformed);
            }
            let country = String::from_utf8_lossy(&data[offset..offset + 2]).into_owned();
            let latitude = f64::from(u16_at(&data, offset + 2) as i16) / 100.0;
            let longitude = f64::from(u16_at(&data, offset + 4) as i16) / 100.0;
            let length = usize::from(data[offset + 6]);
            let name_at = offset + MIN_REGION_LEN;
            if name_at + length > data.len() {
                return Err(GeoIpError::Malformed);
            }
            let name = String::from_utf8_lossy(&data[name_at..name_at + length]).into_owned();
            regions.push(Region {
                country,
                name,
                latitude,
                longitude,
            });
            offset = name_at + length;
        }
        // The counts come from the file: any overflow means the file is wrong.
        let v4_starts = offset;
        let tables = (|| {
            let v4_regions = v4_starts.checked_add(v4_count.checked_mul(4)?)?;
            let v6_starts = v4_regions.checked_add(v4_count.checked_mul(2)?)?;
            let v6_regions = v6_starts.checked_add(v6_count.checked_mul(8)?)?;
            let end = v6_regions.checked_add(v6_count.checked_mul(2)?)?;
            Some((v4_regions, v6_starts, v6_regions, end))
        })();
        match tables {
            Some((v4_regions, v6_starts, v6_regions, end)) if end == data.len() => Ok(Database {
                data,
                regions,
                v4_count,
                v6_count,
                v4_starts,
                v4_regions,
                v6_starts,
                v6_regions,
                month,
            }),
            _ => Err(GeoIpError::Malformed),
        }
    }

    /// The region the address belongs to. Accepts IPv4, IPv6 (bracketed or with a `%zone`) and
    /// IPv4-mapped IPv6 (looked up as the IPv4 address); anything else, and any gap, is `None`.
    pub fn region(&self, address: &str) -> Option<&Region> {
        let trimmed = address.trim_matches(|c| c == '[' || c == ']');
        let trimmed = trimmed.split('%').next().unwrap_or("");
        if let Ok(v4) = trimmed.parse::<Ipv4Addr>() {
            return self.lookup_v4(v4);
        }
        let v6: Ipv6Addr = trimmed.parse().ok()?;
        if let Some(v4) = v6.to_ipv4_mapped() {
            return self.lookup_v4(v4);
        }
        let value = (v6.to_bits() >> 64) as u64;
        self.lookup(value, self.v6_count, self.v6_starts, 8, self.v6_regions)
    }

    fn lookup_v4(&self, address: Ipv4Addr) -> Option<&Region> {
        self.lookup(
            u64::from(address.to_bits()),
            self.v4_count,
            self.v4_starts,
            4,
            self.v4_regions,
        )
    }
    /// The file's bytes, as read.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.data
    }

    /// The data's month, e.g. 202610.
    pub fn month(&self) -> u32 {
        self.month
    }

    /// The last range starting at or before `value`.
    fn lookup(
        &self,
        value: u64,
        count: usize,
        starts: usize,
        width: usize,
        regions_at: usize,
    ) -> Option<&Region> {
        let start = |i: usize| -> u64 {
            let at = starts + i * width;
            let mut bytes = [0u8; 8];
            bytes[..width].copy_from_slice(&self.data[at..at + width]);
            u64::from_le_bytes(bytes)
        };
        // The number of ranges that start at or before `value`.
        let (mut low, mut high) = (0, count);
        while low < high {
            let mid = low + (high - low) / 2;
            if start(mid) <= value {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let found = low.checked_sub(1)?;
        let index = u16_at(&self.data, regions_at + found * 2);
        if index == UNKNOWN {
            return None;
        }
        self.regions.get(usize::from(index))
    }
}

/// A database file from its parts (regions as country, latitude and longitude in hundredths of a
/// degree, and name; range starts with their region index), for tests here and in other crates.
#[doc(hidden)]
#[cfg(any(test, feature = "testkit"))]
pub fn build_cgip(
    regions: &[(&str, i16, i16, &str)],
    v4: &[(u32, u16)],
    v6: &[(u64, u16)],
    month: u32,
) -> Vec<u8> {
    let mut d = b"CGIP".to_vec();
    d.extend(1u16.to_le_bytes());
    d.extend((regions.len() as u32).to_le_bytes());
    d.extend((v4.len() as u32).to_le_bytes());
    d.extend((v6.len() as u32).to_le_bytes());
    d.extend(((month - 200_000) as u16).to_le_bytes());
    for (country, lat, lon, name) in regions {
        d.extend(country.as_bytes());
        d.extend(lat.to_le_bytes());
        d.extend(lon.to_le_bytes());
        d.push(name.len() as u8);
        d.extend(name.as_bytes());
    }
    for (start, _) in v4 {
        d.extend(start.to_le_bytes());
    }
    for (_, region) in v4 {
        d.extend(region.to_le_bytes());
    }
    for (start, _) in v6 {
        d.extend(start.to_le_bytes());
    }
    for (_, region) in v6 {
        d.extend(region.to_le_bytes());
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two regions; IPv4 10.0.0.0-10.255.255.255 is region 0, 11.0.0.0 on unknown; IPv6
    /// 2001:db8::/32 is region 1.
    fn sample() -> Vec<u8> {
        build_cgip(
            &[("US", 3700, -12000, "California"), ("DE", 5000, 900, "")],
            &[(0, 0xFFFF), (0x0A00_0000, 0), (0x0B00_0000, 0xFFFF)],
            &[
                (0, 0xFFFF),
                (0x2001_0DB8_0000_0000, 1),
                (0x2001_0DB9_0000_0000, 0xFFFF),
            ],
            202610,
        )
    }

    #[test]
    fn finds_regions_and_unknown_gaps() {
        let db = Database::from_bytes(sample()).unwrap();
        assert_eq!(db.month(), 202610);
        let r = db.region("10.1.2.3").unwrap();
        assert_eq!(r.label(), "California, US");
        assert_eq!(r.latitude, 37.0);
        assert_eq!(r.longitude, -120.0);
        assert!(db.region("9.255.255.255").is_none());
        assert!(db.region("11.0.0.1").is_none());
        assert_eq!(db.region("2001:db8::1").unwrap().label(), "DE");
        assert_eq!(db.region("[2001:db8:ffff::1%en0]").unwrap().country, "DE");
        assert!(db.region("2001:db9::1").is_none());
        assert!(db.region("not an address").is_none());
        assert!(db.region("").is_none());
    }

    #[test]
    fn range_edges_belong_to_the_right_side() {
        let db = Database::from_bytes(sample()).unwrap();
        assert_eq!(db.region("10.0.0.0").unwrap().country, "US");
        assert_eq!(db.region("10.255.255.255").unwrap().country, "US");
        assert!(db.region("0.0.0.0").is_none());
        assert!(db.region("255.255.255.255").is_none());
        assert_eq!(db.region("2001:db8::").unwrap().country, "DE");
        assert_eq!(
            db.region("2001:db8:ffff:ffff:ffff:ffff:ffff:ffff")
                .unwrap()
                .country,
            "DE"
        );
        assert!(
            db.region("2001:db7:ffff:ffff:ffff:ffff:ffff:ffff")
                .is_none()
        );
        assert!(db.region("::").is_none());
    }

    #[test]
    fn ipv4_mapped_ipv6_is_looked_up_as_ipv4() {
        let db = Database::from_bytes(sample()).unwrap();
        assert_eq!(db.region("::ffff:10.1.2.3").unwrap().country, "US");
        assert_eq!(db.region("[::ffff:10.1.2.3]").unwrap().country, "US");
        assert!(db.region("::ffff:11.0.0.1").is_none());
    }

    #[test]
    fn label_names_the_region_only_when_there_is_one() {
        let named = Region {
            country: "US".into(),
            name: "California".into(),
            latitude: 0.0,
            longitude: 0.0,
        };
        let bare = Region {
            country: "US".into(),
            name: String::new(),
            latitude: 0.0,
            longitude: 0.0,
        };
        assert_eq!(named.label(), "California, US");
        assert_eq!(bare.label(), "US");
    }

    /// A corrupt header claiming billions of regions must be refused, not reserve memory for them.
    #[test]
    fn rejects_an_impossible_region_count() {
        let mut data = sample();
        data[6..10].copy_from_slice(&[0xFF; 4]);
        assert_eq!(
            Database::from_bytes(data).unwrap_err(),
            GeoIpError::Malformed
        );
    }

    #[test]
    fn rejects_truncated_and_foreign_files() {
        let mut data = sample();
        data.pop();
        assert_eq!(
            Database::from_bytes(data).unwrap_err(),
            GeoIpError::Malformed
        );
        let mut longer = sample();
        longer.push(0);
        assert_eq!(
            Database::from_bytes(longer).unwrap_err(),
            GeoIpError::Malformed
        );
        assert_eq!(
            Database::from_bytes(b"nope".to_vec()).unwrap_err(),
            GeoIpError::Malformed
        );
        assert_eq!(
            Database::from_bytes(Vec::new()).unwrap_err(),
            GeoIpError::Malformed
        );
        let mut wrong_version = sample();
        wrong_version[4] = 2;
        assert_eq!(
            Database::from_bytes(wrong_version).unwrap_err(),
            GeoIpError::Malformed
        );
    }

    #[test]
    fn rejects_range_counts_that_do_not_fit_the_file() {
        let mut data = sample();
        data[10..14].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            Database::from_bytes(data).unwrap_err(),
            GeoIpError::Malformed
        );
    }

    #[test]
    fn an_out_of_range_region_index_is_unknown() {
        let data = build_cgip(&[("US", 0, 0, "")], &[(0, 5)], &[], 202610);
        let db = Database::from_bytes(data).unwrap();
        assert!(db.region("1.2.3.4").is_none());
    }

    #[test]
    fn an_empty_database_is_valid_and_knows_nothing() {
        let db = Database::from_bytes(build_cgip(&[], &[], &[], 202611)).unwrap();
        assert_eq!(db.month(), 202611);
        assert!(db.region("8.8.8.8").is_none());
        assert!(db.region("2001:db8::1").is_none());
    }
}
