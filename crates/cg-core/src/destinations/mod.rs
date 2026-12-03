//! Which site a connection is for: names learned from DNS answers and from a
//! connection's first bytes. Memory only; nothing here logs a name or address.

pub mod dns;
pub mod host_peek;
mod names;

pub use names::{NAMES_CAPACITY, Names};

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
