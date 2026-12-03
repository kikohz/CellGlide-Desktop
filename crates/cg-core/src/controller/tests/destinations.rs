//! The session's destination map as `Controller::destinations` shows it: one per session,
//! gone with it, and the exit address the exit checks saw.

use super::*;
use cg_ipc::DestinationsSnapshot;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Through the session's forwarder: a CONNECT to `ip:443`, `bytes` sent and echoed back by
/// the fake phone, then closed.
async fn echo_through(socks_port: u16, ip: [u8; 4], bytes: usize) {
    let mut s = TcpStream::connect(("127.0.0.1", socks_port)).await.unwrap();
    s.write_all(&[5, 1, 0]).await.unwrap();
    let mut method = [0u8; 2];
    s.read_exact(&mut method).await.unwrap();
    assert_eq!(method, [5, 0]);
    s.write_all(&[5, 1, 0, 1, ip[0], ip[1], ip[2], ip[3], 1, 187])
        .await
        .unwrap();
    let mut reply = [0u8; 10];
    s.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply[1], 0);
    let sent = vec![9u8; bytes];
    s.write_all(&sent).await.unwrap();
    let mut back = vec![0u8; bytes];
    s.read_exact(&mut back).await.unwrap();
    assert_eq!(back, sent);
    s.shutdown().await.unwrap();
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), s.read_to_end(&mut rest)).await;
}

async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..200 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test]
async fn destinations_follow_the_session() {
    let r = rig(FakePhoneOptions::default(), any_port()).await;
    assert_eq!(r.controller.destinations(), DestinationsSnapshot::default());
    let snap = connect_and_wait(&r, "connected", connected).await;
    // The first session is generation 1: the map is made after `establish` counts it.
    let first = r.controller.destinations();
    assert_eq!(first.session, Some(1));
    assert_eq!(first.started_at, None);
    assert!(first.totals.is_empty(), "the exit check is not counted");

    echo_through(snap.socks_port.unwrap(), [192, 0, 2, 10], 1000).await;
    eventually("the connection's totals", || {
        r.controller.destinations().totals.len() == 1
    })
    .await;
    let counted = r.controller.destinations();
    let total = &counted.totals[0];
    assert_eq!(total.address, "192.0.2.10");
    assert_eq!(total.path, "phone");
    assert_eq!((total.uploaded, total.downloaded), (1000, 1000));
    assert!(counted.started_at.is_some());

    r.controller.send(Command::Disconnect).await.unwrap();
    wait_for(&r.controller, "idle", |s| s.state == ConnState::Idle).await;
    assert_eq!(r.controller.destinations(), DestinationsSnapshot::default());

    r.controller
        .send(Command::Connect { serial: None })
        .await
        .unwrap();
    wait_for(&r.controller, "connected again", connected).await;
    let second = r.controller.destinations();
    assert_eq!(second.session, Some(2));
    assert!(second.totals.is_empty());
    assert_eq!(second.started_at, None);
}

/// A session that never got going (no exit) leaves no map behind.
#[tokio::test]
async fn a_failed_connect_shows_no_session() {
    let r = rig(FakePhoneOptions::default(), any_port()).await;
    r.probe.set_ok(false);
    connect_and_wait(&r, "retrying", retrying).await;
    assert_eq!(r.controller.destinations(), DestinationsSnapshot::default());
}

#[tokio::test]
async fn exit_ip_comes_from_the_exit_check() {
    let r = rig_with(
        FakePhoneOptions::default(),
        any_port(),
        false,
        fast_timing(),
    )
    .await;
    r.probe.set_ip(Some("203.0.113.9".into()));
    connect_and_wait(&r, "connected", connected).await;
    assert_eq!(
        r.controller.destinations().exit_ip.as_deref(),
        Some("203.0.113.9")
    );
    // A full check that learns no address keeps the one there was.
    r.probe.set_ip(None);
    let before = r.probe.calls();
    eventually("two more full checks", || r.probe.calls() >= before + 2).await;
    assert!(connected(&r.controller.snapshot()));
    assert_eq!(
        r.controller.destinations().exit_ip.as_deref(),
        Some("203.0.113.9")
    );
    // One that learns a new one replaces it.
    r.probe.set_ip(Some("198.51.100.7".into()));
    eventually("the new exit address", || {
        r.controller.destinations().exit_ip.as_deref() == Some("198.51.100.7")
    })
    .await;
}
