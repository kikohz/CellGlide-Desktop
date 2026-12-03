//! The control socket (a named pipe on Windows): newline-delimited JSON requests from
//! cellglide and cellglide-gui. The transport says who connected ([`Listener`]); the server
//! decides per request what that peer may do.

#[cfg(any(unix, test))]
use crate::access::Requester;
use crate::access::{Access, Peer, needs_full};
#[cfg(unix)]
use crate::auth::Policy;
use crate::diagnostics::{self, Sources};
use cg_core::controller::{Command, Controller};
pub use cg_core::resolver::BoxFuture;
use cg_ipc::{Check, Reason, Request, Response, from_line, read_line, to_line};
use std::io;
#[cfg(unix)]
use std::path::Path;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use zeroize::Zeroize;

pub trait DoctorApi: Send + Sync + 'static {
    fn run(&self) -> BoxFuture<'_, Vec<Check>>;
}

/// Where clients come from: a Unix socket or a named pipe, each telling who connected.
pub trait Listener: Send + 'static {
    type Conn: AsyncRead + AsyncWrite + Unpin + Send + 'static;
    fn accept(&mut self) -> BoxFuture<'_, io::Result<(Self::Conn, Peer)>>;
}

/// What a turned-away client is told: on Linux that it isn't in the cellglide group; Windows
/// has no such group.
fn denied() -> Reason {
    #[cfg(unix)]
    return Reason::NotInGroup;
    #[cfg(not(unix))]
    return Reason::NotAllowed;
}

#[cfg(unix)]
pub fn bind(path: &Path, group: &str) -> io::Result<UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
    if let Ok(Some(g)) = nix::unistd::Group::from_name(group) {
        nix::unistd::chown(path, None, Some(g.gid)).map_err(io::Error::from)?;
    }
    Ok(listener)
}

/// The Unix control socket: the policy's members get full access, everyone else is denied.
#[cfg(unix)]
pub struct SocketListener {
    listener: UnixListener,
    policy: Policy,
}

#[cfg(unix)]
impl SocketListener {
    pub fn new(listener: UnixListener, policy: Policy) -> SocketListener {
        SocketListener { listener, policy }
    }
}

#[cfg(unix)]
impl Listener for SocketListener {
    type Conn = UnixStream;

    fn accept(&mut self) -> BoxFuture<'_, io::Result<(UnixStream, Peer)>> {
        Box::pin(async move {
            let (stream, _) = self.listener.accept().await?;
            // SO_PEERCRED: the kernel's word on who connected, used for authorization and to
            // know whose names a diagnostics bundle must hide.
            let cred = stream.peer_cred().ok();
            let allowed = cred
                .as_ref()
                .is_some_and(|cred| self.policy.allows(cred.uid(), cred.gid()));
            let peer = Peer {
                access: if allowed {
                    Access::Full
                } else {
                    Access::Denied
                },
                requester: cred.map_or(Requester::Unknown, |cred| Requester::Uid(cred.uid())),
            };
            Ok((stream, peer))
        })
    }
}

pub async fn serve<L: Listener>(
    mut listener: L,
    controller: Controller,
    doctor: Arc<dyn DoctorApi>,
    sources: Arc<Sources>,
) {
    let mut failing = false;
    loop {
        let (conn, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(error) => {
                // Out of descriptors: back off instead of spinning; warn once per streak.
                if !failing {
                    tracing::warn!(%error, "control socket accept failed");
                    failing = true;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                continue;
            }
        };
        failing = false;
        if peer.access == Access::Denied {
            tokio::spawn(turn_away(conn));
            continue;
        }
        tokio::spawn(client(
            conn,
            peer,
            controller.clone(),
            doctor.clone(),
            sources.clone(),
        ));
    }
}

/// Reads the request first so the client never writes into a closed connection, answers
/// with one error line and hangs up.
async fn turn_away<C: AsyncRead + AsyncWrite + Unpin>(conn: C) {
    let (r, mut w) = tokio::io::split(conn);
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        read_line(&mut BufReader::new(r)),
    )
    .await;
    let reply = Response::Error { reason: denied() };
    let _ = w.write_all(&to_line(&reply)).await;
}

async fn client<C: AsyncRead + AsyncWrite + Unpin>(
    conn: C,
    peer: Peer,
    controller: Controller,
    doctor: Arc<dyn DoctorApi>,
    sources: Arc<Sources>,
) {
    let (r, mut w) = tokio::io::split(conn);
    let mut r = BufReader::new(r);
    loop {
        let line = match read_line(&mut r).await {
            Ok(Some(line)) => line,
            Ok(None) => return,
            Err(_) => {
                let _ = w
                    .write_all(&to_line(&Response::Error {
                        reason: Reason::BadRequest,
                    }))
                    .await;
                return;
            }
        };
        let mut reply = match from_line::<Request>(&line) {
            Err(_) => Response::Error {
                reason: Reason::BadRequest,
            },
            // Anything else stays open to a read-only peer, on the same connection.
            Ok(request) if peer.access != Access::Full && needs_full(&request) => Response::Error {
                reason: Reason::NotAllowed,
            },
            Ok(Request::Hello) => Response::Hello {
                protocol: cg_ipc::PROTOCOL_VERSION,
                version: env!("CARGO_PKG_VERSION").into(),
            },
            Ok(Request::Status) => Response::Status {
                snapshot: controller.snapshot(),
            },
            Ok(Request::Doctor) => Response::Doctor {
                checks: doctor.run().await,
            },
            Ok(Request::History { day }) => history(&controller, day).await,
            Ok(Request::Diagnostics { range, contact }) => {
                let checks = doctor.run().await;
                match diagnostics::build(
                    &sources,
                    range,
                    contact,
                    &controller.snapshot(),
                    &checks,
                    &peer.requester,
                    jiff::Timestamp::now(),
                )
                .await
                {
                    Ok(json) => Response::Diagnostics { json },
                    Err(reason) => Response::Error { reason },
                }
            }
            Ok(Request::Connect { serial }) => {
                outcome(controller.send(Command::Connect { serial }).await)
            }
            Ok(Request::Disconnect) => outcome(controller.send(Command::Disconnect).await),
            Ok(Request::SetSettings {
                auto_connect,
                phone,
                strict_dns,
                wireless,
            }) => set_settings(&controller, auto_connect, phone, strict_dns, wireless).await,
            Ok(Request::ConnectWireless) => {
                outcome(controller.send(Command::ConnectWireless).await)
            }
            Ok(Request::CancelWireless) => outcome(controller.send(Command::CancelWireless).await),
            Ok(Request::ConfirmCode { matches }) => {
                outcome(controller.send(Command::ConfirmCode { matches }).await)
            }
            Ok(Request::WirelessInfo) => Response::Wireless {
                info: controller.wireless_info().await,
            },
            Ok(Request::ForgetPhone { peer_id }) => {
                outcome(controller.send(Command::ForgetPhone { peer_id }).await)
            }
            Ok(Request::RegenerateAccessPoint) => {
                outcome(controller.send(Command::RegenerateAccessPoint).await)
            }
            Ok(Request::RepairPhone { peer_id }) => {
                outcome(controller.send(Command::RepairPhone { peer_id }).await)
            }
            // Read from the shared map, never through the actor.
            Ok(Request::Destinations) => Response::Destinations {
                snapshot: controller.destinations(),
            },
            Ok(Request::Subscribe) => {
                let mut updates = controller.subscribe();
                let mut probe = [0u8; 1];
                loop {
                    let snapshot = updates.borrow_and_update().clone();
                    if w.write_all(&to_line(&Response::Status { snapshot }))
                        .await
                        .is_err()
                    {
                        return;
                    }
                    // A subscriber that hangs up is let go now, not at the next change;
                    // anything else it sends is ignored.
                    loop {
                        tokio::select! {
                            changed = updates.changed() => match changed {
                                Ok(()) => break,
                                Err(_) => return,
                            },
                            read = r.read(&mut probe) => match read {
                                Ok(0) | Err(_) => return,
                                Ok(_) => {}
                            },
                        }
                    }
                }
            }
        };
        let mut bytes = to_line(&reply);
        let written = w.write_all(&bytes).await;
        // The access point's passphrase is not left behind in memory once it went out.
        if let Response::Wireless { info } = &mut reply {
            info.passphrase.zeroize();
            bytes.zeroize();
        }
        if written.is_err() {
            return;
        }
    }
}

/// A day of the timeline: `YYYY-MM-DD` among the seven kept, or today. The files are read
/// on a blocking thread, never by the controller's actor.
async fn history(controller: &Controller, day: Option<String>) -> Response {
    let bad_day = Response::Error {
        reason: Reason::BadDay,
    };
    let day = match day {
        None => None,
        Some(text) => match parse_day(&text) {
            Some(day) => Some(day),
            None => return bad_day,
        },
    };
    let controller = controller.clone();
    match tokio::task::spawn_blocking(move || controller.history(day)).await {
        Ok(page) if page.days.contains(&page.day) => Response::History { day: page },
        Ok(_) => bad_day,
        Err(error) => Response::Error {
            reason: Reason::Internal {
                detail: error.to_string(),
            },
        },
    }
}

/// Only the extended form `YYYY-MM-DD`.
fn parse_day(text: &str) -> Option<jiff::civil::Date> {
    let shaped = text.len() == 10
        && text.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    shaped.then(|| text.parse().ok()).flatten()
}

/// The settings first, then the wireless switch (its own command: turning it on checks the
/// access point, and a failure leaves the other settings applied and the switch off). A request
/// with only the switch leaves the other settings, and the retry they would cause, alone.
async fn set_settings(
    controller: &Controller,
    auto_connect: Option<bool>,
    phone: Option<cg_ipc::PhoneChoice>,
    strict_dns: Option<bool>,
    wireless: Option<bool>,
) -> Response {
    let others = auto_connect.is_some() || phone.is_some() || strict_dns.is_some();
    if others || wireless.is_none() {
        let applied = controller
            .send(Command::SetSettings {
                auto_connect,
                phone,
                strict_dns,
            })
            .await;
        if applied.is_err() {
            return outcome(applied);
        }
    }
    match wireless {
        Some(enabled) => outcome(controller.send(Command::SetWireless { enabled }).await),
        None => Response::Ok,
    }
}

fn outcome(result: cg_core::Result<()>) -> Response {
    match result {
        Ok(()) => Response::Ok,
        Err(error) => Response::Error {
            reason: error.reason(),
        },
    }
}

/// A controller on fakes behind [`serve`], for the server's tests and the transports'.
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use cg_core::controller::{ControllerConfig, HealthTiming};
    use cg_core::testing::{
        FakeBackend, FakeMux, FakeProbe, FakeTunnelProbe, SharedFake, SharedProbe,
    };
    use std::path::Path;
    use std::time::Duration;

    pub struct NoDoctor;
    impl DoctorApi for NoDoctor {
        fn run(&self) -> BoxFuture<'_, Vec<Check>> {
            Box::pin(async { vec![Check::new(cg_ipc::CheckId::Tun, true)] })
        }
    }

    /// A journal that holds more than the bundle can carry, so the reply is near its 1 MB limit.
    #[cfg(unix)]
    pub fn test_sources(root: &Path) -> Sources {
        let word_line = "zzzzz ".repeat(100);
        Sources {
            log: diagnostics::LogSource::Journal(vec![
                "sh".into(),
                "-c".into(),
                format!("yes '{word_line}' | head -n 2000"),
                "sh".into(),
            ]),
            root: root.to_path_buf(),
            health: None,
            hostname: Some("tester-host".into()),
            netbios: None,
        }
    }

    #[cfg(windows)]
    pub fn test_sources(root: &Path) -> Sources {
        Sources {
            log: diagnostics::LogSource::Files(root.join("logs")),
            root: root.to_path_buf(),
            health: None,
            hostname: Some("tester-host".into()),
            netbios: None,
        }
    }

    /// Serves `listener` with a controller whose state lives under `dir`; keep the mux alive.
    pub async fn spawn_server<L: Listener>(dir: &Path, listener: L) -> FakeMux {
        spawn_server_with(dir, listener, |_| {}).await
    }

    /// As [`spawn_server`], with `adjust` applied to the controller's configuration last.
    pub async fn spawn_server_with<L: Listener>(
        dir: &Path,
        listener: L,
        adjust: impl FnOnce(&mut ControllerConfig),
    ) -> FakeMux {
        let mux = FakeMux::start().await;
        let mut config =
            ControllerConfig::new(mux.endpoint(), Arc::new(SharedFake(FakeBackend::new())));
        config.exit_probe = Arc::new(SharedProbe(FakeProbe::new()));
        config.tunnel_probe = FakeTunnelProbe::new();
        config.health_dir = Some(dir.join("health"));
        config.health = HealthTiming {
            quick: Duration::from_secs(30),
            quick_timeout: Duration::from_millis(500),
            full: Duration::from_secs(30),
            retry: Duration::from_secs(5),
            early_spacing: Duration::from_millis(300),
            quick_fail_after: 2,
        };
        adjust(&mut config);
        let controller = Controller::spawn(config);
        let sources = Arc::new(test_sources(dir));
        tokio::spawn(serve(listener, controller, Arc::new(NoDoctor), sources));
        mux
    }
}

/// Per-request access through an in-memory transport, on every platform.
#[cfg(test)]
mod access_tests {
    use super::test_support::spawn_server;
    use super::*;
    use cg_ipc::DiagRange;
    use tokio::io::DuplexStream;
    use tokio::sync::mpsc;

    type Dialed = (DuplexStream, Peer);

    struct MemListener(mpsc::UnboundedReceiver<Dialed>);

    impl Listener for MemListener {
        type Conn = DuplexStream;
        fn accept(&mut self) -> BoxFuture<'_, io::Result<Dialed>> {
            Box::pin(async {
                match self.0.recv().await {
                    Some(dialed) => Ok(dialed),
                    // The test is over: wait to be dropped rather than spin.
                    None => std::future::pending().await,
                }
            })
        }
    }

    fn dial(to: &mpsc::UnboundedSender<Dialed>, access: Access) -> BufReader<DuplexStream> {
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        let peer = Peer {
            access,
            requester: Requester::Unknown,
        };
        to.send((theirs, peer)).unwrap();
        BufReader::new(ours)
    }

    async fn ask(conn: &mut BufReader<DuplexStream>, request: &Request) -> Option<Response> {
        conn.get_mut().write_all(&to_line(request)).await.unwrap();
        let line = read_line(conn).await.unwrap()?;
        Some(from_line(&line).unwrap())
    }

    async fn start() -> (
        tempfile::TempDir,
        cg_core::testing::FakeMux,
        mpsc::UnboundedSender<Dialed>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        let mux = spawn_server(dir.path(), MemListener(rx)).await;
        (dir, mux, tx)
    }

    #[tokio::test]
    async fn read_only_peer_cannot_connect() {
        let (_dir, _mux, tx) = start().await;
        let mut conn = dial(&tx, Access::ReadOnly);
        let not_allowed = Some(Response::Error {
            reason: Reason::NotAllowed,
        });
        for request in [
            Request::Connect { serial: None },
            Request::Disconnect,
            Request::SetSettings {
                auto_connect: Some(false),
                phone: None,
                strict_dns: None,
                wireless: None,
            },
            Request::Diagnostics {
                range: DiagRange::Day,
                contact: None,
            },
        ] {
            assert_eq!(ask(&mut conn, &request).await, not_allowed, "{request:?}");
        }
        // The same connection still answers what a read-only peer may ask.
        assert!(matches!(
            ask(&mut conn, &Request::Status).await,
            Some(Response::Status { .. })
        ));
        assert!(matches!(
            ask(&mut conn, &Request::Hello).await,
            Some(Response::Hello { .. })
        ));
        assert!(matches!(
            ask(&mut conn, &Request::Doctor).await,
            Some(Response::Doctor { .. })
        ));
        assert!(matches!(
            ask(&mut conn, &Request::History { day: None }).await,
            Some(Response::History { .. })
        ));
        // The refused setting was never applied.
        let Some(Response::Status { snapshot }) = ask(&mut conn, &Request::Status).await else {
            panic!("expected a status");
        };
        assert!(snapshot.settings.auto_connect);
        // A full peer gets the same command through.
        let mut full = dial(&tx, Access::Full);
        assert_eq!(
            ask(&mut full, &Request::Disconnect).await,
            Some(Response::Ok)
        );
    }

    fn wireless_requests() -> Vec<Request> {
        vec![
            Request::ConnectWireless,
            Request::CancelWireless,
            Request::ConfirmCode { matches: true },
            Request::WirelessInfo,
            Request::ForgetPhone {
                peer_id: "A1".into(),
            },
            Request::RegenerateAccessPoint,
            Request::RepairPhone {
                peer_id: "A1".into(),
            },
            Request::SetSettings {
                auto_connect: None,
                phone: None,
                strict_dns: None,
                wireless: Some(true),
            },
        ]
    }

    /// A read-only peer gets no wireless request through, and never the passphrase.
    #[tokio::test]
    async fn read_only_peers_get_no_wireless_request_nor_the_passphrase() {
        let (_dir, _mux, tx) = start().await;
        let mut conn = dial(&tx, Access::ReadOnly);
        for request in wireless_requests() {
            assert_eq!(
                ask(&mut conn, &request).await,
                Some(Response::Error {
                    reason: Reason::NotAllowed
                }),
                "{request:?}"
            );
        }
        let mut full = dial(&tx, Access::Full);
        assert!(matches!(
            ask(&mut full, &Request::WirelessInfo).await,
            Some(Response::Wireless { .. })
        ));
    }

    /// A read-only peer is refused the destinations, and the refusal carries none of them; a
    /// full peer gets them (here: no session, so nothing).
    #[tokio::test]
    async fn read_only_peers_get_no_destinations() {
        let (_dir, _mux, tx) = start().await;
        let mut conn = dial(&tx, Access::ReadOnly);
        conn.get_mut()
            .write_all(&to_line(&Request::Destinations))
            .await
            .unwrap();
        let line = read_line(&mut conn).await.unwrap().unwrap();
        let text = String::from_utf8(line.clone()).unwrap();
        assert!(!text.contains("totals"), "{text}");
        assert!(!text.contains("snapshot"), "{text}");
        assert_eq!(
            from_line::<Response>(&line).unwrap(),
            Response::Error {
                reason: Reason::NotAllowed
            }
        );
        let mut full = dial(&tx, Access::Full);
        assert_eq!(
            ask(&mut full, &Request::Destinations).await,
            Some(Response::Destinations {
                snapshot: cg_ipc::DestinationsSnapshot::default()
            })
        );
    }

    /// Without the platform's ports (Linux, or this rig): nothing is available, the switch
    /// can't be turned on, and the other settings in the same request still are applied first.
    #[tokio::test]
    async fn without_the_platform_the_switch_stays_off() {
        let (_dir, _mux, tx) = start().await;
        let mut full = dial(&tx, Access::Full);
        let Some(Response::Wireless { info }) = ask(&mut full, &Request::WirelessInfo).await else {
            panic!("expected the wireless info");
        };
        assert_eq!(info.available, None);
        assert!(info.paired.is_empty() && info.passphrase.is_empty());
        let set = Request::SetSettings {
            auto_connect: Some(false),
            phone: None,
            strict_dns: None,
            wireless: Some(true),
        };
        assert_eq!(
            ask(&mut full, &set).await,
            Some(Response::Error {
                reason: Reason::WirelessUnavailable {
                    cause: cg_ipc::wireless::ApFailure::Unsupported
                }
            })
        );
        let Some(Response::Status { snapshot }) = ask(&mut full, &Request::Status).await else {
            panic!("expected a status");
        };
        assert!(!snapshot.settings.auto_connect, "applied before the switch");
        assert!(!snapshot.settings.wireless_enabled);
        assert!(!snapshot.wireless_offered);
        assert_eq!(
            ask(&mut full, &Request::ConnectWireless).await,
            Some(Response::Error {
                reason: Reason::BadRequest
            })
        );
    }

    /// With the platform (fakes) and a store: each wireless request reaches the controller.
    #[tokio::test]
    async fn wireless_requests_reach_the_controller() {
        use cg_core::testing::FakeWireless;
        use cg_core::wireless::store::{PlainSecrets, WirelessStore};
        use cg_ipc::wireless::ApFailure;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            WirelessStore::open(&dir.path().join("wireless"), Arc::new(PlainSecrets)).unwrap(),
        );
        let fake = FakeWireless::new();
        let (tx, rx) = mpsc::unbounded_channel();
        let (shared, ports) = (store.clone(), fake.ports());
        let _mux = super::test_support::spawn_server_with(dir.path(), MemListener(rx), |config| {
            config.wireless = Some(shared);
            config.wireless_ports = Some(ports);
        })
        .await;
        let mut full = dial(&tx, Access::Full);
        let switch_on = Request::SetSettings {
            auto_connect: None,
            phone: None,
            strict_dns: None,
            wireless: Some(true),
        };
        // The access point can't be opened: the switch stays off, with the cause.
        fake.fail_starts(Some(ApFailure::MobileHotspotOn));
        assert_eq!(
            ask(&mut full, &switch_on).await,
            Some(Response::Error {
                reason: Reason::WirelessUnavailable {
                    cause: ApFailure::MobileHotspotOn
                }
            })
        );
        assert!(!fake.is_up());
        fake.fail_starts(None);
        assert_eq!(ask(&mut full, &switch_on).await, Some(Response::Ok));
        assert!(!fake.is_up(), "only a check");
        let Some(Response::Status { snapshot }) = ask(&mut full, &Request::Status).await else {
            panic!("expected a status");
        };
        assert!(snapshot.settings.wireless_enabled);
        assert!(snapshot.settings.auto_connect, "left alone");

        let Some(Response::Wireless { info }) = ask(&mut full, &Request::WirelessInfo).await else {
            panic!("expected the wireless info");
        };
        assert_eq!(info.available, Some(true));
        let (ssid, passphrase) = store.access_point().unwrap();
        assert_eq!((info.ssid, info.passphrase), (ssid, passphrase.clone()));
        assert_eq!(
            ask(&mut full, &Request::RegenerateAccessPoint).await,
            Some(Response::Ok)
        );
        assert_ne!(store.access_point().unwrap().1, passphrase);
        let bad = Some(Response::Error {
            reason: Reason::BadRequest,
        });
        assert_eq!(
            ask(&mut full, &Request::ConfirmCode { matches: true }).await,
            bad
        );
        assert_eq!(
            ask(
                &mut full,
                &Request::ForgetPhone {
                    peer_id: "A1".into()
                }
            )
            .await,
            bad
        );
        assert_eq!(
            ask(
                &mut full,
                &Request::RepairPhone {
                    peer_id: "A1".into()
                }
            )
            .await,
            bad
        );
        assert_eq!(
            ask(&mut full, &Request::ConnectWireless).await,
            Some(Response::Ok)
        );
        // The attempt opens its access point on its own task.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !fake.is_up() {
            assert!(std::time::Instant::now() < deadline, "no access point");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let Some(Response::Status { snapshot }) = ask(&mut full, &Request::Status).await else {
            panic!("expected a status");
        };
        assert!(snapshot.wireless.is_some() && !snapshot.wireless_offered);
        assert_eq!(
            ask(&mut full, &Request::CancelWireless).await,
            Some(Response::Ok)
        );
        assert!(!fake.is_up());
        // The snapshot never holds the passphrase.
        let Some(Response::Status { snapshot }) = ask(&mut full, &Request::Status).await else {
            panic!("expected a status");
        };
        let passphrase = store.access_point().unwrap().1;
        assert!(
            !String::from_utf8(to_line(&snapshot))
                .unwrap()
                .contains(&passphrase)
        );
    }

    #[tokio::test]
    async fn denied_peer_gets_one_error_line() {
        let (_dir, _mux, tx) = start().await;
        let mut conn = dial(&tx, Access::Denied);
        assert_eq!(
            ask(&mut conn, &Request::Status).await,
            Some(Response::Error { reason: denied() })
        );
        // Then the server hangs up.
        assert_eq!(read_line(&mut conn).await.unwrap(), None);
        #[cfg(unix)]
        assert_eq!(denied(), Reason::NotInGroup);
        #[cfg(windows)]
        assert_eq!(denied(), Reason::NotAllowed);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::test_support::spawn_server;
    use super::*;
    use cg_core::testing::FakeMux;
    use cg_ipc::client;
    use std::time::Duration;
    use tokio::io::AsyncWriteExt;

    /// The tests hold the socket path; the client takes an endpoint.
    fn ep(path: &std::path::Path) -> cg_ipc::Endpoint {
        cg_ipc::Endpoint::Unix(path.into())
    }

    async fn start(policy: Policy) -> (tempfile::TempDir, std::path::PathBuf, FakeMux) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.sock");
        let listener = bind(&path, "no-such-group-cellglide-test").unwrap();
        let mux = spawn_server(dir.path(), SocketListener::new(listener, policy)).await;
        (dir, path, mux)
    }
    fn me() -> Policy {
        let uid = nix::unistd::getuid().as_raw();
        Policy::for_test(None, move |_| vec![]).with_extra_uid(uid)
    }

    #[tokio::test]
    async fn answers_status_doctor_and_commands() {
        let (_dir, path, _mux) = start(me()).await;
        assert!(matches!(
            client::request(&ep(&path), &Request::Hello).await.unwrap(),
            Response::Hello {
                protocol: cg_ipc::PROTOCOL_VERSION,
                ..
            }
        ));
        assert!(matches!(
            client::request(&ep(&path), &Request::Status).await.unwrap(),
            Response::Status { .. }
        ));
        assert!(
            matches!(client::request(&ep(&path), &Request::Doctor).await.unwrap(), Response::Doctor { checks } if checks.len() == 1)
        );
        assert_eq!(
            client::request(&ep(&path), &Request::Disconnect)
                .await
                .unwrap(),
            Response::Ok
        );
        let mut updates = client::subscribe(&ep(&path)).await.unwrap();
        assert!(updates.recv().await.is_some());
    }

    #[tokio::test]
    async fn settings_round_trip() {
        let (_dir, path, _mux) = start(me()).await;
        let set = Request::SetSettings {
            auto_connect: Some(false),
            phone: None,
            strict_dns: Some(false),
            wireless: None,
        };
        assert_eq!(
            client::request(&ep(&path), &set).await.unwrap(),
            Response::Ok
        );
        let Response::Status { snapshot } =
            client::request(&ep(&path), &Request::Status).await.unwrap()
        else {
            panic!("expected a status");
        };
        assert!(!snapshot.settings.auto_connect);
        assert!(!snapshot.settings.strict_dns);
    }

    #[tokio::test]
    async fn history_round_trip() {
        let (_dir, path, _mux) = start(me()).await;
        let reply = client::request(&ep(&path), &Request::History { day: None })
            .await
            .unwrap();
        let Response::History { day } = reply else {
            panic!("expected a history page: {reply:?}");
        };
        assert_eq!(day.days.len(), 7);
        assert_eq!(day.days.last(), Some(&day.day));
        assert!(day.begin <= day.end);
        // The service wrote its start to the timeline.
        assert!(
            day.events
                .iter()
                .any(|e| e.kind == cg_ipc::health::EventKind::ServiceStarted)
        );
        let first = day.days[0].clone();
        let reply = client::request(
            &ep(&path),
            &Request::History {
                day: Some(first.clone()),
            },
        )
        .await
        .unwrap();
        assert!(matches!(reply, Response::History { day } if day.day == first));
        let too_old: jiff::civil::Date = first.parse().unwrap();
        let too_old = too_old.yesterday().unwrap().to_string();
        let tomorrow: jiff::civil::Date = day.day.parse().unwrap();
        let tomorrow = tomorrow.tomorrow().unwrap().to_string();
        for bad in [
            "nonsense",
            "20261016",
            "2026-1-16",
            too_old.as_str(),
            tomorrow.as_str(),
        ] {
            assert_eq!(
                client::request(
                    &ep(&path),
                    &Request::History {
                        day: Some(bad.into())
                    }
                )
                .await
                .unwrap(),
                Response::Error {
                    reason: Reason::BadDay
                },
                "{bad}"
            );
        }
    }

    #[tokio::test]
    async fn diagnostics_round_trip() {
        use cg_ipc::DiagRange;
        let (_dir, path, _mux) = start(me()).await;
        let reply = client::request(
            &ep(&path),
            &Request::Diagnostics {
                range: DiagRange::Day,
                contact: None,
            },
        )
        .await
        .unwrap();
        let Response::Diagnostics { json } = reply else {
            panic!("expected diagnostics: {reply:?}");
        };
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["platform"], "linux");
        assert_eq!(v["format"], 1);
        // The journal held ~1.2 MB; the bundle is cut to fit 1 MB and still comes back whole.
        assert!(json.len() > 800_000 && json.len() <= cg_diag::bundle::MAX_BYTES);
        assert!(v.get("contact").is_none());
        assert!(
            v["environment"]["Checks"]
                .as_str()
                .unwrap()
                .contains("tun ok")
        );
    }

    #[tokio::test]
    async fn garbage_line_gets_error_and_server_survives() {
        let (_dir, path, _mux) = start(me()).await;
        let mut raw = tokio::net::UnixStream::connect(&path).await.unwrap();
        raw.write_all(b"not json\n").await.unwrap();
        let mut reader = tokio::io::BufReader::new(raw);
        let line = cg_ipc::read_line(&mut reader).await.unwrap().unwrap();
        assert_eq!(
            cg_ipc::from_line::<Response>(&line).unwrap(),
            Response::Error {
                reason: Reason::BadRequest
            }
        );

        let mut flood = tokio::net::UnixStream::connect(&path).await.unwrap();
        let _ = flood.write_all(&vec![b'x'; cg_ipc::MAX_LINE * 2]).await;
        drop(flood);

        assert!(matches!(
            client::request(&ep(&path), &Request::Status).await.unwrap(),
            Response::Status { .. }
        ));
    }

    #[tokio::test]
    async fn closed_subscriber_task_ends() {
        let (_dir, path, _mux) = start(me()).await;
        let alive = || {
            tokio::runtime::Handle::current()
                .metrics()
                .num_alive_tasks()
        };
        let settle = || async {
            // The controller's own tasks come and go (usbmuxd listen): wait for quiet.
            tokio::time::sleep(Duration::from_millis(300)).await;
        };
        settle().await;
        let baseline = alive();
        for _ in 0..20 {
            let mut raw = tokio::net::UnixStream::connect(&path).await.unwrap();
            raw.write_all(&to_line(&Request::Subscribe)).await.unwrap();
            let mut reader = tokio::io::BufReader::new(raw);
            let line = cg_ipc::read_line(&mut reader).await.unwrap().unwrap();
            assert!(matches!(
                from_line::<Response>(&line).unwrap(),
                Response::Status { .. }
            ));
            drop(reader);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        while alive() > baseline {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{} subscriber tasks still alive",
                alive() - baseline
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(matches!(
            client::request(&ep(&path), &Request::Status).await.unwrap(),
            Response::Status { .. }
        ));
    }

    #[tokio::test]
    async fn strangers_are_turned_away() {
        if nix::unistd::getuid().is_root() {
            return; // root is always allowed
        }
        let (_dir, path, _mux) = start(Policy::for_test(Some(u32::MAX - 1), |_| vec![])).await;
        let reply = client::request(&ep(&path), &Request::Status).await.unwrap();
        assert_eq!(
            reply,
            Response::Error {
                reason: Reason::NotInGroup
            }
        );
    }

    #[test]
    fn socket_is_group_only() {
        use std::os::unix::fs::PermissionsExt;
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        std::fs::write(&path, "stale").unwrap();
        let _listener = bind(&path, "no-such-group-cellglide-test").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o660
        );
    }
}
