//! Which site a connection is for: names learned from DNS answers and from a
//! connection's first bytes. Memory only; nothing here logs a name or address.

pub mod dns;
pub mod host_peek;
mod ledger;
mod names;
pub(crate) mod relay;

pub use ledger::{LEDGER_LIMIT, Ledger};
pub use names::{NAMES_CAPACITY, Names};

use crate::resolver::{BoxFuture, Upstream};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The longest host name, without a trailing dot.
pub(crate) const MAX_NAME: usize = 253;

/// A byte that may appear in a name: printable ASCII only, so no control
/// characters, spaces or non-ASCII (which a lossy decode would turn into U+FFFD).
pub(crate) fn is_name_byte(c: u8) -> bool {
    c.is_ascii_graphic()
}

/// The one rule for a name from the network (DNS question or first bytes): one
/// trailing dot dropped, lowercased, non-empty, at most 253 bytes, name bytes
/// only, no `:` (so an IPv6 literal or a leftover port is no name), and not an
/// IP address. `None` otherwise.
pub(crate) fn clean_name(raw: &[u8]) -> Option<String> {
    let raw = raw.strip_suffix(b".").unwrap_or(raw);
    if raw.is_empty() || raw.len() > MAX_NAME || !raw.iter().all(|&c| is_name_byte(c) && c != b':')
    {
        return None;
    }
    let name = std::str::from_utf8(raw).ok()?.to_ascii_lowercase();
    name.parse::<std::net::IpAddr>().is_err().then_some(name)
}

/// Hosts whose connections CellGlide makes for itself (speed test, IP database):
/// relayed and counted locally like any other, but never written to the ledger.
const OWN_HOSTS: [&str; 2] = ["speed.cloudflare.com", "geoip.cellglide.com"];

/// Whether a connection stays off the ledger: DNS (port 53), or a first-bytes host
/// that is one of CellGlide's own (any case, one trailing dot allowed).
pub fn excluded(port: u16, host: Option<&str>) -> bool {
    if port == 53 {
        return true;
    }
    let Some(host) = host else {
        return false;
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    OWN_HOSTS.iter().any(|own| own.eq_ignore_ascii_case(host))
}

/// One phone session's destination map: what was sent where, the names learned for
/// it, and the exit address. Memory only; a new session gets a new one.
pub struct SessionMap {
    pub generation: u64,
    pub ledger: Ledger,
    pub names: Names,
    exit_ip: Mutex<Option<String>>,
}

impl SessionMap {
    pub fn new(generation: u64) -> Arc<SessionMap> {
        Arc::new(SessionMap {
            generation,
            ledger: Ledger::new(LEDGER_LIMIT),
            names: Names::new(NAMES_CAPACITY),
            exit_ip: Mutex::new(None),
        })
    }

    pub fn set_exit_ip(&self, ip: Option<String>) {
        *self.exit_ip.lock().unwrap_or_else(|e| e.into_inner()) = ip;
    }

    pub fn exit_ip(&self) -> Option<String> {
        self.exit_ip
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// An upstream that teaches the session's names from every answer it passes back,
/// unchanged.
pub struct LearningUpstream<U: Upstream> {
    inner: U,
    session: Arc<SessionMap>,
}

impl<U: Upstream> LearningUpstream<U> {
    pub fn new(inner: U, session: Arc<SessionMap>) -> LearningUpstream<U> {
        LearningUpstream { inner, session }
    }
}

impl<U: Upstream> Upstream for LearningUpstream<U> {
    fn exchange(&self, query: Vec<u8>) -> BoxFuture<'_, Option<Vec<u8>>> {
        Box::pin(async move {
            let reply = self.inner.exchange(query).await;
            if let Some(reply) = &reply {
                self.session.names.learn_reply(reply, Instant::now());
            }
            reply
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::destinations::dns::tests::dns_reply;

    #[test]
    fn excluded_covers_dns_and_own_hosts() {
        assert!(excluded(53, None));
        assert!(excluded(53, Some("example.com")));
        assert!(excluded(443, Some("speed.cloudflare.com")));
        assert!(excluded(443, Some("Speed.Cloudflare.COM.")));
        assert!(excluded(443, Some("geoip.cellglide.com")));
        assert!(excluded(80, Some("GEOIP.cellglide.com.")));
        assert!(!excluded(443, None));
        assert!(!excluded(443, Some("cloudflare.com")));
        assert!(!excluded(443, Some("x.speed.cloudflare.com")));
        assert!(!excluded(443, Some("speed.cloudflare.com..")));
        assert!(!excluded(5353, Some("example.com")));
    }

    #[test]
    fn session_map_keeps_its_exit_ip() {
        let map = SessionMap::new(7);
        assert_eq!(map.generation, 7);
        assert_eq!(map.exit_ip(), None);
        map.set_exit_ip(Some("203.0.113.9".into()));
        assert_eq!(map.exit_ip().as_deref(), Some("203.0.113.9"));
        map.set_exit_ip(None);
        assert_eq!(map.exit_ip(), None);
    }

    struct Fixed(Option<Vec<u8>>);

    impl Upstream for Fixed {
        fn exchange(&self, _query: Vec<u8>) -> BoxFuture<'_, Option<Vec<u8>>> {
            let reply = self.0.clone();
            Box::pin(async move { reply })
        }
    }

    #[tokio::test]
    async fn learning_upstream_teaches_names_and_passes_answers_through() {
        let reply = dns_reply("www.example.com", None, &["192.0.2.7"], &[], 300);
        let map = SessionMap::new(1);
        let upstream = LearningUpstream::new(Fixed(Some(reply.clone())), map.clone());
        assert_eq!(upstream.exchange(vec![1, 2, 3]).await, Some(reply));
        assert_eq!(
            map.names
                .host("192.0.2.7".parse().unwrap(), Instant::now())
                .as_deref(),
            Some("www.example.com")
        );

        let silent = LearningUpstream::new(Fixed(None), map.clone());
        assert_eq!(silent.exchange(vec![1]).await, None);
    }
}
