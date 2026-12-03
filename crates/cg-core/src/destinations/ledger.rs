//! Bytes sent and received through the phone per destination address in one
//! session, for the destination map. Memory only. Ported from CellProxy
//! DesktopCore DestinationLedger.swift.

use super::Names;
use cg_map::places::{Path, Total};
use cg_map::site::site;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};
use std::time::{Instant, SystemTime};

/// Most addresses kept; past it the busier half stays.
pub const LEDGER_LIMIT: usize = 2000;

struct Entry {
    up: u64,
    down: u64,
    /// The last site known for the address: names expire with their TTL while a
    /// connection can outlive it.
    site: String,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<IpAddr, Entry>,
    started: Option<SystemTime>,
}

/// Bytes through the phone per destination address. Thread-safe; the lock is held
/// only for one map update, and never while the name table is asked.
pub struct Ledger {
    limit: usize,
    inner: Mutex<Inner>,
}

impl Ledger {
    pub fn new(limit: usize) -> Ledger {
        Ledger {
            limit: limit.max(2),
            inner: Mutex::new(Inner::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Adds bytes for `address`, all through the phone. A new address has its site
    /// looked up once, outside the lock.
    pub fn record(&self, address: IpAddr, upload: u64, download: u64, names: &Names, now: Instant) {
        if upload == 0 && download == 0 {
            return;
        }
        let address = address.to_canonical();
        let known = self.lock().entries.contains_key(&address);
        let site = if known {
            String::new()
        } else {
            site_of(address, names, now)
        };
        let mut inner = self.lock();
        if inner.started.is_none() {
            inner.started = Some(SystemTime::now());
        }
        let entry = inner.entries.entry(address).or_insert(Entry {
            up: 0,
            down: 0,
            site,
        });
        entry.up = entry.up.saturating_add(upload);
        entry.down = entry.down.saturating_add(download);
        if inner.entries.len() > self.limit {
            // Keep the busier half, as the phone's tally does; runs once per limit / 2
            // new addresses.
            let mut all: Vec<_> = inner.entries.drain().collect();
            all.sort_unstable_by_key(|(_, e)| std::cmp::Reverse(e.up.saturating_add(e.down)));
            all.truncate(self.limit / 2);
            inner.entries = all.into_iter().collect();
        }
    }

    /// Every address's bytes, with its site refreshed from the names learned since.
    pub fn totals(&self, names: &Names, now: Instant) -> Vec<Total> {
        let snapshot: Vec<(IpAddr, u64, u64, String)> = self
            .lock()
            .entries
            .iter()
            .map(|(a, e)| (*a, e.up, e.down, e.site.clone()))
            .collect();
        let mut learned = Vec::new();
        let totals = snapshot
            .into_iter()
            .map(|(address, up, down, kept)| {
                let live = site_of(address, names, now);
                let site = if live.is_empty() || live == kept {
                    kept
                } else {
                    learned.push((address, live.clone()));
                    live
                };
                Total {
                    site,
                    address: address.to_string(),
                    path: Path::Phone,
                    uploaded: up,
                    downloaded: down,
                }
            })
            .collect();
        if !learned.is_empty() {
            let mut inner = self.lock();
            for (address, site) in learned {
                if let Some(entry) = inner.entries.get_mut(&address) {
                    entry.site = site;
                }
            }
        }
        totals
    }

    /// When the first bytes were recorded, i.e. since when the totals count.
    pub fn started_at(&self) -> Option<SystemTime> {
        self.lock().started
    }
}

/// The site for an address's current name; empty when none is known.
fn site_of(address: IpAddr, names: &Names, now: Instant) -> String {
    names
        .host(address, now)
        .and_then(|host| site(&host))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_map::places::Path;
    use std::time::Duration;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn bytes_of(totals: &[Total], address: &str) -> Option<(u64, u64)> {
        totals
            .iter()
            .find(|t| t.address == address)
            .map(|t| (t.uploaded, t.downloaded))
    }

    #[test]
    fn limit_keeps_the_busier_half() {
        let names = Names::new(16);
        let ledger = Ledger::new(4);
        let now = Instant::now();
        for (address, bytes) in [
            ("192.0.2.1", 10),
            ("192.0.2.2", 50),
            ("192.0.2.3", 20),
            ("192.0.2.4", 40),
            ("192.0.2.5", 30),
        ] {
            ledger.record(ip(address), bytes, 0, &names, now);
        }
        let mut totals = ledger.totals(&names, now);
        totals.sort_by(|a, b| a.address.cmp(&b.address));
        let kept: Vec<_> = totals.iter().map(|t| t.address.as_str()).collect();
        assert_eq!(kept, ["192.0.2.2", "192.0.2.4"]);
        assert_eq!(bytes_of(&totals, "192.0.2.2"), Some((50, 0)));
    }

    #[test]
    fn records_add_up_per_address_through_the_phone() {
        let names = Names::new(16);
        let ledger = Ledger::new(LEDGER_LIMIT);
        let now = Instant::now();
        ledger.record(ip("192.0.2.1"), 100, 0, &names, now);
        ledger.record(ip("192.0.2.1"), 0, 300, &names, now);
        // An IPv4-mapped IPv6 address is the same destination.
        ledger.record(ip("::ffff:192.0.2.1"), 1, 2, &names, now);
        ledger.record(ip("2001:db8::1"), 5, 6, &names, now);
        // Nothing moved: no entry.
        ledger.record(ip("192.0.2.9"), 0, 0, &names, now);
        let totals = ledger.totals(&names, now);
        assert_eq!(totals.len(), 2);
        assert_eq!(bytes_of(&totals, "192.0.2.1"), Some((101, 302)));
        assert_eq!(bytes_of(&totals, "2001:db8::1"), Some((5, 6)));
        assert!(totals.iter().all(|t| t.path == Path::Phone));
    }

    #[test]
    fn site_is_refreshed_from_names_on_read() {
        let names = Names::new(16);
        let ledger = Ledger::new(LEDGER_LIMIT);
        let now = Instant::now();
        let address = ip("192.0.2.1");

        // Unknown when first seen: no site yet.
        ledger.record(address, 10, 10, &names, now);
        assert_eq!(ledger.totals(&names, now)[0].site, "");

        // Learned later: the read picks it up.
        names.learn_host("www.example.com", address, now);
        assert_eq!(ledger.totals(&names, now)[0].site, "example.com");

        // A newer name replaces it.
        names.learn_host("video.example.org", address, now);
        assert_eq!(ledger.totals(&names, now)[0].site, "example.org");

        // Once the name expires the entry keeps the last site it had.
        let later = now + Duration::from_secs(3600 * 2);
        assert_eq!(ledger.totals(&names, later)[0].site, "example.org");
    }

    #[test]
    fn site_is_looked_up_on_first_traffic() {
        let names = Names::new(16);
        let ledger = Ledger::new(LEDGER_LIMIT);
        let now = Instant::now();
        let address = ip("192.0.2.1");
        names.learn_host("cdn.example.net", address, now);
        ledger.record(address, 1, 0, &names, now);
        // Read after the name expired: the site found on first traffic stays.
        let later = now + Duration::from_secs(3600 * 2);
        assert_eq!(ledger.totals(&names, later)[0].site, "example.net");
    }

    #[test]
    fn started_at_is_first_traffic() {
        let names = Names::new(16);
        let ledger = Ledger::new(LEDGER_LIMIT);
        let now = Instant::now();
        assert_eq!(ledger.started_at(), None);
        ledger.record(ip("192.0.2.1"), 0, 0, &names, now);
        assert_eq!(ledger.started_at(), None, "no bytes, no start");

        let before = SystemTime::now();
        ledger.record(ip("192.0.2.1"), 0, 5, &names, now);
        let after = SystemTime::now();
        let started = ledger.started_at().unwrap();
        assert!(before <= started && started <= after);

        std::thread::sleep(Duration::from_millis(20));
        ledger.record(ip("192.0.2.2"), 5, 0, &names, now);
        assert_eq!(ledger.started_at(), Some(started));
    }
}
