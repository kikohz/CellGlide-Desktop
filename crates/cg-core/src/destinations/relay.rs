//! Relays one TCP connection both ways and counts it for the session's ledger.
//! The client's first chunk goes to the phone as read, before anything looks at
//! it; nothing here logs a name or address.

use super::{SessionMap, excluded, host_peek};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Instant;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Bytes read and written at a time.
const CHUNK: usize = 16 * 1024;
/// Counted bytes a connection gathers before one `Ledger::record`.
const FLUSH_AT: u64 = 64 * 1024;
/// The most of a DNS-over-TCP reply stream parsed for names; the rest is only relayed.
const DNS_PARSE_LIMIT: usize = 64 * 1024;

const UNDECIDED: u8 = 0;
const RECORD: u8 = 1;
const SKIP: u8 = 2;

/// Copies `client` <-> `peer` until both sides are done, shutting down the other
/// side's writes when one reaches EOF (as `copy_bidirectional`). With a session,
/// the bytes are recorded for `target` unless the connection is excluded, and the
/// first chunk's host name and port-53 answers teach its names. Returns the bytes
/// sent up and down.
pub(crate) async fn copy_counted<C, P>(
    client: &mut C,
    peer: &mut P,
    target: SocketAddr,
    session: Option<&SessionMap>,
) -> std::io::Result<(u64, u64)>
where
    C: AsyncRead + AsyncWrite + Unpin + ?Sized,
    P: AsyncRead + AsyncWrite + Unpin + ?Sized,
{
    let meter = Meter::new(session, target);
    let (client_r, client_w) = tokio::io::split(client);
    let (peer_r, peer_w) = tokio::io::split(peer);
    tokio::try_join!(
        upload(client_r, peer_w, &meter, target),
        download(peer_r, client_w, &meter, target),
    )
}

/// One connection's counts not yet in the ledger. Flushed every `FLUSH_AT` bytes
/// and when dropped (the connection ended, failed or was cancelled).
struct Meter<'a> {
    session: Option<&'a SessionMap>,
    address: IpAddr,
    /// Whether the connection is recorded; known once the first chunk was seen.
    state: AtomicU8,
    up: AtomicU64,
    down: AtomicU64,
}

impl<'a> Meter<'a> {
    fn new(session: Option<&'a SessionMap>, target: SocketAddr) -> Meter<'a> {
        let state = if excluded(target.port(), None) {
            SKIP
        } else {
            UNDECIDED
        };
        Meter {
            session,
            address: target.ip(),
            state: AtomicU8::new(state),
            up: AtomicU64::new(0),
            down: AtomicU64::new(0),
        }
    }

    fn decide(&self, record: bool) {
        let state = if record { RECORD } else { SKIP };
        let _ = self
            .state
            .compare_exchange(UNDECIDED, state, Ordering::Relaxed, Ordering::Relaxed);
    }

    fn add(&self, up: u64, down: u64) {
        if self.session.is_none() {
            return;
        }
        let pending = self.up.fetch_add(up, Ordering::Relaxed)
            + up
            + self.down.fetch_add(down, Ordering::Relaxed)
            + down;
        if pending >= FLUSH_AT {
            self.flush(false);
        }
    }

    /// One `record` for what has gathered. While undecided (no first chunk yet),
    /// counts wait for the decision, except at the end, when there was no host.
    fn flush(&self, ending: bool) {
        let Some(session) = self.session else {
            return;
        };
        let state = self.state.load(Ordering::Relaxed);
        if state == UNDECIDED && !ending {
            return;
        }
        let up = self.up.swap(0, Ordering::Relaxed);
        let down = self.down.swap(0, Ordering::Relaxed);
        if state != SKIP && (up > 0 || down > 0) {
            session
                .ledger
                .record(self.address, up, down, &session.names, Instant::now());
        }
    }
}

impl Drop for Meter<'_> {
    fn drop(&mut self) {
        self.flush(true);
    }
}

async fn upload<R, W>(
    mut from: R,
    mut to: W,
    meter: &Meter<'_>,
    target: SocketAddr,
) -> std::io::Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; CHUNK];
    let mut total = 0u64;
    let mut first = true;
    loop {
        let n = from.read(&mut buf).await?;
        if n == 0 {
            to.shutdown().await?;
            return Ok(total);
        }
        to.write_all(&buf[..n]).await?;
        to.flush().await?;
        if first {
            first = false;
            // Read only after the chunk went out unchanged.
            if let Some(session) = meter.session {
                let host = host_peek::host(&buf[..n]);
                if let Some(host) = &host {
                    session.names.learn_host(host, target.ip(), Instant::now());
                }
                meter.decide(!excluded(target.port(), host.as_deref()));
            }
        }
        total += n as u64;
        meter.add(n as u64, 0);
    }
}

async fn download<R, W>(
    mut from: R,
    mut to: W,
    meter: &Meter<'_>,
    target: SocketAddr,
) -> std::io::Result<u64>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; CHUNK];
    let mut total = 0u64;
    let mut answers = match meter.session {
        Some(session) if target.port() == 53 => Some((DnsStream::default(), session)),
        _ => None,
    };
    loop {
        let n = from.read(&mut buf).await?;
        if n == 0 {
            to.shutdown().await?;
            return Ok(total);
        }
        // Learned before the client sees the answer, so its next connection finds the name.
        if let Some((stream, session)) = &mut answers
            && !stream.feed(&buf[..n], session)
        {
            answers = None;
        }
        to.write_all(&buf[..n]).await?;
        to.flush().await?;
        total += n as u64;
        meter.add(0, n as u64);
    }
}

/// DNS-over-TCP answers (each message after a 2-byte length) for the name table,
/// over the stream's first `DNS_PARSE_LIMIT` bytes.
#[derive(Default)]
struct DnsStream {
    pending: Vec<u8>,
    seen: usize,
}

impl DnsStream {
    /// Learns from each whole message in `chunk`; false once the limit is reached.
    fn feed(&mut self, chunk: &[u8], session: &SessionMap) -> bool {
        let take = chunk.len().min(DNS_PARSE_LIMIT - self.seen);
        self.seen += take;
        self.pending.extend_from_slice(&chunk[..take]);
        let mut start = 0;
        while let Some(len) = self.pending.get(start..start + 2) {
            let end = start + 2 + usize::from(u16::from_be_bytes([len[0], len[1]]));
            let Some(message) = self.pending.get(start + 2..end) else {
                break;
            };
            session.names.learn_reply(message, Instant::now());
            start = end;
        }
        self.pending.drain(..start);
        self.seen < DNS_PARSE_LIMIT
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    fn ledger_bytes(session: &SessionMap) -> Option<(u64, u64)> {
        let totals = session.ledger.totals(&session.names, Instant::now());
        totals.first().map(|t| (t.uploaded, t.downloaded))
    }

    #[tokio::test]
    async fn half_close_is_passed_on() {
        let (mut app, mut client) = duplex(64 * 1024);
        let (mut peer, mut phone) = duplex(64 * 1024);
        let relay = tokio::spawn(async move {
            copy_counted(
                &mut client,
                &mut peer,
                "192.0.2.1:443".parse().unwrap(),
                None,
            )
            .await
        });
        app.write_all(b"request").await.unwrap();
        app.shutdown().await.unwrap();
        let mut got = Vec::new();
        phone.read_to_end(&mut got).await.unwrap();
        assert_eq!(got, b"request", "the phone sees the client's EOF");

        // The other way still flows after the client's half-close.
        phone.write_all(b"late answer").await.unwrap();
        phone.shutdown().await.unwrap();
        let mut back = Vec::new();
        app.read_to_end(&mut back).await.unwrap();
        assert_eq!(back, b"late answer");
        assert_eq!(relay.await.unwrap().unwrap(), (7, 11));
    }

    #[tokio::test]
    async fn counts_reach_the_ledger_every_64_kib_and_at_the_end() {
        let session = SessionMap::new(1);
        let (mut app, mut client) = duplex(256 * 1024);
        let (mut peer, mut phone) = duplex(256 * 1024);
        let shared = session.clone();
        let relay = tokio::spawn(async move {
            let target = "192.0.2.1:443".parse().unwrap();
            copy_counted(&mut client, &mut peer, target, Some(&shared)).await
        });
        let mut sink = vec![0u8; 256 * 1024];

        app.write_all(&[1u8; 10 * 1024]).await.unwrap();
        phone.read_exact(&mut sink[..10 * 1024]).await.unwrap();
        tokio::task::yield_now().await;
        assert_eq!(ledger_bytes(&session), None, "under 64 KiB: not yet");

        app.write_all(&[1u8; 70 * 1024]).await.unwrap();
        phone.read_exact(&mut sink[..70 * 1024]).await.unwrap();
        for _ in 0..50 {
            if ledger_bytes(&session).is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let (up, down) = ledger_bytes(&session).expect("flushed while still open");
        assert!((64 * 1024..80 * 1024).contains(&up), "{up}");
        assert_eq!(down, 0);

        phone.write_all(&[2u8; 1000]).await.unwrap();
        app.read_exact(&mut sink[..1000]).await.unwrap();
        drop(app);
        drop(phone);
        let _ = relay.await.unwrap();
        assert_eq!(ledger_bytes(&session), Some((80 * 1024, 1000)));
    }

    #[test]
    fn dns_stream_parses_only_the_first_64_kib() {
        use crate::destinations::dns::tests::dns_reply;
        let session = SessionMap::new(1);
        let mut stream = DnsStream::default();
        let reply = dns_reply("a.example.com", None, &["198.51.100.1"], &[], 300);
        let mut framed = (reply.len() as u16).to_be_bytes().to_vec();
        framed.extend(&reply);
        // A message split across chunks is still learned.
        assert!(stream.feed(&framed[..5], &session));
        assert!(stream.feed(&framed[5..], &session));
        let ip = "198.51.100.1".parse().unwrap();
        assert_eq!(
            session.names.host(ip, Instant::now()).as_deref(),
            Some("a.example.com")
        );
        // Filling up to the limit ends parsing and the buffer stays bounded.
        assert!(!stream.feed(&vec![0xff; DNS_PARSE_LIMIT], &session));
        assert!(stream.pending.len() <= DNS_PARSE_LIMIT);
    }
}
