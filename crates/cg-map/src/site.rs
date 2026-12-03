//! Reduces a destination host to its registrable domain ("video.example.co.uk" ->
//! "example.co.uk"). Only this coarse name is kept, never full hostnames or URLs.
//! Ported from CellProxy's TrafficSite.swift.

use std::net::{Ipv4Addr, Ipv6Addr};

/// Common two-label public suffixes; anything else is treated as a one-label TLD.
const SECOND_LEVEL_SUFFIXES: &[&str] = &[
    "com.cn", "net.cn", "org.cn", "gov.cn", "edu.cn", "ac.cn", "com.hk", "net.hk", "org.hk",
    "edu.hk", "gov.hk", "com.tw", "net.tw", "org.tw", "edu.tw", "gov.tw", "com.mo", "com.sg",
    "edu.sg", "gov.sg", "com.my", "co.jp", "ne.jp", "or.jp", "ac.jp", "go.jp", "co.kr", "or.kr",
    "ac.kr", "go.kr", "co.uk", "org.uk", "ac.uk", "gov.uk", "com.au", "net.au", "org.au", "edu.au",
    "gov.au", "co.nz", "co.in", "co.id", "co.th", "com.br", "com.mx", "com.ar", "com.tr", "com.vn",
    "com.ph",
];

/// Spaces and tabs (Foundation's `CharacterSet.whitespaces`), not line breaks.
fn is_blank(c: char) -> bool {
    c == '\t'
        || (c.is_whitespace()
            && !matches!(
                c,
                '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
            ))
}

/// The registrable domain of `host`, or `None` for IP addresses, single labels and malformed names.
pub fn site(host: &str) -> Option<String> {
    let lowered = host.to_lowercase();
    let trimmed = lowered.trim_matches(is_blank);
    let name = trimmed.strip_suffix('.').unwrap_or(trimmed);
    let bare = name.trim_matches(|c| c == '[' || c == ']');
    if bare.is_empty() || bare.parse::<Ipv4Addr>().is_ok() || bare.parse::<Ipv6Addr>().is_ok() {
        return None;
    }
    let labels: Vec<&str> = name.split('.').collect();
    if labels.len() < 2
        || !labels
            .iter()
            .all(|l| !l.is_empty() && l.chars().count() <= 63)
        || name.chars().count() > 253
    {
        return None;
    }
    let last_two = labels[labels.len() - 2..].join(".");
    let count = if labels.len() >= 3 && SECOND_LEVEL_SUFFIXES.contains(&last_two.as_str()) {
        3
    } else {
        2
    };
    Some(labels[labels.len() - count..].join("."))
}

#[cfg(test)]
mod tests {
    use super::site;

    #[test]
    fn registrable_domains() {
        assert_eq!(
            site("rr3---sn-abc.googlevideo.com").as_deref(),
            Some("googlevideo.com")
        );
        assert_eq!(site("WWW.BBC.CO.UK.").as_deref(), Some("bbc.co.uk"));
        assert_eq!(site("img.alicdn.com").as_deref(), Some("alicdn.com"));
        assert_eq!(site("news.sina.com.cn").as_deref(), Some("sina.com.cn"));
        assert_eq!(site("17.253.144.10"), None);
        assert_eq!(site("2001:db8::1"), None);
        assert_eq!(site("[2001:db8::1]"), None);
        assert_eq!(site("localhost"), None);
    }

    #[test]
    fn trailing_dot_and_bracketed_loopback() {
        assert_eq!(
            site("speed.cloudflare.com.").as_deref(),
            Some("cloudflare.com")
        );
        assert_eq!(site("[::1]"), None);
    }
}
