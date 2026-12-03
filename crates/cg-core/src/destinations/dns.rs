//! Just enough DNS reading to learn which addresses a name resolved to.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use super::{MAX_NAME, clean_name, is_name_byte};

const MAX_POINTER_HOPS: usize = 16;

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    Some(usize::from(*b.get(i)?) << 8 | usize::from(*b.get(i + 1)?))
}

/// The asked name (lowercase) and its A / AAAA answers with their TTLs (any
/// owner, so CNAME chains count for the asked name). `None` for queries,
/// errors and anything malformed.
pub fn answers(reply: &[u8]) -> Option<(String, Vec<(IpAddr, u32)>)> {
    if reply.len() < 12 || reply[2] & 0x80 == 0 || reply[3] & 0x0f != 0 {
        return None;
    }
    if u16_at(reply, 4)? != 1 {
        return None;
    }
    let count = u16_at(reply, 6)?;
    let mut offset = 12;
    let name = clean_name(&read_name(reply, &mut offset)?)?;
    if offset + 4 > reply.len() {
        return None;
    }
    offset += 4;
    let mut records = Vec::new();
    for _ in 0..count {
        read_name(reply, &mut offset)?;
        if offset + 10 > reply.len() {
            return None;
        }
        let kind = u16_at(reply, offset)?;
        let ttl = u32::from_be_bytes(reply[offset + 4..offset + 8].try_into().ok()?);
        let length = u16_at(reply, offset + 8)?;
        offset += 10;
        let rdata = reply.get(offset..offset + length)?;
        match (kind, length) {
            (1, 4) => {
                let octets: [u8; 4] = rdata.try_into().ok()?;
                records.push((IpAddr::V4(Ipv4Addr::from(octets)), ttl));
            }
            (28, 16) => {
                let octets: [u8; 16] = rdata.try_into().ok()?;
                records.push((IpAddr::V6(Ipv6Addr::from(octets)), ttl));
            }
            _ => {}
        }
        offset += length;
    }
    Some((name, records))
}

/// Reads a possibly compressed name, advancing `offset` past it in place; follows
/// at most 16 pointers so a loop can't hang.
fn read_name(bytes: &[u8], offset: &mut usize) -> Option<Vec<u8>> {
    let mut name: Vec<u8> = Vec::new();
    let mut position = *offset;
    let mut jumped = false;
    let mut hops = 0;
    loop {
        let length = usize::from(*bytes.get(position)?);
        if length & 0xc0 == 0xc0 {
            let low = usize::from(*bytes.get(position + 1)?);
            if hops >= MAX_POINTER_HOPS {
                return None;
            }
            if !jumped {
                *offset = position + 2;
            }
            position = (length & 0x3f) << 8 | low;
            jumped = true;
            hops += 1;
            continue;
        }
        if length & 0xc0 != 0 {
            return None;
        }
        if length == 0 {
            if !jumped {
                *offset = position + 1;
            }
            break;
        }
        let label = bytes.get(position + 1..position + 1 + length)?;
        // A label is plain name bytes (no dot, so labels can't be faked), and the
        // whole name is capped as it grows so a hostile reply can't allocate much.
        if !label.iter().all(|&c| is_name_byte(c) && c != b'.') {
            return None;
        }
        if !name.is_empty() {
            name.push(b'.');
        }
        name.extend_from_slice(label);
        if name.len() > MAX_NAME {
            return None;
        }
        position += 1 + length;
    }
    Some(name)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn encode(name: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for label in name.split('.').filter(|l| !l.is_empty()) {
            out.push(label.len() as u8);
            out.extend_from_slice(label.as_bytes());
        }
        out.push(0);
        out
    }

    fn record(owner: &[u8], kind: u16, ttl: u32, rdata: &[u8]) -> Vec<u8> {
        let mut r = owner.to_vec();
        r.extend_from_slice(&kind.to_be_bytes());
        r.extend_from_slice(&[0, 1]);
        r.extend_from_slice(&ttl.to_be_bytes());
        r.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        r.extend_from_slice(rdata);
        r
    }

    /// A DNS reply with an optional CNAME and A / AAAA records under it; the
    /// first owner points back at the question (as resolvers send them).
    pub(crate) fn dns_reply(
        name: &str,
        cname: Option<&str>,
        a: &[&str],
        aaaa: &[&str],
        ttl: u32,
    ) -> Vec<u8> {
        let count = usize::from(cname.is_some()) + a.len() + aaaa.len();
        let mut reply = vec![0x12, 0x34, 0x81, 0x80, 0, 1, 0, count as u8, 0, 0, 0, 0];
        reply.extend(encode(name));
        reply.extend_from_slice(&[0, 1, 0, 1]);
        let question = [0xc0, 12];
        let mut owner = question.to_vec();
        if let Some(cname) = cname {
            reply.extend(record(&question, 5, ttl, &encode(cname)));
            owner = encode(cname);
        }
        for ip in a {
            let v: Ipv4Addr = ip.parse().unwrap();
            reply.extend(record(&owner, 1, ttl, &v.octets()));
        }
        for ip in aaaa {
            let v: Ipv6Addr = ip.parse().unwrap();
            reply.extend(record(&owner, 28, ttl, &v.octets()));
        }
        reply
    }

    #[test]
    fn parses_a_and_aaaa_under_the_asked_name() {
        let reply = dns_reply(
            "WWW.Example.com",
            Some("edge.cdn.net"),
            &["93.184.216.34"],
            &["2606:2800:220:1::248"],
            300,
        );
        let (name, records) = answers(&reply).unwrap();
        assert_eq!(name, "www.example.com");
        let addresses: Vec<IpAddr> = records.iter().map(|r| r.0).collect();
        assert_eq!(
            addresses,
            vec![
                "93.184.216.34".parse::<IpAddr>().unwrap(),
                "2606:2800:220:1::248".parse().unwrap()
            ]
        );
        assert!(records.iter().all(|r| r.1 == 300));
    }

    #[test]
    fn rejects_queries_errors_and_garbage() {
        let mut query = dns_reply("example.com", None, &["1.2.3.4"], &[], 300);
        query[2] = 0x01;
        assert!(answers(&query).is_none(), "not a response");
        let mut failed = dns_reply("example.com", None, &["1.2.3.4"], &[], 300);
        failed[3] = 0x83;
        assert!(answers(&failed).is_none(), "NXDOMAIN");
        assert!(answers(&[1, 2, 3]).is_none());
        let mut looped = dns_reply("example.com", None, &["1.2.3.4"], &[], 300);
        let n = looped.len();
        looped[n - 16] = 0xc0;
        looped[n - 15] = (n - 16) as u8;
        assert!(answers(&looped).is_none(), "self-referencing pointer");
    }

    #[test]
    fn dns_answers_handles_compression_and_cnames() {
        // Question www.example.com, then two CNAMEs whose targets are built from a
        // label plus a pointer to a name earlier in the packet, then an A record
        // whose owner is a pointer to the question.
        let mut reply = vec![0, 1, 0x81, 0x80, 0, 1, 0, 3, 0, 0, 0, 0];
        reply.extend(encode("www.example.com"));
        reply.extend_from_slice(&[0, 1, 0, 1]);
        // CNAME www -> "edge" + pointer to "example.com" (offset 16); the rdata
        // starts after this record's 2-byte owner and 10-byte header, so that is
        // where "edge.example.com" lives
        let edge_offset = reply.len() + 2 + 10;
        let mut cname1 = vec![4];
        cname1.extend_from_slice(b"edge");
        cname1.extend_from_slice(&[0xc0, 16]);
        reply.extend(record(&[0xc0, 12], 5, 120, &cname1));
        // CNAME (owner: pointer to "edge.example.com") -> "pop" + pointer to
        // "example.com"
        let mut cname2 = vec![3];
        cname2.extend_from_slice(b"pop");
        cname2.extend_from_slice(&[0xc0, 16]);
        reply.extend(record(&[0xc0, edge_offset as u8], 5, 120, &cname2));
        reply.extend(record(&[0xc0, 12], 1, 77, &[9, 8, 7, 6]));
        let (name, records) = answers(&reply).unwrap();
        assert_eq!(name, "www.example.com");
        assert_eq!(records, vec![("9.8.7.6".parse().unwrap(), 77)]);
    }

    fn reply_asking(name_bytes: &[u8]) -> Vec<u8> {
        let mut reply = vec![0, 1, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
        reply.extend_from_slice(name_bytes);
        reply.extend_from_slice(&[0, 1, 0, 1]);
        reply.extend(record(&[0xc0, 12], 1, 60, &[1, 2, 3, 4]));
        reply
    }

    fn label(bytes: &[u8]) -> Vec<u8> {
        let mut out = vec![bytes.len() as u8];
        out.extend_from_slice(bytes);
        out
    }

    #[test]
    fn overlong_names_are_refused_without_a_huge_allocation() {
        // 40 labels of 63 bytes: ~2.5 KB, far over 253.
        let mut name = Vec::new();
        for _ in 0..40 {
            name.extend(label(&[b'a'; 63]));
        }
        name.push(0);
        assert!(answers(&reply_asking(&name)).is_none());
        // Exactly at the limit is fine (3 x 63 + 1 x 61 + 3 dots = 253).
        let mut ok = Vec::new();
        for n in [63, 63, 63, 61] {
            ok.extend(label(&vec![b'a'; n]));
        }
        ok.push(0);
        assert_eq!(answers(&reply_asking(&ok)).unwrap().0.len(), 253);
    }

    #[test]
    fn names_with_control_dot_or_non_ascii_bytes_are_refused() {
        let bad_labels: [&[u8]; 6] = [
            b"a\0b",
            b"a\rb",
            b"a b",
            b"a.b",
            "caf\u{e9}".as_bytes(),
            b"\xff\xfe",
        ];
        for bad in bad_labels {
            let mut name = label(bad);
            name.extend(label(b"com"));
            name.push(0);
            assert!(answers(&reply_asking(&name)).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn truncated_replies_never_panic() {
        let reply = dns_reply("a.example.com", Some("b.net"), &["1.2.3.4"], &["::1"], 60);
        for n in 0..reply.len() {
            let _ = answers(&reply[..n]);
        }
    }
}
