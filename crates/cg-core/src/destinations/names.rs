//! Address -> the name the computer asked for, learned from DNS answers on
//! their way back and from first bytes. Bounded; DNS entries live for the
//! record's TTL clamped to 1 min - 1 h. Thread-safe.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::dns;

/// Most names kept; the oldest learned go first.
pub const NAMES_CAPACITY: usize = 8192;
const MIN_TTL: u32 = 60;
const MAX_TTL: u32 = 3600;
const HOST_TTL: Duration = Duration::from_secs(600);

struct Entry {
    host: String,
    expires: Instant,
    seq: u64,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<IpAddr, Entry>,
    /// Learn order as (address, seq). A slot is live only while the entry for
    /// that address still carries the same seq; re-learning or expiring an
    /// address leaves its old slot stale.
    order: VecDeque<(IpAddr, u64)>,
    next_seq: u64,
}

impl Inner {
    fn insert(&mut self, host: &str, address: IpAddr, expires: Instant) {
        self.next_seq += 1;
        let seq = self.next_seq;
        self.entries.insert(
            address,
            Entry {
                host: host.to_owned(),
                expires,
                seq,
            },
        );
        self.order.push_back((address, seq));
    }

    fn trim(&mut self, capacity: usize) {
        while self.entries.len() > capacity {
            let Some((address, seq)) = self.order.pop_front() else {
                break;
            };
            if self.entries.get(&address).is_some_and(|e| e.seq == seq) {
                self.entries.remove(&address);
            }
        }
        if self.order.len() > capacity.saturating_mul(2) {
            let entries = &self.entries;
            self.order
                .retain(|(a, s)| entries.get(a).is_some_and(|e| e.seq == *s));
        }
    }
}

pub struct Names {
    capacity: usize,
    inner: Mutex<Inner>,
}

impl Names {
    pub fn new(capacity: usize) -> Names {
        Names {
            capacity,
            inner: Mutex::new(Inner::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Learns the asked name for each A / AAAA answer in a DNS reply.
    pub fn learn_reply(&self, reply: &[u8], now: Instant) {
        let Some((name, records)) = dns::answers(reply) else {
            return;
        };
        if name.is_empty() {
            return;
        }
        let mut inner = self.lock();
        for (address, ttl) in records {
            let ttl = Duration::from_secs(u64::from(ttl.clamp(MIN_TTL, MAX_TTL)));
            inner.insert(&name, address.to_canonical(), now + ttl);
        }
        inner.trim(self.capacity);
    }

    /// Records a name read from a connection's first bytes. Same table, cap and
    /// eviction as DNS-learned names, and it replaces a DNS-learned one.
    pub fn learn_host(&self, host: &str, address: IpAddr, now: Instant) {
        if host.is_empty() {
            return;
        }
        let mut inner = self.lock();
        inner.insert(host, address.to_canonical(), now + HOST_TTL);
        inner.trim(self.capacity);
    }

    pub fn host(&self, address: IpAddr, now: Instant) -> Option<String> {
        let key = address.to_canonical();
        let mut inner = self.lock();
        let entry = inner.entries.get(&key)?;
        if entry.expires <= now {
            inner.entries.remove(&key);
            return None;
        }
        Some(entry.host.clone())
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock().entries.len()
    }

    #[cfg(test)]
    fn order_len(&self) -> usize {
        self.lock().order.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::destinations::dns::tests::dns_reply;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn learns_and_expires() {
        let t0 = Instant::now();
        let names = Names::new(100);
        names.learn_reply(
            &dns_reply("video.example.com", None, &["10.0.0.1"], &[], 30),
            t0,
        );
        assert_eq!(
            names.host(ip("10.0.0.1"), t0).as_deref(),
            Some("video.example.com")
        );
        assert!(
            names
                .host(ip("10.0.0.1"), t0 + Duration::from_secs(59))
                .is_some()
        );
        assert!(
            names
                .host(ip("10.0.0.1"), t0 + Duration::from_secs(61))
                .is_none()
        );
        names.learn_reply(
            &dns_reply("long.example.com", None, &["10.0.0.2"], &[], 86400),
            t0,
        );
        assert!(
            names
                .host(ip("10.0.0.2"), t0 + Duration::from_secs(3601))
                .is_none()
        );
    }

    #[test]
    fn ttl_is_clamped() {
        let t0 = Instant::now();
        let names = Names::new(100);
        names.learn_reply(&dns_reply("low.com", None, &["10.0.9.1"], &[], 5), t0);
        names.learn_reply(&dns_reply("high.com", None, &["10.0.9.2"], &[], 99_999), t0);
        assert!(
            names
                .host(ip("10.0.9.1"), t0 + Duration::from_secs(59))
                .is_some()
        );
        assert!(
            names
                .host(ip("10.0.9.2"), t0 + Duration::from_secs(3599))
                .is_some()
        );
        assert!(
            names
                .host(ip("10.0.9.1"), t0 + Duration::from_secs(60))
                .is_none()
        );
        assert!(
            names
                .host(ip("10.0.9.2"), t0 + Duration::from_secs(3600))
                .is_none()
        );
    }

    #[test]
    fn relearned_entry_is_not_evicted_by_its_stale_slot() {
        let t0 = Instant::now();
        let names = Names::new(2);
        names.learn_reply(&dns_reply("a.com", None, &["10.0.2.1"], &[], 60), t0);
        names.learn_reply(&dns_reply("b.com", None, &["10.0.2.2"], &[], 300), t0);
        let t1 = t0 + Duration::from_secs(61);
        assert!(names.host(ip("10.0.2.1"), t1).is_none());
        names.learn_reply(&dns_reply("a.com", None, &["10.0.2.1"], &[], 300), t1);
        names.learn_reply(&dns_reply("c.com", None, &["10.0.2.3"], &[], 300), t1);
        assert_eq!(names.len(), 2);
        assert_eq!(names.host(ip("10.0.2.1"), t1).as_deref(), Some("a.com"));
        assert!(names.host(ip("10.0.2.2"), t1).is_none());
        assert_eq!(names.host(ip("10.0.2.3"), t1).as_deref(), Some("c.com"));
    }

    #[test]
    fn order_list_stays_bounded_under_churn() {
        let t0 = Instant::now();
        let names = Names::new(4);
        for i in 1..=100 {
            let address = format!("10.0.3.{i}");
            names.learn_reply(
                &dns_reply(&format!("h{i}.com"), None, &[&address], &[], 300),
                t0,
            );
        }
        assert_eq!(names.len(), 4);
        assert!(names.order_len() <= 3 * 4 + 1);
        assert_eq!(
            names.host(ip("10.0.3.100"), t0).as_deref(),
            Some("h100.com")
        );
    }

    #[test]
    fn oldest_learned_is_evicted_past_capacity() {
        let t0 = Instant::now();
        let names = Names::new(3);
        names.learn_reply(
            &dns_reply("v6.example.com", None, &[], &["2001:DB8:0:0:0:0:0:1"], 300),
            t0,
        );
        assert_eq!(
            names.host(ip("2001:db8::1"), t0).as_deref(),
            Some("v6.example.com")
        );
        for i in 1..=3 {
            names.learn_host(&format!("n{i}.com"), ip(&format!("10.0.1.{i}")), t0);
        }
        assert_eq!(names.len(), 3);
        assert!(
            names.host(ip("2001:db8::1"), t0).is_none(),
            "oldest went first"
        );
        assert_eq!(names.host(ip("10.0.1.3"), t0).as_deref(), Some("n3.com"));
    }

    #[test]
    fn learn_host_shares_the_table_and_expires() {
        let t0 = Instant::now();
        let names = Names::new(3);
        names.learn_host("www.example.com", ip("2001:DB8::0:7"), t0);
        assert_eq!(
            names.host(ip("2001:db8::7"), t0).as_deref(),
            Some("www.example.com")
        );
        names.learn_host("", ip("10.0.4.1"), t0);
        assert_eq!(names.len(), 1);
        names.learn_host("short.com", ip("10.0.4.9"), t0);
        assert!(
            names
                .host(ip("10.0.4.9"), t0 + Duration::from_secs(599))
                .is_some()
        );
        assert!(
            names
                .host(ip("10.0.4.9"), t0 + Duration::from_secs(601))
                .is_none()
        );
    }

    #[test]
    fn host_replaces_a_dns_learned_name() {
        let t0 = Instant::now();
        let names = Names::new(10);
        names.learn_reply(&dns_reply("cdn.net", None, &["10.0.5.1"], &[], 300), t0);
        names.learn_host("site.com", ip("10.0.5.1"), t0);
        assert_eq!(names.host(ip("10.0.5.1"), t0).as_deref(), Some("site.com"));
    }

    #[test]
    fn mapped_ipv4_hits_the_same_entry() {
        let t0 = Instant::now();
        let names = Names::new(10);
        names.learn_host("m.com", ip("10.0.6.1"), t0);
        assert_eq!(
            names.host(ip("::ffff:10.0.6.1"), t0).as_deref(),
            Some("m.com")
        );
        names.learn_host("n.com", ip("::ffff:10.0.6.2"), t0);
        assert_eq!(names.host(ip("10.0.6.2"), t0).as_deref(), Some("n.com"));
    }
}
