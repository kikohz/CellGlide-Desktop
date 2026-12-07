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
        copy_up(client_r, peer_w, &meter, target),
        copy_down(peer_r, client_w, &meter, target),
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

async fn copy_up<R, W>(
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

async fn copy_down<R, W>(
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

    /// Manual benchmark (design §10.3), run by hand and not in CI:
    /// `cargo test --release -p cg-core -- --ignored relay_throughput --nocapture`.
    /// 32 concurrent connections each send `PER_CONNECTION` bytes through the relay to the
    /// fake phone's SOCKS echo and read them back through `copy_counted` (recording into
    /// a session), `copy_counted` without one (same buffers: the pair that isolates counting)
    /// and `copy_bidirectional`, in an order rotated over `ROUNDS` rounds.
    /// Counted must reach 95% of both others.
    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    #[ignore = "benchmark, run by hand"]
    async fn relay_throughput() {
        use crate::testing::{FakeMux, FakePhone, FakePhoneOptions};
        use tokio::net::{TcpListener, TcpStream};

        const CONNECTIONS: usize = 32;
        const PER_CONNECTION: u64 = 64 * 1024 * 1024;
        const ROUNDS: usize = 3;

        async fn phone_connection(socks: SocketAddr) -> TcpStream {
            let mut s = TcpStream::connect(socks).await.unwrap();
            s.set_nodelay(true).unwrap();
            s.write_all(&[5, 1, 0]).await.unwrap();
            let mut method = [0u8; 2];
            s.read_exact(&mut method).await.unwrap();
            s.write_all(&[5, 1, 0, 1, 192, 0, 2, 1, 1, 187])
                .await
                .unwrap();
            let mut reply = [0u8; 10];
            s.read_exact(&mut reply).await.unwrap();
            assert_eq!(reply[1], 0);
            s
        }

        /// Which relay a run uses. `Counted` and `Uncounted` are the same function and buffer
        /// size, so only the counting differs; `Plain` is tokio's `copy_bidirectional`.
        #[derive(Clone, Copy)]
        enum Mode {
            Counted,
            Uncounted,
            Plain,
        }

        /// Seconds for all connections to move `bytes` each way through the `mode` relay.
        async fn run(socks: SocketAddr, mode: Mode, bytes: u64) -> f64 {
            let session = SessionMap::new(1);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let local = listener.local_addr().unwrap();
            let target: SocketAddr = "192.0.2.1:443".parse().unwrap();
            let relays = tokio::spawn(async move {
                let mut tasks = Vec::new();
                for _ in 0..CONNECTIONS {
                    let (mut client, _) = listener.accept().await.unwrap();
                    client.set_nodelay(true).unwrap();
                    let session = session.clone();
                    tasks.push(tokio::spawn(async move {
                        let mut peer = phone_connection(socks).await;
                        match mode {
                            Mode::Counted => {
                                copy_counted(&mut client, &mut peer, target, Some(&session))
                                    .await
                                    .unwrap();
                            }
                            Mode::Uncounted => {
                                copy_counted(&mut client, &mut peer, target, None)
                                    .await
                                    .unwrap();
                            }
                            Mode::Plain => {
                                tokio::io::copy_bidirectional(&mut client, &mut peer)
                                    .await
                                    .unwrap();
                            }
                        }
                    }));
                }
                for task in tasks {
                    task.await.unwrap();
                }
            });
            let started = Instant::now();
            let mut apps = Vec::new();
            for _ in 0..CONNECTIONS {
                apps.push(tokio::spawn(async move {
                    let app = TcpStream::connect(local).await.unwrap();
                    app.set_nodelay(true).unwrap();
                    let (mut r, mut w) = app.into_split();
                    let writer = tokio::spawn(async move {
                        let chunk = vec![0x5au8; 64 * 1024];
                        let mut left = bytes;
                        while left > 0 {
                            let n = left.min(chunk.len() as u64) as usize;
                            w.write_all(&chunk[..n]).await.unwrap();
                            left -= n as u64;
                        }
                        w.shutdown().await.unwrap();
                    });
                    let mut buf = vec![0u8; 64 * 1024];
                    let mut got = 0u64;
                    loop {
                        let n = r.read(&mut buf).await.unwrap();
                        if n == 0 {
                            break;
                        }
                        got += n as u64;
                    }
                    writer.await.unwrap();
                    assert_eq!(got, bytes);
                }));
            }
            for app in apps {
                app.await.unwrap();
            }
            relays.await.unwrap();
            started.elapsed().as_secs_f64()
        }

        let mux = FakeMux::start().await;
        let _phone = FakePhone::start(&mux, FakePhoneOptions::default()).await;
        let socks = mux.routes()[&cg_protocol::phone::port::SOCKS];

        // Warm up all three paths.
        for mode in [Mode::Counted, Mode::Uncounted, Mode::Plain] {
            run(socks, mode, 4 * 1024 * 1024).await;
        }

        // Rotate the order each round so no leg always gets the cooler machine.
        let mut seconds = [0.0f64; 3];
        for round in 0..ROUNDS {
            for leg in 0..3 {
                let mode = [Mode::Counted, Mode::Uncounted, Mode::Plain][(round + leg) % 3];
                let index = mode as usize;
                seconds[index] += run(socks, mode, PER_CONNECTION).await;
            }
        }
        // Up and down each carry `PER_CONNECTION` per connection.
        let total_mib = (ROUNDS * CONNECTIONS) as f64 * (PER_CONNECTION * 2) as f64 / 1048576.0;
        let [counted, uncounted, plain] = seconds.map(|s| total_mib / s);
        let counting = counted / uncounted;
        let overall = counted / plain;
        println!(
            "relay_throughput: copy_counted(Some) {counted:.0} MiB/s, copy_counted(None) \
             {uncounted:.0} MiB/s, copy_bidirectional {plain:.0} MiB/s; counting alone \
             {:.1}%, counted vs copy_bidirectional {:.1}%",
            counting * 100.0,
            overall * 100.0
        );
        assert!(
            counting >= 0.95,
            "counting costs too much: {:.1}% of the same relay without a session",
            counting * 100.0
        );
        assert!(
            overall >= 0.95,
            "counted copy at {:.1}% of copy_bidirectional",
            overall * 100.0
        );
    }
}
