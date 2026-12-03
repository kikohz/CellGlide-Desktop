//! The site a TCP connection is for, from the first bytes the client sends: the
//! TLS ClientHello's server name, or an HTTP/1.x Host header. Pure; never
//! consumes or waits for anything.

use super::clean_name;

const METHODS: [&[u8]; 8] = [
    b"GET ",
    b"POST ",
    b"HEAD ",
    b"PUT ",
    b"DELETE ",
    b"OPTIONS ",
    b"PATCH ",
    b"CONNECT ",
];
const MAX_HTTP_HEAD: usize = 8192;
const MAX_TLS_RECORD: usize = 16384;

/// The lowercase host name (no port, no trailing dot) named by the first bytes of
/// a connection, or `None` for anything else: another protocol, an incomplete
/// record, an address instead of a name, or a malformed or unsafe name.
pub fn host(first: &[u8]) -> Option<String> {
    match *first.first()? {
        0x16 => tls(first),
        _ if METHODS.iter().any(|m| first.starts_with(m)) => http(first),
        _ => None,
    }
}

fn be16(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(*b.get(at)?) << 8 | usize::from(*b.get(at + 1)?))
}

/// Skips a length-prefixed field (1 or 2 byte length) at `*p`.
fn skip(b: &[u8], p: &mut usize, width: usize) -> Option<()> {
    let n = if width == 1 {
        usize::from(*b.get(*p)?)
    } else {
        be16(b, *p)?
    };
    *p += width + n;
    (*p <= b.len()).then_some(())
}

fn tls(b: &[u8]) -> Option<String> {
    if *b.get(1)? != 3 {
        return None;
    }
    let length = be16(b, 3)?;
    if length > MAX_TLS_RECORD || b.len() < 5 + length {
        return None;
    }
    let mut p = 5;
    if *b.get(p)? != 1 || p + 4 > b.len() {
        return None;
    }
    p += 4 + 2 + 32;
    skip(b, &mut p, 1)?; // session id
    skip(b, &mut p, 2)?; // cipher suites
    skip(b, &mut p, 1)?; // compression methods
    let end = b.len().min(p + 2 + be16(b, p)?);
    p += 2;
    while p + 4 <= end {
        let kind = be16(b, p)?;
        let size = be16(b, p + 2)?;
        p += 4;
        if p + size > end {
            return None;
        }
        if kind == 0 && size >= 5 && b[p + 2] == 0 {
            let name_length = be16(b, p + 3)?;
            if p + 5 + name_length > end {
                return None;
            }
            return clean_name(&b[p + 5..p + 5 + name_length]);
        }
        p += size;
    }
    None
}

fn http(b: &[u8]) -> Option<String> {
    let head = &b[..b.len().min(MAX_HTTP_HEAD)];
    // Only CRLF-terminated lines are examined: the first is the request line and
    // the last piece is the unterminated tail, which may be a partial header.
    let mut lines: Vec<&[u8]> = head.split(|&c| c == b'\n').collect();
    lines.pop();
    for line in lines.iter().skip(1) {
        let line = line.strip_suffix(b"\r")?;
        if line.is_empty() {
            return None;
        }
        if line.len() >= 5 && line[..5].eq_ignore_ascii_case(b"host:") {
            let mut value = line[5..].trim_ascii();
            if value.first() == Some(&b'[') {
                return None;
            }
            if let Some(colon) = value.iter().rposition(|&c| c == b':') {
                value = &value[..colon];
            }
            return clean_name(value);
        }
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn u16b(v: usize) -> [u8; 2] {
        [(v >> 8) as u8, v as u8]
    }

    /// A minimal TLS 1.2-framed ClientHello, optionally with SNI; `padding` adds a
    /// dummy extension so the record can be larger than one TCP segment.
    pub(crate) fn client_hello(sni: Option<&str>, padding: usize) -> Vec<u8> {
        let mut ext = Vec::new();
        if let Some(sni) = sni {
            let name = sni.as_bytes();
            let mut list = vec![0];
            list.extend(u16b(name.len()));
            list.extend(name);
            ext.extend(u16b(0));
            ext.extend(u16b(list.len() + 2));
            ext.extend(u16b(list.len()));
            ext.extend(list);
        }
        if padding > 0 {
            ext.extend(u16b(21));
            ext.extend(u16b(padding));
            ext.extend(vec![0; padding]);
        }
        let mut body = vec![3, 3];
        body.extend([7u8; 32]);
        body.push(0);
        body.extend(u16b(2));
        body.extend([0x13, 0x01, 1, 0]);
        body.extend(u16b(ext.len()));
        body.extend(ext);
        let mut handshake = vec![1, 0];
        handshake.extend(u16b(body.len()));
        handshake.extend(body);
        let mut record = vec![0x16, 3, 1];
        record.extend(u16b(handshake.len()));
        record.extend(handshake);
        record
    }

    fn peek(s: &str) -> Option<String> {
        host(s.as_bytes())
    }

    #[test]
    fn reads_sni() {
        assert_eq!(
            host(&client_hello(Some("WWW.YouTube.com"), 0)).as_deref(),
            Some("www.youtube.com")
        );
    }

    #[test]
    fn split_client_hello() {
        let hello = client_hello(Some("rr1.googlevideo.com"), 1600);
        assert_eq!(host(&hello[..1400]), None);
        assert_eq!(host(&hello).as_deref(), Some("rr1.googlevideo.com"));
        assert_eq!(host(&hello[..3]), None);
    }

    #[test]
    fn peek_fragmented_client_hello_returns_none() {
        let hello = client_hello(Some("example.com"), 0);
        assert_eq!(host(&hello[..20]), None);
    }

    #[test]
    fn no_sni() {
        assert_eq!(host(&client_hello(None, 0)), None);
    }

    #[test]
    fn http_host() {
        assert_eq!(
            peek("GET / HTTP/1.1\r\nHost: Example.com:8080\r\nAccept: */*\r\n\r\n").as_deref(),
            Some("example.com")
        );
        assert_eq!(peek("POST /x HTTP/1.1\r\nUser-Agent: a\r\n"), None);
        assert_eq!(
            peek("GET / HTTP/1.1\r\nHost: [2001:db8::1]:80\r\n\r\n"),
            None,
            "an address is not a name"
        );
    }

    #[test]
    fn other_protocols() {
        assert_eq!(peek("SSH-2.0-OpenSSH_9.6\r\n"), None);
        assert_eq!(
            host(&[0x16, 3, 3, 0, 5, 2, 0, 0, 1, 0]),
            None,
            "a handshake that isn't a ClientHello"
        );
        assert_eq!(host(&[]), None);
    }

    #[test]
    fn unterminated_host_line_is_none() {
        assert_eq!(
            peek("GET / HTTP/1.1\r\nHost: exam"),
            None,
            "a partial name must not be used"
        );
        assert_eq!(peek("GET / HTTP/1.1\r\nHost:"), None);
    }

    #[test]
    fn blank_line_without_host_is_none() {
        assert_eq!(peek("GET / HTTP/1.1\r\n\r\n"), None);
    }

    #[test]
    fn address_host_is_none() {
        assert_eq!(peek("GET / HTTP/1.1\r\nHost: 1.2.3.4:80\r\n\r\n"), None);
    }

    #[test]
    fn trailing_dot_is_dropped() {
        assert_eq!(
            peek("GET / HTTP/1.1\r\nHost: a.example.com.\r\n\r\n").as_deref(),
            Some("a.example.com")
        );
    }

    #[test]
    fn every_prefix_does_not_crash() {
        let hello = client_hello(Some("a.example.com"), 300);
        for n in 0..=hello.len() {
            let _ = host(&hello[..n]);
        }
        let request = b"GET / HTTP/1.1\r\nHost: a.example.com\r\nAccept: */*\r\n\r\n";
        for n in 0..=request.len() {
            let _ = host(&request[..n]);
        }
    }

    #[test]
    fn peek_rejects_control_chars_and_overlong_names() {
        let long = "a".repeat(254);
        assert_eq!(host(&client_hello(Some(&long), 0)), None);
        let ok = format!("{}.com", "a".repeat(240));
        assert!(host(&client_hello(Some(&ok), 0)).is_some());
        assert_eq!(host(&client_hello(Some("a\0b.com"), 0)), None);
        assert_eq!(host(&client_hello(Some("a\rb.com"), 0)), None);
        assert_eq!(host(&client_hello(Some("a\nb.com"), 0)), None);
        assert_eq!(
            peek(&format!("GET / HTTP/1.1\r\nHost: {long}\r\n\r\n")),
            None
        );
        assert_eq!(peek("GET / HTTP/1.1\r\nHost: a\0b.com\r\n\r\n"), None);
    }

    #[test]
    fn non_ascii_and_ipv6_hosts_are_not_names() {
        assert_eq!(host(&client_hello(Some("caf\u{e9}.com"), 0)), None);
        let mut hello = client_hello(Some("abc.com"), 0);
        let at = hello.len() - 3;
        hello[at] = 0xff;
        assert_eq!(host(&hello), None, "lossy U+FFFD is no name");
        assert_eq!(
            peek(
                "GET / HTTP/1.1
Host: ::1

"
            ),
            None
        );
        assert_eq!(
            peek(
                "GET / HTTP/1.1
Host: 2001:db8::1

"
            ),
            None
        );
        assert_eq!(
            peek(
                "GET / HTTP/1.1
Host: a.com:80:90

"
            ),
            None
        );
    }

    #[test]
    fn peek_survives_arbitrary_bytes() {
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let hello = client_hello(Some("a.example.com"), 40);
        for i in 0..10_000 {
            let len = (next() % 600) as usize;
            let mut bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            match i % 3 {
                0 => {}
                1 => {
                    // Mutated ClientHello: valid framing with random damage.
                    bytes = hello.clone();
                    for _ in 0..3 {
                        let at = (next() as usize) % bytes.len();
                        bytes[at] = next() as u8;
                    }
                }
                _ => {
                    let mut with_prefix = b"GET / HTTP/1.1\r\nHost: ".to_vec();
                    with_prefix.extend(bytes);
                    bytes = with_prefix;
                }
            }
            let _ = host(&bytes);
        }
    }
}
