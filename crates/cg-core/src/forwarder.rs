//! The local SOCKS5 endpoint hev talks to. Every client gets its own channel to the
//! phone's SOCKS port; UDP ASSOCIATE is turned into the phone's udp-over-usb-v1.

use crate::Result;
use crate::destinations::SessionMap;
use crate::destinations::relay::copy_counted;
use crate::mux::MuxStream;
use crate::phone::Phone;
use crate::udp_bridge;
use cg_protocol::phone::port;
use cg_protocol::socks::{address_rest_len, parse_address};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

/// Matches the phone's session limit.
pub const MAX_CLIENTS: usize = 256;

/// How long a client may take from its greeting to the end of its request; an idle
/// client would otherwise hold one of the `MAX_CLIENTS` slots forever.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Forwarder {
    port: u16,
    cancel: CancellationToken,
}

impl Forwarder {
    /// `session` is where this forwarder's traffic is counted; `None` (the health checks'
    /// forwarder) counts nothing and learns no names.
    pub async fn start(phone: Phone, session: Option<Arc<SessionMap>>) -> Result<Forwarder> {
        Forwarder::start_with(phone, HANDSHAKE_TIMEOUT, session).await
    }

    pub async fn start_with(
        phone: Phone,
        handshake_timeout: Duration,
        session: Option<Arc<SessionMap>>,
    ) -> Result<Forwarder> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let slots = Arc::new(Semaphore::new(MAX_CLIENTS));
        tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    _ = token.cancelled() => return,
                    accepted = listener.accept() => accepted,
                };
                let Ok((client, _)) = accepted else {
                    // Out of descriptors: back off instead of giving up on the port.
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let Ok(slot) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let phone = phone.clone();
                let session = session.clone();
                let token = token.clone();
                tokio::spawn(async move {
                    let _slot = slot;
                    let _ = client.set_nodelay(true);
                    tokio::select! {
                        _ = token.cancelled() => {}
                        _ = handle(client, phone, handshake_timeout, session) => {}
                    }
                });
            }
        });
        Ok(Forwarder { port, cancel })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn stop(&self) {
        self.cancel.cancel();
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// The address bytes after ATYP, port included.
pub(crate) async fn read_address<S: AsyncRead + Unpin + ?Sized>(
    stream: &mut S,
    atyp: u8,
) -> Result<Vec<u8>> {
    let first = stream.read_u8().await?;
    let mut address = vec![first];
    address.resize(1 + address_rest_len(atyp, first)?, 0);
    stream.read_exact(&mut address[1..]).await?;
    Ok(address)
}

/// What the client asked for once the handshake is done.
struct Request {
    peer: MuxStream,
    header: [u8; 4],
    address: Vec<u8>,
}

async fn handle(
    mut client: TcpStream,
    phone: Phone,
    handshake_timeout: Duration,
    session: Option<Arc<SessionMap>>,
) -> Result<()> {
    let negotiated = tokio::time::timeout(handshake_timeout, negotiate(&mut client, &phone)).await;
    let Ok(negotiated) = negotiated else {
        return Ok(()); // Idle client: dropping it frees the slot.
    };
    let Some(Request {
        mut peer,
        header,
        address,
    }) = negotiated?
    else {
        return Ok(());
    };
    // No timeout from here on: forwarding lasts as long as both sides want it.
    if header[1] == 3 {
        return udp_bridge::associate(client, peer, &address, session.as_deref()).await;
    }
    peer.write_all(&header).await?;
    peer.write_all(&address).await?;
    // The phone's reply is passed on before relaying, so only payload is counted.
    let mut reply = [0u8; 4];
    peer.read_exact(&mut reply).await?;
    let bound = read_address(peer.as_mut(), reply[3]).await?;
    client.write_all(&[&reply[..], &bound].concat()).await?;
    // Targets are IP addresses (hev, cg-netstack); a name has nowhere to be counted.
    let target = parse_address(header[3], &address).ok();
    let session = session.as_deref().filter(|_| target.is_some());
    let target = target.unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], 0)));
    copy_counted(&mut client, &mut peer, target, session).await?;
    Ok(())
}

/// Greeting, method choice and request; `None` when the phone declined every method.
async fn negotiate(client: &mut TcpStream, phone: &Phone) -> Result<Option<Request>> {
    let mut greeting = [0u8; 2];
    client.read_exact(&mut greeting).await?;
    if greeting[0] != 5 || greeting[1] == 0 {
        return Err(cg_protocol::ProtocolError::Malformed("socks greeting").into());
    }
    let mut methods = vec![0u8; greeting[1] as usize];
    client.read_exact(&mut methods).await?;

    let mut peer = phone.open(port::SOCKS).await?;
    peer.write_all(&greeting).await?;
    peer.write_all(&methods).await?;
    let mut method = [0u8; 2];
    peer.read_exact(&mut method).await?;
    client.write_all(&method).await?;
    if method != [5, 0] {
        return Ok(None);
    }

    let mut header = [0u8; 4];
    client.read_exact(&mut header).await?;
    if header[0] != 5 || header[2] != 0 {
        return Err(cg_protocol::ProtocolError::Malformed("socks request").into());
    }
    let address = read_address(client, header[3]).await?;
    Ok(Some(Request {
        peer,
        header,
        address,
    }))
}

/// A SOCKS5 greeting through the forwarder; only a live phone answers it.
pub async fn socks_answers(port: u16, timeout: Duration) -> bool {
    socks_rtt(port, timeout).await.is_some()
}

/// How long a SOCKS greeting through the forwarder on `port` took to be answered, from
/// connecting to the reply; `None` when it wasn't answered within `timeout`.
pub async fn socks_rtt(port: u16, timeout: Duration) -> Option<Duration> {
    let started = tokio::time::Instant::now();
    let greet = async {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await?;
        s.write_all(&[5, 1, 0]).await?;
        let mut reply = [0u8; 2];
        s.read_exact(&mut reply).await?;
        Ok::<bool, std::io::Error>(reply == [5, 0])
    };
    match tokio::time::timeout(timeout, greet).await {
        Ok(Ok(true)) => Some(started.elapsed()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeMux, FakePhone, FakePhoneOptions, device};
    use std::time::Duration;
    use tokio::net::{TcpStream, UdpSocket};

    async fn setup(options: FakePhoneOptions) -> (FakeMux, FakePhone, Forwarder) {
        let mux = FakeMux::start().await;
        mux.attach(device("aaaa", 1));
        let fake = FakePhone::start(&mux, options).await;
        let fwd = Forwarder::start(Phone::usb(mux.endpoint(), device("aaaa", 1)), None)
            .await
            .unwrap();
        (mux, fake, fwd)
    }

    async fn socks_hello(port: u16) -> TcpStream {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(&[5, 1, 0]).await.unwrap();
        let mut m = [0u8; 2];
        s.read_exact(&mut m).await.unwrap();
        assert_eq!(m, [5, 0]);
        s
    }

    #[tokio::test]
    async fn tcp_connect_relays_both_ways() {
        let (_m, _p, fwd) = setup(FakePhoneOptions::default()).await;
        let mut s = socks_hello(fwd.port()).await;
        s.write_all(&[5, 1, 0, 1, 1, 2, 3, 4, 0, 80]).await.unwrap();
        let mut reply = [0u8; 10];
        s.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], 0);
        s.write_all(b"hello").await.unwrap();
        let mut buf = [0u8; 5];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"hello");
    }

    #[tokio::test]
    async fn udp_associate_bridges_frames_and_ignores_other_senders() {
        let (_m, _p, fwd) = setup(FakePhoneOptions::default()).await;
        let mut control = socks_hello(fwd.port()).await;
        control
            .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        let mut reply = [0u8; 10];
        control.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply[..8], &[5, 0, 0, 1, 127, 0, 0, 1]);
        let relay = u16::from_be_bytes([reply[8], reply[9]]);

        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // As on Linux: the closed relay port at the end shows up as silence, not an error.
        crate::udp::ignore_icmp_reset(&client).unwrap();
        let packet = [0, 0, 0, 1, 1, 1, 1, 1, 0, 53, b'q', b'1'];
        client.send_to(&packet, ("127.0.0.1", relay)).await.unwrap();
        let mut buf = [0u8; 64];
        let n = tokio::time::timeout(Duration::from_secs(2), client.recv(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf[..n], &packet);

        let intruder = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        intruder
            .send_to(&packet, ("127.0.0.1", relay))
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(300), intruder.recv(&mut buf))
                .await
                .is_err()
        );

        // Zero-length payloads survive.
        let empty = [0, 0, 0, 1, 1, 1, 1, 1, 0, 53];
        client.send_to(&empty, ("127.0.0.1", relay)).await.unwrap();
        let n = tokio::time::timeout(Duration::from_secs(2), client.recv(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buf[..n], &empty);

        drop(control);
        tokio::time::sleep(Duration::from_millis(200)).await;
        client.send_to(&packet, ("127.0.0.1", relay)).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(300), client.recv(&mut buf))
                .await
                .is_err(),
            "association closed with its control connection"
        );
    }

    #[tokio::test]
    async fn stray_bytes_on_control_do_not_end_association() {
        let (_m, _p, fwd) = setup(FakePhoneOptions::default()).await;
        let mut control = socks_hello(fwd.port()).await;
        control
            .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        let mut reply = [0u8; 10];
        control.read_exact(&mut reply).await.unwrap();
        let relay = u16::from_be_bytes([reply[8], reply[9]]);

        control.write_all(&[1, 2, 3]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;

        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let packet = [0, 0, 0, 1, 1, 1, 1, 1, 0, 53, b'q', b'2'];
        client.send_to(&packet, ("127.0.0.1", relay)).await.unwrap();
        let mut buf = [0u8; 64];
        let n = tokio::time::timeout(Duration::from_secs(2), client.recv(&mut buf))
            .await
            .expect("association still open")
            .unwrap();
        assert_eq!(&buf[..n], &packet);
    }

    #[tokio::test]
    async fn phone_refusing_udp_gets_command_failed() {
        let (_m, _p, fwd) = setup(FakePhoneOptions {
            udp_ok: false,
            ..FakePhoneOptions::default()
        })
        .await;
        let mut control = socks_hello(fwd.port()).await;
        control
            .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        let mut reply = [0u8; 10];
        control.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, cg_protocol::socks::REPLY_COMMAND_FAILED);
    }

    #[tokio::test]
    async fn socks_rtt_times_the_greeting() {
        let (_m, fake, fwd) = setup(FakePhoneOptions::default()).await;
        let rtt = socks_rtt(fwd.port(), Duration::from_secs(2)).await.unwrap();
        assert!(rtt < Duration::from_secs(2), "{rtt:?}");
        fake.set_socks_dead(true);
        assert_eq!(
            socks_rtt(fwd.port(), Duration::from_millis(500)).await,
            None
        );
    }

    #[tokio::test]
    async fn socks_answers_follows_phone() {
        let (_m, fake, fwd) = setup(FakePhoneOptions::default()).await;
        assert!(socks_answers(fwd.port(), Duration::from_secs(2)).await);
        fake.set_socks_dead(true);
        assert!(!socks_answers(fwd.port(), Duration::from_secs(2)).await);
        fake.set_socks_dead(false);
        assert!(socks_answers(fwd.port(), Duration::from_secs(2)).await);
    }

    #[tokio::test]
    async fn idle_client_is_dropped_after_handshake_timeout() {
        let mux = FakeMux::start().await;
        mux.attach(device("aaaa", 1));
        let _fake = FakePhone::start(&mux, FakePhoneOptions::default()).await;
        let phone = Phone::usb(mux.endpoint(), device("aaaa", 1));
        let fwd = Forwarder::start_with(phone, Duration::from_millis(200), None)
            .await
            .unwrap();

        // Silent from the start.
        let mut idle = TcpStream::connect(("127.0.0.1", fwd.port())).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut buf = [0u8; 1];
        let n = tokio::time::timeout(Duration::from_secs(1), idle.read(&mut buf))
            .await
            .expect("closed by the forwarder")
            .unwrap_or(0);
        assert_eq!(n, 0);

        // Silent after the greeting, before the request.
        let mut halfway = socks_hello(fwd.port()).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let n = tokio::time::timeout(Duration::from_secs(1), halfway.read(&mut buf))
            .await
            .expect("closed by the forwarder")
            .unwrap_or(0);
        assert_eq!(n, 0);

        // A relayed connection outlives the handshake timeout.
        let mut s = socks_hello(fwd.port()).await;
        s.write_all(&[5, 1, 0, 1, 1, 2, 3, 4, 0, 80]).await.unwrap();
        let mut reply = [0u8; 10];
        s.read_exact(&mut reply).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        s.write_all(b"late").await.unwrap();
        let mut echo = [0u8; 4];
        s.read_exact(&mut echo).await.unwrap();
        assert_eq!(&echo, b"late");
    }

    #[tokio::test]
    async fn stop_closes_listener() {
        let (_m, _p, fwd) = setup(FakePhoneOptions::default()).await;
        let port = fwd.port();
        drop(fwd);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
    }

    mod counted {
        use super::*;
        use crate::destinations::dns::tests::dns_reply;
        use crate::destinations::host_peek::tests::client_hello;
        use crate::destinations::{Names, SessionMap};
        use cg_map::places::Total;
        use std::net::IpAddr;
        use std::time::Instant;
        use tokio::net::TcpListener;

        async fn setup_counted() -> (FakeMux, FakePhone, Forwarder, Arc<SessionMap>) {
            let mux = FakeMux::start().await;
            mux.attach(device("aaaa", 1));
            let fake = FakePhone::start(&mux, FakePhoneOptions::default()).await;
            let session = SessionMap::new(1);
            let fwd = Forwarder::start(
                Phone::usb(mux.endpoint(), device("aaaa", 1)),
                Some(session.clone()),
            )
            .await
            .unwrap();
            (mux, fake, fwd, session)
        }

        /// A CONNECT through the forwarder, reply read.
        async fn connect(port: u16, ip: [u8; 4], target_port: u16) -> TcpStream {
            let mut s = socks_hello(port).await;
            let [hi, lo] = target_port.to_be_bytes();
            s.write_all(&[5, 1, 0, 1, ip[0], ip[1], ip[2], ip[3], hi, lo])
                .await
                .unwrap();
            let mut reply = [0u8; 10];
            s.read_exact(&mut reply).await.unwrap();
            assert_eq!(reply[1], 0);
            s
        }

        /// Ends the client's side and waits for the forwarder to close it in turn.
        async fn finish(mut s: TcpStream) {
            s.shutdown().await.unwrap();
            let mut rest = Vec::new();
            tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut rest))
                .await
                .expect("closed by the forwarder")
                .unwrap();
        }

        fn totals(session: &SessionMap) -> Vec<Total> {
            session.ledger.totals(&session.names, Instant::now())
        }

        fn host(names: &Names, ip: &str) -> Option<String> {
            names.host(ip.parse::<IpAddr>().unwrap(), Instant::now())
        }

        async fn eventually(what: &str, check: impl Fn() -> bool) {
            for _ in 0..100 {
                if check() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("timed out waiting for {what}");
        }

        fn bytes_of(session: &SessionMap, address: &str) -> Option<(u64, u64)> {
            totals(session)
                .iter()
                .find(|t| t.address == address)
                .map(|t| (t.uploaded, t.downloaded))
        }

        /// A phone SOCKS port that takes 1000 bytes and answers with 3000, then closes.
        async fn uneven_phone(mux: &FakeMux) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            mux.route(port::SOCKS, listener.local_addr().unwrap());
            tokio::spawn(async move {
                while let Ok((mut s, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let mut greeting = [0u8; 3];
                        s.read_exact(&mut greeting).await.unwrap();
                        s.write_all(&[5, 0]).await.unwrap();
                        let mut request = [0u8; 10];
                        s.read_exact(&mut request).await.unwrap();
                        s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                        let mut upload = vec![0u8; 1000];
                        s.read_exact(&mut upload).await.unwrap();
                        s.write_all(&[7u8; 3000]).await.unwrap();
                    });
                }
            });
        }

        async fn associate(port: u16) -> (TcpStream, UdpSocket, u16) {
            let mut control = socks_hello(port).await;
            control
                .write_all(&[5, 3, 0, 1, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();
            let mut reply = [0u8; 10];
            control.read_exact(&mut reply).await.unwrap();
            assert_eq!(reply[1], 0);
            let relay = u16::from_be_bytes([reply[8], reply[9]]);
            let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            crate::udp::ignore_icmp_reset(&client).unwrap();
            (control, client, relay)
        }

        /// Sends one SOCKS UDP datagram and waits for its echo.
        async fn round_trip(client: &UdpSocket, relay: u16, datagram: &[u8]) {
            client
                .send_to(datagram, ("127.0.0.1", relay))
                .await
                .unwrap();
            let mut buf = vec![0u8; 65535];
            let n = tokio::time::timeout(Duration::from_secs(2), client.recv(&mut buf))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&buf[..n], datagram);
        }

        #[tokio::test]
        async fn tcp_relay_counts_both_ways() {
            let (mux, _p, fwd, session) = setup_counted().await;
            uneven_phone(&mux).await;
            let mut s = connect(fwd.port(), [192, 0, 2, 10], 443).await;
            s.write_all(&[1u8; 1000]).await.unwrap();
            let mut down = vec![0u8; 3000];
            s.read_exact(&mut down).await.unwrap();
            finish(s).await;
            eventually("the connection's totals", || {
                bytes_of(&session, "192.0.2.10") == Some((1000, 3000))
            })
            .await;
            assert_eq!(totals(&session).len(), 1);
        }

        #[tokio::test]
        async fn first_bytes_are_forwarded_unchanged_and_at_once() {
            let (_m, _p, fwd, session) = setup_counted().await;
            let mut s = connect(fwd.port(), [192, 0, 2, 11], 443).await;
            let hello = client_hello(Some("www.example.com"), 0);
            s.write_all(&hello).await.unwrap();
            // The fake phone echoes: what comes back is exactly what it received.
            let mut echoed = vec![0u8; hello.len()];
            tokio::time::timeout(Duration::from_secs(1), s.read_exact(&mut echoed))
                .await
                .expect("forwarded at once, while the connection stays open")
                .unwrap();
            assert_eq!(echoed, hello);
            eventually("the name from the first bytes", || {
                host(&session.names, "192.0.2.11").as_deref() == Some("www.example.com")
            })
            .await;
            drop(s);
        }

        #[tokio::test]
        async fn excluded_connections_are_relayed_but_not_recorded() {
            let (_m, _p, fwd, session) = setup_counted().await;
            let mut speed = connect(fwd.port(), [192, 0, 2, 12], 443).await;
            let hello = client_hello(Some("speed.cloudflare.com"), 0);
            speed.write_all(&hello).await.unwrap();
            let mut echoed = vec![0u8; hello.len()];
            speed.read_exact(&mut echoed).await.unwrap();
            assert_eq!(echoed, hello);
            // Well past the 64 KiB a recorded connection would be flushed at.
            let bulk = vec![3u8; 200 * 1024];
            speed.write_all(&bulk).await.unwrap();
            let mut back = vec![0u8; bulk.len()];
            speed.read_exact(&mut back).await.unwrap();
            assert_eq!(back, bulk);
            finish(speed).await;

            // A counted connection after it shows the ledger is being written.
            let mut other = connect(fwd.port(), [192, 0, 2, 13], 443).await;
            other.write_all(b"ping").await.unwrap();
            let mut buf = [0u8; 4];
            other.read_exact(&mut buf).await.unwrap();
            finish(other).await;
            eventually("the counted connection", || {
                bytes_of(&session, "192.0.2.13") == Some((4, 4))
            })
            .await;
            assert_eq!(bytes_of(&session, "192.0.2.12"), None);
            assert_eq!(totals(&session).len(), 1);
        }

        #[tokio::test]
        async fn port_53_is_not_recorded_and_teaches_names() {
            let (_m, _p, fwd, session) = setup_counted().await;
            let (_control, client, relay) = associate(fwd.port()).await;
            let mut datagram = vec![0, 0, 0, 1, 192, 0, 2, 53, 0, 53];
            datagram.extend(dns_reply(
                "api.example.com",
                None,
                &["198.51.100.4"],
                &[],
                300,
            ));
            round_trip(&client, relay, &datagram).await;
            eventually("the DNS answer's name", || {
                host(&session.names, "198.51.100.4").as_deref() == Some("api.example.com")
            })
            .await;

            // A counted datagram after it shows the ledger is being written.
            round_trip(&client, relay, &[0, 0, 0, 1, 192, 0, 2, 54, 1, 187, 9]).await;
            eventually("the counted datagram", || {
                bytes_of(&session, "192.0.2.54") == Some((1, 1))
            })
            .await;
            assert_eq!(bytes_of(&session, "192.0.2.53"), None);
        }

        #[tokio::test]
        async fn udp_counts_per_datagram() {
            let (_m, _p, fwd, session) = setup_counted().await;
            let (_control, client, relay) = associate(fwd.port()).await;
            let header = [0, 0, 0, 1, 192, 0, 2, 20, 1, 187];
            for size in [100, 250] {
                let mut datagram = header.to_vec();
                datagram.extend(vec![5u8; size]);
                round_trip(&client, relay, &datagram).await;
            }
            // Payload only: the SOCKS UDP header is not traffic.
            eventually("both datagrams each way", || {
                bytes_of(&session, "192.0.2.20") == Some((350, 350))
            })
            .await;
        }

        #[tokio::test]
        async fn tcp_port_53_teaches_names() {
            let (_m, _p, fwd, session) = setup_counted().await;
            let mut s = connect(fwd.port(), [192, 0, 2, 53], 53).await;
            let mut stream = Vec::new();
            for (name, ip) in [
                ("a.example.com", "198.51.100.1"),
                ("b.example.com", "198.51.100.2"),
            ] {
                let reply = dns_reply(name, None, &[ip], &[], 300);
                stream.extend((reply.len() as u16).to_be_bytes());
                stream.extend(reply);
            }
            // Split mid-message: the second answer arrives across two chunks.
            let cut = stream.len() - 7;
            s.write_all(&stream[..cut]).await.unwrap();
            let mut echoed = vec![0u8; cut];
            s.read_exact(&mut echoed).await.unwrap();
            s.write_all(&stream[cut..]).await.unwrap();
            let mut rest = vec![0u8; stream.len() - cut];
            s.read_exact(&mut rest).await.unwrap();
            eventually("both answers' names", || {
                host(&session.names, "198.51.100.1").as_deref() == Some("a.example.com")
                    && host(&session.names, "198.51.100.2").as_deref() == Some("b.example.com")
            })
            .await;

            // Past the first 64 KiB nothing more is parsed, only relayed.
            let filler = vec![0u8; 64 * 1024];
            s.write_all(&filler).await.unwrap();
            let mut back = vec![0u8; filler.len()];
            s.read_exact(&mut back).await.unwrap();
            let late = dns_reply("late.example.com", None, &["198.51.100.3"], &[], 300);
            let mut framed = (late.len() as u16).to_be_bytes().to_vec();
            framed.extend(&late);
            s.write_all(&framed).await.unwrap();
            let mut back = vec![0u8; framed.len()];
            s.read_exact(&mut back).await.unwrap();
            assert_eq!(back, framed);
            finish(s).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(host(&session.names, "198.51.100.3"), None);
            assert!(totals(&session).is_empty());
        }

        #[tokio::test]
        async fn checks_forwarder_records_nothing() {
            let (mux, _p, _fwd, session) = setup_counted().await;
            let checks = Forwarder::start(Phone::usb(mux.endpoint(), device("aaaa", 1)), None)
                .await
                .unwrap();
            let mut s = connect(checks.port(), [192, 0, 2, 30], 443).await;
            let hello = client_hello(Some("www.example.com"), 0);
            s.write_all(&hello).await.unwrap();
            let mut echoed = vec![0u8; hello.len()];
            s.read_exact(&mut echoed).await.unwrap();
            assert_eq!(echoed, hello);
            finish(s).await;

            let (_control, client, relay) = associate(checks.port()).await;
            round_trip(&client, relay, &[0, 0, 0, 1, 192, 0, 2, 31, 1, 187, 9]).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(totals(&session).is_empty());
            assert_eq!(host(&session.names, "192.0.2.30"), None);
            assert_eq!(session.ledger.started_at(), None);
        }
    }
}
