//! The full check's way-out probe: a real HTTPS request through the phone, as the Mac
//! runs `curl --proxy socks5h://…` against Cloudflare's trace page. And the health
//! monitor's tunnel probe: a request without a proxy that goes the way the computer's own
//! traffic goes (the TUN device, the forwarding engine, the phone), as the Mac's
//! `HealthProbes.tunnel()`, but over HTTPS (see [`CaptiveProbe`]).

use crate::forwarder::read_address;
use crate::resolver::BoxFuture;
use crate::{CoreError, Result};
use cg_protocol::socks::connect_domain_request;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::RootCertStore;
use tokio_rustls::rustls::pki_types::ServerName;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
pub const TOTAL_TIMEOUT: Duration = Duration::from_secs(8);

pub trait ExitProbe: Send + Sync + 'static {
    /// Whether the phone reaches the internet, through the SOCKS forwarder on `socks_port`.
    fn check(&self, socks_port: u16) -> BoxFuture<'_, bool>;

    /// `check`, and the address the phone's traffic leaves from when the probe learns it.
    fn check_ip(&self, socks_port: u16) -> BoxFuture<'_, (bool, Option<String>)> {
        Box::pin(async move { (self.check(socks_port).await, None) })
    }
}

pub struct HttpsProbe {
    host: String,
    path: String,
    tls: TlsConnector,
}

impl HttpsProbe {
    pub fn new(host: &str, path: &str) -> HttpsProbe {
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        HttpsProbe::with_roots(host, path, roots)
    }

    fn with_roots(host: &str, path: &str, roots: RootCertStore) -> HttpsProbe {
        let config = crate::tls::client_builder(crate::tls::provider())
            .with_root_certificates(roots)
            .with_no_client_auth();
        HttpsProbe {
            host: host.into(),
            path: path.into(),
            tls: TlsConnector::from(Arc::new(config)),
        }
    }

    pub fn cloudflare() -> HttpsProbe {
        HttpsProbe::new("www.cloudflare.com", "/cdn-cgi/trace")
    }

    /// A SOCKS5 CONNECT to `host:443`; None when the phone refused it.
    async fn connect(&self, socks_port: u16) -> Result<Option<TcpStream>> {
        let mut stream = TcpStream::connect(("127.0.0.1", socks_port)).await?;
        stream.write_all(&[5, 1, 0]).await?;
        let mut method = [0u8; 2];
        stream.read_exact(&mut method).await?;
        if method != [5, 0] {
            return Ok(None);
        }
        stream
            .write_all(&connect_domain_request(&self.host, 443)?)
            .await?;
        let mut reply = [0u8; 4];
        stream.read_exact(&mut reply).await?;
        read_address(&mut stream, reply[3]).await?;
        Ok((reply[1] == 0).then_some(stream))
    }

    /// The request, up to its status line: the stream, to read the rest from, when it is 200.
    async fn ask(&self, socks_port: u16) -> Result<Option<TlsStream<TcpStream>>> {
        let Some(tcp) = tokio::time::timeout(CONNECT_TIMEOUT, self.connect(socks_port))
            .await
            .map_err(|_| CoreError::Timeout)??
        else {
            return Ok(None);
        };
        let name = ServerName::try_from(self.host.clone())
            .map_err(|_| CoreError::Tunnel("bad probe host".into()))?;
        let mut tls = self.tls.connect(name, tcp).await?;
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nConnection: close\r\n\r\n",
            self.path,
            self.host,
            cg_ipc::user_agent()
        );
        tls.write_all(request.as_bytes()).await?;
        let mut status = [0u8; 12];
        tls.read_exact(&mut status).await?;
        Ok(status.starts_with(b"HTTP/1.1 200").then_some(tls))
    }

    /// Whether the status is 200, then the `ip=` line of the trace among the next
    /// [`EXIT_READ_LIMIT`] bytes, all within [`TOTAL_TIMEOUT`]. Once the status is in, a body
    /// that is slow, cut short or without the line leaves the check good, without an address.
    async fn run(&self, socks_port: u16) -> (bool, Option<String>) {
        let deadline = tokio::time::Instant::now() + TOTAL_TIMEOUT;
        let Ok(Ok(Some(mut tls))) = tokio::time::timeout_at(deadline, self.ask(socks_port)).await
        else {
            return (false, None);
        };
        let mut read = Vec::new();
        let ended = tokio::time::timeout_at(deadline, read_trace(&mut tls, &mut read))
            .await
            .unwrap_or(false);
        (true, trace_ip(&read, ended))
    }
}

/// What is read after the status line, headers included: Cloudflare's whole answer is
/// well under it.
const EXIT_READ_LIMIT: usize = 4096;

/// Reads into `read` until the stream ends (true), or until the limit, an error or a whole
/// `ip=` line (false).
async fn read_trace<S: AsyncRead + Unpin>(stream: &mut S, read: &mut Vec<u8>) -> bool {
    let mut chunk = [0u8; 1024];
    while read.len() < EXIT_READ_LIMIT {
        let room = (EXIT_READ_LIMIT - read.len()).min(chunk.len());
        match stream.read(&mut chunk[..room]).await {
            Ok(0) => return true,
            Ok(n) => read.extend_from_slice(&chunk[..n]),
            Err(_) => return false,
        }
        if trace_ip(read, false).is_some() {
            return false;
        }
    }
    false
}

/// The address on the first `ip=` line, written the standard way. Unless the stream
/// `ended`, a last line without its newline may be cut short, and is not looked at.
fn trace_ip(read: &[u8], ended: bool) -> Option<String> {
    let whole = if ended {
        read
    } else {
        &read[..read.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1)]
    };
    whole.split(|&b| b == b'\n').find_map(|line| {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let value = std::str::from_utf8(line.strip_prefix(b"ip=")?).ok()?;
        value.trim().parse::<IpAddr>().ok().map(|ip| ip.to_string())
    })
}

impl ExitProbe for HttpsProbe {
    fn check(&self, socks_port: u16) -> BoxFuture<'_, bool> {
        Box::pin(async move { self.run(socks_port).await.0 })
    }

    fn check_ip(&self, socks_port: u16) -> BoxFuture<'_, (bool, Option<String>)> {
        Box::pin(self.run(socks_port))
    }
}

pub trait TunnelProbe: Send + Sync + 'static {
    /// Whether the computer's own traffic gets out, through the tunnel.
    fn check(&self) -> BoxFuture<'_, bool>;

    /// `check`, given `limit` in all (the wireless tier allows longer than the cable's). A
    /// probe with a time limit of its own uses `limit` instead of it.
    fn check_within(&self, limit: Duration) -> BoxFuture<'_, bool> {
        Box::pin(async move { tokio::time::timeout(limit, self.check()).await == Ok(true) })
    }
}

/// `GET https://captive.apple.com/hotspot-detect.html` without a proxy: 200 and `Success` in
/// the first 1024 bytes of the body. Redirects (a captive portal) are not followed and fail, and
/// so does a portal's interception, whose certificate does not verify.
///
/// HTTPS, not the Mac's plain HTTP: with iCloud Private Relay on and the iPhone on Wi-Fi, the
/// phone's IPv4 connections to port 80 are cut after a few seconds while 443 and IPv6 work (seen
/// on the 1.2.0 device check), and a plain probe then reported the tunnel down.
pub struct CaptiveProbe {
    host: String,
    port: u16,
    path: String,
    /// None for a plain HTTP probe (tests only).
    tls: Option<TlsConnector>,
    /// Only for a bare `check()`, which is `check_within(timeout)`. The controller always calls
    /// `check_within(HealthWatchTiming.tunnel_timeout)`, so the configured tier decides.
    timeout: Duration,
}

/// The whole captive check, lookup included.
pub const CAPTIVE_TIMEOUT: Duration = Duration::from_secs(5);
const CAPTIVE_BODY: usize = 1024;
/// Headers plus the part of the body that is looked at.
const CAPTIVE_READ_LIMIT: usize = 16 * 1024;

impl CaptiveProbe {
    /// A plain HTTP probe.
    pub fn new(host: &str, port: u16, path: &str, timeout: Duration) -> CaptiveProbe {
        CaptiveProbe {
            host: host.into(),
            port,
            path: path.into(),
            tls: None,
            timeout,
        }
    }

    /// An HTTPS probe that trusts `roots`.
    fn https(
        host: &str,
        port: u16,
        path: &str,
        timeout: Duration,
        roots: RootCertStore,
    ) -> CaptiveProbe {
        let config = crate::tls::client_builder(crate::tls::provider())
            .with_root_certificates(roots)
            .with_no_client_auth();
        CaptiveProbe {
            tls: Some(TlsConnector::from(Arc::new(config))),
            ..CaptiveProbe::new(host, port, path, timeout)
        }
    }

    pub fn apple() -> CaptiveProbe {
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        CaptiveProbe::https(
            "captive.apple.com",
            443,
            "/hotspot-detect.html",
            CAPTIVE_TIMEOUT,
            roots,
        )
    }

    async fn run(&self) -> std::io::Result<bool> {
        let tcp = TcpStream::connect((self.host.as_str(), self.port)).await?;
        match &self.tls {
            None => self.exchange(tcp).await,
            Some(tls) => {
                let name = ServerName::try_from(self.host.clone())
                    .map_err(|_| std::io::Error::other("bad probe host"))?;
                self.exchange(tls.connect(name, tcp).await?).await
            }
        }
    }

    async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
        &self,
        mut stream: S,
    ) -> std::io::Result<bool> {
        // HTTP/1.0: no chunked body to unwrap before looking for the word.
        let request = format!(
            "GET {} HTTP/1.0\r\nHost: {}\r\nUser-Agent: {}\r\nConnection: close\r\n\r\n",
            self.path,
            self.host,
            cg_ipc::user_agent()
        );
        stream.write_all(request.as_bytes()).await?;
        let mut response = Vec::new();
        let mut chunk = [0u8; 2048];
        loop {
            let n = match stream.read(&mut chunk).await {
                Ok(n) => n,
                // A server that closes without TLS close_notify: what came is the answer.
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => 0,
                Err(e) => return Err(e),
            };
            if n == 0 {
                break;
            }
            response.extend_from_slice(&chunk[..n]);
            if let Some(head) = header_end(&response)
                && response.len() >= head + CAPTIVE_BODY
            {
                break;
            }
            if response.len() >= CAPTIVE_READ_LIMIT {
                break;
            }
        }
        Ok(captive_success(&response))
    }
}

fn header_end(response: &[u8]) -> Option<usize> {
    response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
}

/// Status 200 and `Success` within the first 1024 bytes of the body.
fn captive_success(response: &[u8]) -> bool {
    let Some(head) = header_end(response) else {
        return false;
    };
    let status_ok = response[..head]
        .split(|&b| b == b'\n')
        .next()
        .and_then(|line| std::str::from_utf8(line).ok())
        .and_then(|line| line.split_whitespace().nth(1))
        == Some("200");
    let body = &response[head..response.len().min(head + CAPTIVE_BODY)];
    status_ok && body.windows(7).any(|w| w == b"Success")
}

impl TunnelProbe for CaptiveProbe {
    fn check(&self) -> BoxFuture<'_, bool> {
        self.check_within(self.timeout)
    }

    fn check_within(&self, limit: Duration) -> BoxFuture<'_, bool> {
        Box::pin(
            async move { matches!(tokio::time::timeout(limit, self.run()).await, Ok(Ok(true))) },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forwarder::Forwarder;
    use crate::phone::Phone;
    use crate::testing::{FakeMux, FakePhone, FakePhoneOptions, device};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn fails_fast_when_the_phone_refuses() {
        let mux = FakeMux::start().await;
        mux.attach(device("aaaa", 1));
        let _phone = FakePhone::start(
            &mux,
            FakePhoneOptions {
                exit_ok: false,
                ..FakePhoneOptions::default()
            },
        )
        .await;
        let fwd = Forwarder::start(Phone::usb(mux.endpoint(), device("aaaa", 1)), None)
            .await
            .unwrap();
        let started = std::time::Instant::now();
        assert!(!HttpsProbe::cloudflare().check(fwd.port()).await);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn fails_when_nothing_listens() {
        let unused = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert!(!HttpsProbe::cloudflare().check(unused).await);
    }

    /// A one-shot HTTP server that answers with `response` (after `delay`).
    async fn http_once(response: Vec<u8>, delay: Duration) -> CaptiveProbe {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut request = vec![0u8; 1024];
            let _ = client.read(&mut request).await;
            tokio::time::sleep(delay).await;
            let _ = client.write_all(&response).await;
        });
        CaptiveProbe::new(
            "127.0.0.1",
            port,
            "/hotspot-detect.html",
            Duration::from_millis(500),
        )
    }

    const SUCCESS: &str = "<HTML><HEAD><TITLE>Success</TITLE></HEAD><BODY>Success</BODY></HTML>";

    #[tokio::test]
    async fn captive_probe_wants_200_and_success() {
        let ok = format!("HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n\r\n{SUCCESS}");
        assert!(http_once(ok.into(), Duration::ZERO).await.check().await);
        // A captive portal's redirect is not followed.
        let redirect =
            "HTTP/1.1 302 Found\r\nLocation: http://portal.example/\r\n\r\nSuccess".to_string();
        assert!(
            !http_once(redirect.into(), Duration::ZERO)
                .await
                .check()
                .await
        );
        // 200 from a portal that rewrote the page.
        let rewritten = "HTTP/1.1 200 OK\r\n\r\n<html>Sign in</html>".to_string();
        assert!(
            !http_once(rewritten.into(), Duration::ZERO)
                .await
                .check()
                .await
        );
        // `Success` only after the first 1024 bytes of the body.
        let late = format!("HTTP/1.1 200 OK\r\n\r\n{}{SUCCESS}", " ".repeat(1024));
        assert!(!http_once(late.into(), Duration::ZERO).await.check().await);
    }

    /// The probes name the platform they run on: CellGlide-Windows on Windows.
    #[tokio::test]
    async fn captive_probe_sends_the_platform_user_agent() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = tokio::spawn(async move {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut request = vec![0u8; 1024];
            let n = client.read(&mut request).await.unwrap();
            let ok = format!("HTTP/1.0 200 OK\r\n\r\n{SUCCESS}");
            let _ = client.write_all(ok.as_bytes()).await;
            String::from_utf8_lossy(&request[..n]).into_owned()
        });
        let probe = CaptiveProbe::new(
            "127.0.0.1",
            port,
            "/hotspot-detect.html",
            Duration::from_millis(500),
        );
        assert!(probe.check().await);
        let request = seen.await.unwrap();
        let platform = if cfg!(windows) { "Windows" } else { "Linux" };
        let expected = format!(
            "User-Agent: CellGlide-{platform}/{}\r\n",
            env!("CARGO_PKG_VERSION")
        );
        assert!(request.contains(&expected), "{request}");
    }

    #[tokio::test]
    async fn captive_probe_takes_the_limit_it_is_given() {
        let ok = format!("HTTP/1.0 200 OK\r\n\r\n{SUCCESS}");
        // Answers after 700 ms; the probe's own limit is 500 ms.
        let probe = http_once(ok.clone().into(), Duration::from_millis(700)).await;
        assert!(probe.check_within(Duration::from_secs(3)).await);
        let probe = http_once(ok.into(), Duration::from_millis(700)).await;
        assert!(!probe.check().await);
    }

    #[tokio::test]
    async fn captive_probe_gives_up_at_its_timeout() {
        let ok = format!("HTTP/1.0 200 OK\r\n\r\n{SUCCESS}");
        let probe = http_once(ok.into(), Duration::from_secs(3)).await;
        let started = std::time::Instant::now();
        assert!(!probe.check().await);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(CaptiveProbe::apple().timeout, Duration::from_secs(5));
        // The cable tier passes the same 5 s, so USB keeps its old limit.
        assert_eq!(
            crate::controller::HealthWatchTiming::default().tunnel_timeout,
            CaptiveProbe::apple().timeout
        );
    }

    mod trace {
        use super::*;
        use rustls::pki_types::pem::PemObject;
        use rustls::pki_types::{CertificateDer, PrivateKeyDer};
        use tokio_rustls::TlsAcceptor;

        const CERT: &str = include_str!("../../cg-diag/tests/fixtures/server-cert.pem");
        // Throwaway test key generated for these tests only; it protects nothing.
        const KEY: &str = include_str!("../../cg-diag/tests/fixtures/server-key.pem");

        fn cert() -> CertificateDer<'static> {
            CertificateDer::from_pem_slice(CERT.as_bytes()).unwrap()
        }

        /// A SOCKS5 server that takes one CONNECT and answers it itself over TLS (as
        /// `localhost`) with `response`, then closes; and a probe that trusts it.
        async fn trace_server(response: Vec<u8>) -> (HttpsProbe, u16) {
            let config = rustls::ServerConfig::builder_with_provider(crate::tls::provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![cert()],
                    PrivateKeyDer::from_pem_slice(KEY.as_bytes()).unwrap(),
                )
                .unwrap();
            let acceptor = TlsAcceptor::from(Arc::new(config));
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                let (mut client, _) = listener.accept().await.unwrap();
                let mut greeting = [0u8; 3];
                client.read_exact(&mut greeting).await.unwrap();
                client.write_all(&[5, 0]).await.unwrap();
                let mut head = [0u8; 5];
                client.read_exact(&mut head).await.unwrap();
                let mut rest = vec![0u8; head[4] as usize + 2];
                client.read_exact(&mut rest).await.unwrap();
                client
                    .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
                    .await
                    .unwrap();
                let mut tls = acceptor.accept(client).await.unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = tls.read(&mut buf).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    request.extend_from_slice(&buf[..n]);
                }
                let _ = tls.write_all(&response).await;
                let _ = tls.shutdown().await;
            });
            let mut roots = RootCertStore::empty();
            roots.add(cert()).unwrap();
            (
                HttpsProbe::with_roots("localhost", "/cdn-cgi/trace", roots),
                port,
            )
        }

        fn reply(status: &str, body: &str) -> Vec<u8> {
            format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes()
        }

        const TRACE: &str = "fl=123f45\nh=www.cloudflare.com\nip=203.0.113.9\nts=1764633600.123\n\
                             visit_scheme=https\nloc=CN\ntls=TLSv1.3\n";

        #[tokio::test]
        async fn trace_ip_is_parsed() {
            let (probe, port) = trace_server(reply("200 OK", TRACE)).await;
            assert_eq!(
                probe.check_ip(port).await,
                (true, Some("203.0.113.9".into()))
            );
        }

        #[tokio::test]
        async fn trace_ip_is_normalized_and_may_be_ipv6() {
            let body = "h=www.cloudflare.com\nip=2001:DB8:0:0::1\r\nloc=CN\n";
            let (probe, port) = trace_server(reply("200 OK", body)).await;
            assert_eq!(
                probe.check_ip(port).await,
                (true, Some("2001:db8::1".into()))
            );
        }

        #[tokio::test]
        async fn trace_without_ip_keeps_result() {
            let body = "fl=123f45\nh=www.cloudflare.com\nloc=CN\n";
            let (probe, port) = trace_server(reply("200 OK", body)).await;
            assert_eq!(probe.check_ip(port).await, (true, None));
            // Not an address: no address.
            let (probe, port) = trace_server(reply("200 OK", "ip=not-an-address\n")).await;
            assert_eq!(probe.check_ip(port).await, (true, None));
        }

        #[tokio::test]
        async fn oversized_body_is_cut_at_4k() {
            let body = format!("pad={}\nip=203.0.113.9\n", "x".repeat(5000));
            let (probe, port) = trace_server(reply("200 OK", &body)).await;
            assert_eq!(probe.check_ip(port).await, (true, None));
            // A line cut by the limit is not read as a shorter address.
            let pad = 4096 - " OK\r\n".len() - "\r\n\r\n".len() - "ip=203.0.113.9".len();
            let cut = format!(
                "HTTP/1.1 200 OK\r\n{}\r\n\r\nip=203.0.113.95\n",
                "x".repeat(pad)
            );
            let (probe, port) = trace_server(cut.into_bytes()).await;
            assert_eq!(probe.check_ip(port).await, (true, None));
        }

        /// A probe that only answers `check` learns no address.
        #[tokio::test]
        async fn check_ip_defaults_to_check_without_an_address() {
            struct Plain(bool);
            impl ExitProbe for Plain {
                fn check(&self, _socks_port: u16) -> BoxFuture<'_, bool> {
                    let ok = self.0;
                    Box::pin(async move { ok })
                }
            }
            assert_eq!(Plain(true).check_ip(1).await, (true, None));
            assert_eq!(Plain(false).check_ip(1).await, (false, None));
        }

        /// A one-shot TLS server (as `localhost`) that answers any request with `response`,
        /// then closes, with or without TLS close_notify; and its port.
        async fn tls_once(response: Vec<u8>, close_notify: bool) -> u16 {
            let config = rustls::ServerConfig::builder_with_provider(crate::tls::provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![cert()],
                    PrivateKeyDer::from_pem_slice(KEY.as_bytes()).unwrap(),
                )
                .unwrap();
            let acceptor = TlsAcceptor::from(Arc::new(config));
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                let (client, _) = listener.accept().await.unwrap();
                let Ok(mut tls) = acceptor.accept(client).await else {
                    return;
                };
                let mut request = vec![0u8; 1024];
                let _ = tls.read(&mut request).await;
                let _ = tls.write_all(&response).await;
                let _ = tls.flush().await;
                if close_notify {
                    let _ = tls.shutdown().await;
                } else {
                    // Drop the TCP stream under the TLS session: no close_notify.
                    let (tcp, _) = tls.into_inner();
                    drop(tcp);
                }
            });
            port
        }

        fn captive_https(port: u16, roots: RootCertStore) -> CaptiveProbe {
            CaptiveProbe::https(
                "localhost",
                port,
                "/hotspot-detect.html",
                Duration::from_secs(3),
                roots,
            )
        }

        fn trusted() -> RootCertStore {
            let mut roots = RootCertStore::empty();
            roots.add(cert()).unwrap();
            roots
        }

        #[tokio::test]
        async fn captive_https_probe_wants_200_and_success() {
            let ok = format!("HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n\r\n{SUCCESS}");
            let port = tls_once(ok.clone().into_bytes(), true).await;
            assert!(captive_https(port, trusted()).check().await);
            // Closed without close_notify after the whole answer: still good.
            let port = tls_once(ok.clone().into_bytes(), false).await;
            assert!(captive_https(port, trusted()).check().await);
            // A portal's redirect is not followed.
            let redirect = b"HTTP/1.1 302 Found\r\nLocation: http://portal.example/\r\n\r\nSuccess";
            let port = tls_once(redirect.to_vec(), true).await;
            assert!(!captive_https(port, trusted()).check().await);
        }

        /// A portal that intercepts the connection cannot show a certificate the probe trusts.
        #[tokio::test]
        async fn captive_https_probe_fails_on_an_untrusted_certificate() {
            let ok = format!("HTTP/1.0 200 OK\r\n\r\n{SUCCESS}");
            let port = tls_once(ok.into_bytes(), true).await;
            let public = RootCertStore {
                roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
            };
            assert!(!captive_https(port, public).check().await);
        }

        #[test]
        fn the_apple_probe_is_https() {
            let probe = CaptiveProbe::apple();
            assert_eq!(
                (probe.host.as_str(), probe.port, probe.path.as_str()),
                ("captive.apple.com", 443, "/hotspot-detect.html")
            );
            assert!(probe.tls.is_some());
        }

        #[tokio::test]
        async fn non_200_is_false() {
            let (probe, port) = trace_server(reply("403 Forbidden", TRACE)).await;
            assert_eq!(probe.check_ip(port).await, (false, None));
            let (probe, port) = trace_server(reply("403 Forbidden", TRACE)).await;
            assert!(!probe.check(port).await);
            let (probe, port) = trace_server(reply("200 OK", TRACE)).await;
            assert!(probe.check(port).await);
        }
    }

    /// Needs internet access: run with `cargo test -p cg-core exit_check -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn the_apple_probe_reaches_captive_apple_com() {
        assert!(CaptiveProbe::apple().check().await);
    }

    /// Needs internet access: run with `cargo test -p cg-core exit_check -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn reaches_cloudflare_through_a_plain_socks_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut greeting = [0u8; 3];
            client.read_exact(&mut greeting).await.unwrap();
            client.write_all(&[5, 0]).await.unwrap();
            let mut head = [0u8; 5];
            client.read_exact(&mut head).await.unwrap();
            let mut rest = vec![0u8; head[4] as usize + 2];
            client.read_exact(&mut rest).await.unwrap();
            let host = String::from_utf8(rest[..rest.len() - 2].to_vec()).unwrap();
            let port = u16::from_be_bytes([rest[rest.len() - 2], rest[rest.len() - 1]]);
            let mut upstream = TcpStream::connect((host.as_str(), port)).await.unwrap();
            client
                .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();
            let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        });
        assert!(HttpsProbe::cloudflare().check(port).await);
    }
}
