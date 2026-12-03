//! Messages between cellglide-service and its clients: one JSON object per line.
//!
//! Field names come in two styles on purpose. The socket's own messages (`Request`,
//! `Response`, `Snapshot`, `PhoneCard` and the rest of [`phone`]) are snake_case, as the
//! protocol has always been. The connection timeline in [`health`] (events, snapshots,
//! causes, event kinds) is camelCase because it is also the on-disk record, and matches the
//! Mac's `HealthModel.swift` so both platforms' logs and diagnostics bundles read the same
//! (ruling P13); so does [`Contact`], which goes into the bundle as is. Keep each type in
//! its family's style rather than converting one to the other.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

pub mod carrier;
pub mod describe;
pub mod health;
pub mod phone;
pub mod wireless;

use phone::{PhoneCard, PhoneLabel};
use std::collections::BTreeMap;

pub mod client;
#[cfg(windows)]
pub mod pipe_identity;

pub const SOCKET_PATH: &str = "/run/cellglide/control.sock";
/// The service's control pipe on Windows; clients check it is owned by LocalSystem and served
/// from session 0 (see [`pipe_identity`]).
#[cfg(windows)]
pub const PIPE_NAME: &str = r"\\.\pipe\cellglide-control";
/// Pipes the tests serve themselves start with this; they are the only pipes a client
/// connects to without checking the server's identity.
#[cfg(windows)]
pub const TEST_PIPE_PREFIX: &str = r"\\.\pipe\cellglide-test-";
/// The control pipe's security descriptor: owned by LocalSystem (the owner is what clients
/// check), full access for SYSTEM and administrators, read/write for interactive users:
/// `0x12019b` is FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_EA | FILE_WRITE_ATTRIBUTES,
/// i.e. GENERIC_WRITE without FILE_CREATE_PIPE_INSTANCE, so they can't add instances of it.
#[cfg(windows)]
pub const PIPE_SDDL: &str = "O:SYD:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x12019b;;;IU)";

/// Where the service listens: a Unix socket, or a named pipe on Windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Endpoint {
    #[cfg(unix)]
    Unix(std::path::PathBuf),
    #[cfg(windows)]
    Pipe(String),
}

impl Endpoint {
    /// The system service's endpoint: [`SOCKET_PATH`], or `PIPE_NAME` on Windows.
    pub fn system() -> Endpoint {
        #[cfg(unix)]
        return Endpoint::Unix(SOCKET_PATH.into());
        #[cfg(windows)]
        return Endpoint::Pipe(PIPE_NAME.into());
    }

    /// A socket path, or on Windows a pipe name (`\\.\pipe\name`, or just `name`).
    pub fn parse(text: &str) -> Endpoint {
        #[cfg(unix)]
        return Endpoint::Unix(text.into());
        #[cfg(windows)]
        return if text.starts_with(r"\\") {
            Endpoint::Pipe(text.into())
        } else {
            Endpoint::Pipe(format!(r"\\.\pipe\{text}"))
        };
    }
}

impl std::fmt::Display for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            #[cfg(unix)]
            Endpoint::Unix(path) => write!(f, "{}", path.display()),
            #[cfg(windows)]
            Endpoint::Pipe(name) => f.write_str(name),
        }
    }
}
pub const GROUP: &str = "cellglide";
pub const MAX_LINE: usize = 64 * 1024;
/// Replies (history, diagnostics) can be far longer than requests.
pub const MAX_REPLY_LINE: usize = 4 * 1024 * 1024;
/// Bumped whenever a message changes shape; clients check it with `Request::Hello`.
pub const PROTOCOL_VERSION: u32 = 8;

/// `CellGlide-Linux/<version>` (`CellGlide-Windows/<version>` on Windows), sent as the
/// User-Agent of every request CellGlide makes, the service's probes included.
pub fn user_agent() -> String {
    #[cfg(windows)]
    let platform = "Windows";
    #[cfg(not(windows))]
    let platform = "Linux";
    format!("CellGlide-{platform}/{}", env!("CARGO_PKG_VERSION"))
}

/// What a user typed into the diagnostics dialog: their own words, sent on purpose.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Contact {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// How much of the timeline and journal a diagnostics bundle covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagRange {
    /// The last 24 hours.
    Day,
    /// The last seven days.
    Week,
}

/// Why something failed, as a code the client renders in the user's language.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Reason {
    NoUsbService,
    PhoneNotReady,
    PhoneTooOld,
    SessionChanged,
    NoExit,
    PhoneGone,
    ResolverPortBusy {
        port: u16,
    },
    ChosenPhoneMissing,
    ForwardingStopped,
    Timeout,
    Tunnel {
        detail: String,
    },
    Internal {
        detail: String,
    },
    NotInGroup,
    /// Windows: only an administrator or a user in an active session may do this.
    NotAllowed,
    BadRequest,
    ShuttingDown,
    /// `history` asked for a day that isn't `YYYY-MM-DD` or not among the last seven.
    BadDay,
    /// The wireless switch could not be turned on: this computer can't open the access point.
    WirelessUnavailable {
        cause: wireless::ApFailure,
    },
    /// The wireless pairings (and the access point's name and passphrase) can't be read or
    /// saved.
    WirelessStoreUnavailable,
    /// Turning the wireless switch on was overtaken by a request turning it off before the
    /// access point had been tried.
    WirelessSwitchedOff,
}

#[cfg(test)]
impl Reason {
    /// One value of every variant (data-carrying ones with a sample); adding a variant fails to
    /// compile until the match below, and so the list, names it.
    pub(crate) fn all() -> Vec<Reason> {
        let all = vec![
            Reason::NoUsbService,
            Reason::PhoneNotReady,
            Reason::PhoneTooOld,
            Reason::SessionChanged,
            Reason::NoExit,
            Reason::PhoneGone,
            Reason::ResolverPortBusy { port: 1053 },
            Reason::ChosenPhoneMissing,
            Reason::ForwardingStopped,
            Reason::Timeout,
            Reason::Tunnel { detail: "x".into() },
            Reason::Internal { detail: "x".into() },
            Reason::NotInGroup,
            Reason::NotAllowed,
            Reason::BadRequest,
            Reason::ShuttingDown,
            Reason::BadDay,
            Reason::WirelessUnavailable {
                cause: wireless::ApFailure::MobileHotspotOn,
            },
            Reason::WirelessStoreUnavailable,
            Reason::WirelessSwitchedOff,
        ];
        for reason in &all {
            match reason {
                Reason::NoUsbService
                | Reason::PhoneNotReady
                | Reason::PhoneTooOld
                | Reason::SessionChanged
                | Reason::NoExit
                | Reason::PhoneGone
                | Reason::ResolverPortBusy { .. }
                | Reason::ChosenPhoneMissing
                | Reason::ForwardingStopped
                | Reason::Timeout
                | Reason::Tunnel { .. }
                | Reason::Internal { .. }
                | Reason::NotInGroup
                | Reason::NotAllowed
                | Reason::BadRequest
                | Reason::ShuttingDown
                | Reason::BadDay
                | Reason::WirelessUnavailable { .. }
                | Reason::WirelessStoreUnavailable
                | Reason::WirelessSwitchedOff => {}
            }
        }
        all
    }
}

impl Reason {
    /// The `cg-i18n` key for this reason.
    pub fn key(&self) -> &'static str {
        match self {
            Reason::NoUsbService => "reason.no_usb_service",
            Reason::PhoneNotReady => "reason.phone_not_ready",
            Reason::PhoneTooOld => "reason.phone_too_old",
            Reason::SessionChanged => "reason.session_changed",
            Reason::NoExit => "reason.no_exit",
            Reason::PhoneGone => "reason.phone_gone",
            Reason::ResolverPortBusy { .. } => "reason.resolver_port_busy",
            Reason::ChosenPhoneMissing => "reason.chosen_phone_missing",
            Reason::ForwardingStopped => "reason.forwarding_stopped",
            Reason::Timeout => "reason.timeout",
            Reason::Tunnel { .. } => "reason.tunnel",
            Reason::Internal { .. } => "reason.internal",
            Reason::NotInGroup => "reason.not_in_group",
            Reason::NotAllowed => "reason.not_allowed",
            Reason::BadRequest => "reason.bad_request",
            Reason::ShuttingDown => "reason.shutting_down",
            Reason::BadDay => "reason.bad_day",
            Reason::WirelessUnavailable { .. } => "reason.wireless_unavailable",
            Reason::WirelessStoreUnavailable => "reason.wireless_store_unavailable",
            Reason::WirelessSwitchedOff => "reason.wireless_switched_off",
        }
    }

    /// The placeholders of [`Reason::key`]'s text. A wireless `cause` is the cause's own key,
    /// which `describe::reason_text` puts into words.
    pub fn args(&self) -> Vec<(&'static str, String)> {
        match self {
            Reason::ResolverPortBusy { port } => vec![("port", port.to_string())],
            Reason::WirelessUnavailable { cause } => vec![("cause", cause.key().to_string())],
            Reason::Tunnel { detail } | Reason::Internal { detail } => {
                vec![("detail", detail.clone())]
            }
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsMode {
    /// The phone's encrypted DNS through our local resolver.
    Phone,
    /// Public resolvers through the tunnel (the phone's CellGlide DNS is off).
    Public,
    /// The system wouldn't let CellGlide set DNS; lookups use the original network.
    Unmanaged,
}

/// Windows' strict DNS while connected: port 53 blocked on the other adapters so Windows
/// can't also ask their servers. Not applicable on other platforms, or while not connected.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StrictDns {
    #[default]
    NotApplicable,
    On,
    /// It couldn't be turned on; DNS queries may also go to the other adapters' servers.
    Off {
        reason: String,
    },
    /// The user turned it off in settings.
    Disabled,
    /// A state this build doesn't know, from a newer service: shown as nothing.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnState {
    /// usbmuxd is not reachable.
    NoUsbService,
    #[default]
    NoPhone,
    /// More than one iPhone is attached and none was chosen.
    ChoosePhone,
    /// A phone is attached; nobody asked to connect.
    Idle,
    Connecting,
    Connected {
        phone_version: String,
        dns: DnsMode,
        /// Over the access point rather than the cable (absent before version 7: USB).
        #[serde(default)]
        wireless: bool,
    },
    /// Asked to connect; the last attempt failed and will be retried.
    Retrying {
        reason: Reason,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub auto_connect: bool,
    pub chosen_serial: Option<String>,
    /// Windows' strict DNS while connected; on by default (and from a service before it).
    #[serde(default = "default_true")]
    pub strict_dns: bool,
    /// The wireless switch; off by default (and from a service before it).
    #[serde(default)]
    pub wireless_enabled: bool,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            auto_connect: true,
            chosen_serial: None,
            strict_dns: true,
            wireless_enabled: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PhoneChoice {
    Auto,
    Serial { serial: String },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub state: ConnState,
    /// Serials of attached iPhones.
    pub devices: Vec<String>,
    pub selected: Option<String>,
    pub wants_connection: bool,
    #[serde(default)]
    pub phone: Option<PhoneCard>,
    /// Names and models of known phones, by serial.
    #[serde(default)]
    pub labels: BTreeMap<String, PhoneLabel>,
    #[serde(default)]
    pub settings: Settings,
    /// The open issue, if any, and the last one that ended.
    #[serde(default)]
    pub health: health::HealthStatus,
    /// The local SOCKS port the tunnel uses, while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socks_port: Option<u16>,
    /// Strict DNS, while connected (`NotApplicable` otherwise and on Linux).
    #[serde(default)]
    pub strict_dns: StrictDns,
    /// The wireless attempt while one runs, or after it failed; left out of the JSON otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wireless: Option<wireless::WirelessStatus>,
    /// Offer "Connect wirelessly": the switch is on, this computer has the access point and the
    /// pairing store, no session or wireless attempt runs, and no device on USB is in play (one a
    /// connection would use that is not known to stay silent; two with none chosen are not).
    #[serde(default)]
    pub wireless_offered: bool,
    /// The wireless switch is being turned on: the access point is being tried (a few seconds;
    /// the switch shows as busy).
    #[serde(default)]
    pub wireless_checking: bool,
}

impl Snapshot {
    /// The address for apps that take a manual proxy: only while the tunnel runs.
    pub fn proxy_address(&self) -> Option<String> {
        self.socks_port
            .map(|port| format!("socks5h://127.0.0.1:{port}"))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Hello,
    Status,
    Connect {
        serial: Option<String>,
    },
    Disconnect,
    SetSettings {
        auto_connect: Option<bool>,
        phone: Option<PhoneChoice>,
        /// Windows' strict DNS; takes effect at once while connected.
        #[serde(default)]
        strict_dns: Option<bool>,
        /// The wireless switch. Turning it on first checks that this computer can open the
        /// access point; if not, the switch stays off (`Reason::WirelessUnavailable`).
        #[serde(default)]
        wireless: Option<bool>,
    },
    Doctor,
    Subscribe,
    /// One day of the connection timeline; `day` is `YYYY-MM-DD`, `None` for today.
    History {
        #[serde(default)]
        day: Option<String>,
    },
    /// The service builds the redacted diagnostics bundle (JSON) for the requester to review and send.
    Diagnostics {
        range: DiagRange,
        #[serde(default)]
        contact: Option<Contact>,
    },
    /// Opens the access point and connects to the iPhone that joins it, pairing it by code
    /// if it has no pairing. The progress is `Snapshot::wireless`.
    ConnectWireless,
    /// Ends the wireless attempt or session and closes the access point.
    CancelWireless,
    /// The answer to the code shown in the wireless phase `pairing`: whether the iPhone shows
    /// the same code.
    ConfirmCode {
        matches: bool,
    },
    /// The access point's name and passphrase and the paired iPhones (`Response::Wireless`).
    WirelessInfo,
    /// Removes a pairing; a wireless session with that iPhone is ended first.
    ForgetPhone {
        peer_id: String,
    },
    /// Replaces the access point's name and passphrase (iPhones join the new network again).
    /// Refused while a wireless attempt runs.
    RegenerateAccessPoint,
    /// Like `ConnectWireless`, but only for this paired iPhone, which is paired by code again
    /// even if its pairing still looks good; the new pairing replaces it once saved.
    RepairPhone {
        peer_id: String,
    },
    /// What the current session sent where (`Response::Destinations`). Full access only.
    Destinations,
}

/// The answer to `Request::Destinations`: the current phone session's bytes per remote
/// address. Memory only: the service never logs or stores it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationsSnapshot {
    /// The session's code, new with every session; `None` without a session.
    pub session: Option<u64>,
    /// When the session's first bytes were counted.
    pub started_at: Option<jiff::Timestamp>,
    /// The address the phone's traffic leaves from, as the last exit check saw it.
    pub exit_ip: Option<String>,
    pub totals: Vec<DestinationTotal>,
}

/// Bytes to one remote address, for one site, over one way out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DestinationTotal {
    /// The site's name, empty when none is known.
    pub site: String,
    pub address: String,
    /// The way out: `phone` (`cg_map::places::Path` in snake_case).
    pub path: String,
    pub uploaded: u64,
    pub downloaded: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckId {
    Service,
    Group,
    Usbmuxd,
    Phone,
    Trust,
    Resolved,
    Polkit,
    PolkitRule,
    Tun,
    /// Windows: Apple's device service is installed and running.
    AppleService,
    /// Windows: wintun.dll is present and properly signed.
    Wintun,
    /// Windows: nothing else holds the resolver's port 53.
    Dns,
    /// Windows: this computer can open the wireless access point (only listed while the
    /// wireless switch is on).
    WirelessAccessPoint,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub id: CheckId,
    pub ok: bool,
    /// Arguments for the check's text, e.g. `count`, `serials`, `error`, `running`.
    #[serde(default)]
    pub args: std::collections::BTreeMap<String, String>,
}

impl Check {
    pub fn new(id: CheckId, ok: bool) -> Check {
        Check {
            id,
            ok,
            args: Default::default(),
        }
    }

    pub fn with(mut self, name: &str, value: impl Into<String>) -> Check {
        self.args.insert(name.into(), value.into());
        self
    }
}

/// Windows: the `app` of an `AppleService` check whose usbmuxd is the Apple Devices app's
/// rather than a Windows service's. The user's session starts it, so the desktop app can start
/// it again when it isn't answering.
pub const APPLE_DEVICES_APP: &str = "apple_devices";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
// A status reply carries the whole phone card; replies are short-lived, so boxing buys nothing.
#[allow(clippy::large_enum_variant)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Hello {
        protocol: u32,
        version: String,
    },
    Status {
        snapshot: Snapshot,
    },
    Ok,
    Error {
        reason: Reason,
    },
    Doctor {
        checks: Vec<Check>,
    },
    History {
        day: health::HistoryDay,
    },
    /// The bundle as pretty JSON text, exactly what `cellglide diagnostics` shows and uploads.
    Diagnostics {
        json: String,
    },
    /// The answer to `WirelessInfo`, which only full-access clients may ask (it holds the
    /// passphrase).
    Wireless {
        info: wireless::WirelessInfo,
    },
    /// The answer to `Destinations`, which only full-access clients may ask.
    Destinations {
        snapshot: DestinationsSnapshot,
    },
}

pub fn to_line<T: Serialize>(value: &T) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(value).expect("IPC types always serialize");
    bytes.push(b'\n');
    bytes
}

pub fn from_line<T: DeserializeOwned>(line: &[u8]) -> serde_json::Result<T> {
    serde_json::from_slice(line)
}

/// One line without its newline; `None` at a clean end of stream.
pub async fn read_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
) -> std::io::Result<Option<Vec<u8>>> {
    read_line_limited(reader, MAX_LINE).await
}

/// Like [`read_line`] with a chosen limit: clients read replies with [`MAX_REPLY_LINE`].
pub async fn read_line_limited<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let read = reader
        .take(limit as u64 + 1)
        .read_until(b'\n', &mut line)
        .await?;
    if read == 0 {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "line too long or truncated",
        ));
    }
    line.pop();
    Ok(Some(line))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_leaves_out_what_is_missing() {
        let both = Contact {
            email: Some("a@b.co".into()),
            note: Some("hi".into()),
        };
        assert_eq!(
            serde_json::to_string(&both).unwrap(),
            r#"{"email":"a@b.co","note":"hi"}"#
        );
        assert_eq!(serde_json::to_string(&Contact::default()).unwrap(), "{}");
        let parsed: Contact = serde_json::from_str(r#"{"note":"x"}"#).unwrap();
        assert_eq!(parsed.email, None);
        assert_eq!(parsed.note.as_deref(), Some("x"));
    }

    /// The wireless status is left out unless there is one, and a snapshot from before it
    /// (version 6) still reads.
    #[test]
    fn the_wireless_status_is_optional_on_the_wire() {
        let none = String::from_utf8(to_line(&Snapshot::default())).unwrap();
        let top: serde_json::Value = serde_json::from_str(&none).unwrap();
        assert!(top.get("wireless").is_none(), "{none}");
        let old: Snapshot = from_line(none.trim_end().as_bytes()).unwrap();
        assert_eq!(old.wireless, None);
        let with = Snapshot {
            wireless: Some(wireless::WirelessStatus {
                phase: wireless::WirelessPhaseView::Connected,
                ssid: Some("CellGlide-AB12".into()),
                weak: true,
                name_clash: false,
                last_error: Some(Reason::NoExit),
                hint: None,
            }),
            ..Snapshot::default()
        };
        let line = to_line(&with);
        assert_eq!(
            from_line::<Snapshot>(&line[..line.len() - 1]).unwrap(),
            with
        );
    }

    /// A whole version 6 snapshot (connected over USB, before any wireless field) still reads:
    /// over USB, the switch off, nothing offered.
    #[test]
    fn a_version_6_snapshot_still_reads() {
        let v6 = br#"{"state":{"state":"connected","phone_version":"2.2.0","dns":"phone"},"devices":["00008110-000A"],"selected":"00008110-000A","wants_connection":true,"phone":null,"labels":{},"settings":{"auto_connect":true,"chosen_serial":null,"strict_dns":true},"health":{},"socks_port":41234,"strict_dns":{"state":"on"}}"#;
        let snap: Snapshot = from_line(v6).unwrap();
        assert_eq!(
            snap.state,
            ConnState::Connected {
                phone_version: "2.2.0".into(),
                dns: DnsMode::Phone,
                wireless: false,
            }
        );
        assert!(!snap.settings.wireless_enabled);
        assert!(!snap.wireless_offered);
        assert_eq!(snap.wireless, None);
        assert_eq!(snap.socks_port, Some(41234));
    }

    #[test]
    fn version_7_fields_on_the_wire() {
        let snap = Snapshot {
            state: ConnState::Connected {
                phone_version: "2.2.0".into(),
                dns: DnsMode::Phone,
                wireless: true,
            },
            settings: Settings {
                wireless_enabled: true,
                ..Settings::default()
            },
            wireless_offered: true,
            ..Snapshot::default()
        };
        let line = String::from_utf8(to_line(&snap)).unwrap();
        for part in [
            r#""state":{"state":"connected","phone_version":"2.2.0","dns":"phone","wireless":true}"#,
            r#""wireless_enabled":true"#,
            r#""wireless_offered":true"#,
        ] {
            assert!(line.contains(part), "{part} in {line}");
        }
        assert_eq!(
            from_line::<Snapshot>(line.trim_end().as_bytes()).unwrap(),
            snap
        );
        let requests = [
            (Request::ConnectWireless, r#"{"cmd":"connect_wireless"}"#),
            (Request::CancelWireless, r#"{"cmd":"cancel_wireless"}"#),
            (
                Request::ConfirmCode { matches: true },
                r#"{"cmd":"confirm_code","matches":true}"#,
            ),
            (Request::WirelessInfo, r#"{"cmd":"wireless_info"}"#),
            (
                Request::ForgetPhone {
                    peer_id: "A1".into(),
                },
                r#"{"cmd":"forget_phone","peer_id":"A1"}"#,
            ),
            (
                Request::RegenerateAccessPoint,
                r#"{"cmd":"regenerate_access_point"}"#,
            ),
            (
                Request::RepairPhone {
                    peer_id: "A1".into(),
                },
                r#"{"cmd":"repair_phone","peer_id":"A1"}"#,
            ),
            (
                Request::SetSettings {
                    auto_connect: None,
                    phone: None,
                    strict_dns: None,
                    wireless: Some(true),
                },
                r#"{"cmd":"set_settings","auto_connect":null,"phone":null,"strict_dns":null,"wireless":true}"#,
            ),
        ];
        for (request, json) in requests {
            assert_eq!(
                String::from_utf8(to_line(&request)).unwrap(),
                format!("{json}\n")
            );
            assert_eq!(from_line::<Request>(json.as_bytes()).unwrap(), request);
        }
        assert_eq!(
            to_line(&Response::Error {
                reason: Reason::WirelessUnavailable {
                    cause: wireless::ApFailure::RadioOff
                }
            }),
            b"{\"type\":\"error\",\"reason\":{\"code\":\"wireless_unavailable\",\"cause\":\"radio_off\"}}\n"
        );
        assert_eq!(
            to_line(&Response::Error {
                reason: Reason::WirelessStoreUnavailable
            }),
            b"{\"type\":\"error\",\"reason\":{\"code\":\"wireless_store_unavailable\"}}\n"
        );
    }

    /// The passphrase is on the wire for the client that asked, and never in `Debug` (logs).
    #[test]
    fn the_wireless_reply_carries_the_passphrase_but_never_prints_it() {
        let reply = Response::Wireless {
            info: wireless::WirelessInfo {
                available: Some(true),
                unavailable: None,
                ssid: "CellGlide-AB12".into(),
                passphrase: "abcd-efgh-2345".into(),
                paired: vec![wireless::PairedPhone {
                    peer_id: "A1".into(),
                    name: "Test iPhone".into(),
                    method: wireless::PairingMethod::Code,
                    stale: false,
                    created_at: 1_763_000_000,
                }],
            },
        };
        let line = String::from_utf8(to_line(&reply)).unwrap();
        assert_eq!(
            line,
            "{\"type\":\"wireless\",\"info\":{\"available\":true,\"unavailable\":null,\"ssid\":\"CellGlide-AB12\",\"passphrase\":\"abcd-efgh-2345\",\"paired\":[{\"peer_id\":\"A1\",\"name\":\"Test iPhone\",\"method\":\"code\",\"stale\":false,\"created_at\":1763000000}]}}\n"
        );
        assert_eq!(
            from_line::<Response>(line.trim_end().as_bytes()).unwrap(),
            reply
        );
        let printed = format!("{reply:?}");
        assert!(!printed.contains("abcd-efgh-2345"), "{printed}");
        assert!(printed.contains("CellGlide-AB12"), "{printed}");
    }

    #[test]
    fn proxy_address_only_with_a_port() {
        let mut s = Snapshot::default();
        assert_eq!(s.proxy_address(), None);
        assert!(
            !String::from_utf8(to_line(&s))
                .unwrap()
                .contains("socks_port")
        );
        s.socks_port = Some(41234);
        assert_eq!(
            s.proxy_address().as_deref(),
            Some("socks5h://127.0.0.1:41234")
        );
    }

    #[test]
    fn wire_shapes_are_stable() {
        assert_eq!(to_line(&Request::Hello), b"{\"cmd\":\"hello\"}\n");
        assert_eq!(
            to_line(&Response::Error {
                reason: Reason::ResolverPortBusy { port: 1053 }
            }),
            b"{\"type\":\"error\",\"reason\":{\"code\":\"resolver_port_busy\",\"port\":1053}}\n"
        );
        assert_eq!(
            to_line(&Request::SetSettings {
                auto_connect: Some(false),
                phone: Some(PhoneChoice::Serial {
                    serial: "ab".into()
                }),
                strict_dns: Some(false),
                wireless: None,
            }),
            b"{\"cmd\":\"set_settings\",\"auto_connect\":false,\"phone\":{\"mode\":\"serial\",\"serial\":\"ab\"},\"strict_dns\":false,\"wireless\":null}\n"
        );
        let connected = Snapshot {
            state: ConnState::Connected {
                phone_version: "2.2.0".into(),
                dns: DnsMode::Unmanaged,
                wireless: false,
            },
            ..Snapshot::default()
        };
        assert!(
            String::from_utf8(to_line(&connected))
                .unwrap()
                .contains("\"dns\":\"unmanaged\"")
        );
        assert_eq!(PROTOCOL_VERSION, 8);
        assert_eq!(
            to_line(&Request::History {
                day: Some("2026-10-16".into())
            }),
            b"{\"cmd\":\"history\",\"day\":\"2026-10-16\"}\n"
        );
        assert_eq!(
            from_line::<Request>(b"{\"cmd\":\"history\"}").unwrap(),
            Request::History { day: None }
        );
        assert_eq!(
            to_line(&Response::Error {
                reason: Reason::BadDay
            }),
            b"{\"type\":\"error\",\"reason\":{\"code\":\"bad_day\"}}\n"
        );
        assert_eq!(
            to_line(&Request::Diagnostics {
                range: DiagRange::Week,
                contact: Some(Contact {
                    email: Some("a@b.co".into()),
                    note: None
                })
            }),
            b"{\"cmd\":\"diagnostics\",\"range\":\"week\",\"contact\":{\"email\":\"a@b.co\"}}\n"
        );
        assert_eq!(
            from_line::<Request>(b"{\"cmd\":\"diagnostics\",\"range\":\"day\"}").unwrap(),
            Request::Diagnostics {
                range: DiagRange::Day,
                contact: None
            }
        );
        assert_eq!(
            to_line(&Response::Diagnostics { json: "{}".into() }),
            b"{\"type\":\"diagnostics\",\"json\":\"{}\"}\n"
        );
        let check = Check::new(CheckId::Trust, false).with("serials", "ab");
        assert_eq!(
            to_line(&check),
            b"{\"id\":\"trust\",\"ok\":false,\"args\":{\"serials\":\"ab\"}}\n"
        );
        let snap = Snapshot {
            state: ConnState::Retrying {
                reason: Reason::NoExit,
            },
            ..Snapshot::default()
        };
        let back: Snapshot = from_line(&to_line(&snap)).unwrap();
        assert_eq!(back, snap);
        assert_eq!(Snapshot::default().state, ConnState::NoPhone);
    }

    /// Strict DNS joined protocol 6 as an optional field: a snapshot without it (from a
    /// service before it, or Linux's default) reads as not applicable.
    #[test]
    fn strict_dns_on_the_wire() {
        let off = Snapshot {
            strict_dns: StrictDns::Off {
                reason: "BFE unavailable".into(),
            },
            ..Snapshot::default()
        };
        let line = String::from_utf8(to_line(&off)).unwrap();
        assert!(
            line.contains(r#""strict_dns":{"state":"off","reason":"BFE unavailable"}"#),
            "{line}"
        );
        assert_eq!(from_line::<Snapshot>(line.as_bytes()).unwrap(), off);
        let on = Snapshot {
            strict_dns: StrictDns::On,
            ..Snapshot::default()
        };
        assert!(
            String::from_utf8(to_line(&on))
                .unwrap()
                .contains(r#""strict_dns":{"state":"on"}"#)
        );
        let old = br#"{"state":{"state":"no_phone"},"devices":[],"selected":null,"wants_connection":false}"#;
        assert_eq!(
            from_line::<Snapshot>(old).unwrap().strict_dns,
            StrictDns::NotApplicable
        );
    }

    /// A state from a newer service reads as unknown rather than failing the whole snapshot.
    #[test]
    fn unknown_strict_dns_state_parses() {
        let s: StrictDns = serde_json::from_str(r#"{"state":"something_new"}"#).unwrap();
        assert_eq!(s, StrictDns::Unknown);
        // A new state with fields of its own (the tagged shape: fields beside `state`).
        let s: StrictDns =
            serde_json::from_str(r#"{"state":"paused","reason":"x","n":3}"#).unwrap();
        assert_eq!(s, StrictDns::Unknown);
        // Inside a whole snapshot, too.
        let line = br#"{"state":{"state":"no_phone"},"devices":[],"selected":null,"wants_connection":false,"strict_dns":{"state":"paused","reason":"x"}}"#;
        assert_eq!(
            from_line::<Snapshot>(line).unwrap().strict_dns,
            StrictDns::Unknown
        );
    }

    /// Settings and requests from before the strict DNS switch: it reads as on, and a
    /// request without it leaves it alone.
    #[test]
    fn old_settings_and_requests_still_parse() {
        let s: Settings =
            serde_json::from_str(r#"{"auto_connect":true,"chosen_serial":null}"#).unwrap();
        assert!(s.strict_dns);
        let r: Request =
            serde_json::from_str(r#"{"cmd":"set_settings","auto_connect":null,"phone":null}"#)
                .unwrap();
        assert_eq!(
            r,
            Request::SetSettings {
                auto_connect: None,
                phone: None,
                strict_dns: None,
                wireless: None,
            }
        );
    }

    #[test]
    fn disabled_strict_dns_on_the_wire() {
        let line = serde_json::to_string(&StrictDns::Disabled).unwrap();
        assert_eq!(line, r#"{"state":"disabled"}"#);
        assert_eq!(
            serde_json::from_str::<StrictDns>(&line).unwrap(),
            StrictDns::Disabled
        );
    }

    #[test]
    fn protocol_is_eight() {
        assert_eq!(PROTOCOL_VERSION, 8);
    }

    /// Protocol 8: the session's destinations, every field written (none left out).
    #[test]
    fn destinations_on_the_wire() {
        assert_eq!(
            to_line(&Request::Destinations),
            b"{\"cmd\":\"destinations\"}\n"
        );
        assert_eq!(
            from_line::<Request>(b"{\"cmd\":\"destinations\"}").unwrap(),
            Request::Destinations
        );
        let reply = Response::Destinations {
            snapshot: DestinationsSnapshot {
                session: Some(3),
                started_at: Some("2026-12-02T08:00:00Z".parse().unwrap()),
                exit_ip: Some("203.0.113.9".into()),
                totals: vec![DestinationTotal {
                    site: "example.com".into(),
                    address: "192.0.2.10".into(),
                    path: "phone".into(),
                    uploaded: 1000,
                    downloaded: 3000,
                }],
            },
        };
        let line = String::from_utf8(to_line(&reply)).unwrap();
        assert_eq!(
            line,
            "{\"type\":\"destinations\",\"snapshot\":{\"session\":3,\"started_at\":\"2026-12-02T08:00:00Z\",\"exit_ip\":\"203.0.113.9\",\"totals\":[{\"site\":\"example.com\",\"address\":\"192.0.2.10\",\"path\":\"phone\",\"uploaded\":1000,\"downloaded\":3000}]}}\n"
        );
        assert_eq!(
            from_line::<Response>(line.trim_end().as_bytes()).unwrap(),
            reply
        );
        // No session: nothing, and every field still there.
        assert_eq!(
            String::from_utf8(to_line(&DestinationsSnapshot::default())).unwrap(),
            "{\"session\":null,\"started_at\":null,\"exit_ip\":null,\"totals\":[]}\n"
        );
    }

    #[test]
    fn endpoint_parses_and_prints() {
        #[cfg(windows)]
        {
            assert_eq!(Endpoint::parse(PIPE_NAME), Endpoint::Pipe(PIPE_NAME.into()));
            assert_eq!(Endpoint::system(), Endpoint::Pipe(PIPE_NAME.into()));
            assert_eq!(
                Endpoint::system().to_string(),
                r"\\.\pipe\cellglide-control"
            );
            // A bare name is a pipe in the local namespace.
            assert_eq!(Endpoint::parse("cellglide-control"), Endpoint::system());
        }
        #[cfg(unix)]
        {
            assert_eq!(
                Endpoint::parse(SOCKET_PATH),
                Endpoint::Unix(SOCKET_PATH.into())
            );
            assert_eq!(Endpoint::system().to_string(), SOCKET_PATH);
        }
        assert_eq!(
            Endpoint::system().to_string(),
            Endpoint::parse(&Endpoint::system().to_string()).to_string()
        );
    }

    #[test]
    fn windows_wire_names() {
        assert_eq!(
            to_line(&Response::Error {
                reason: Reason::NotAllowed
            }),
            b"{\"type\":\"error\",\"reason\":{\"code\":\"not_allowed\"}}\n"
        );
        assert_eq!(Reason::NotAllowed.key(), "reason.not_allowed");
        for (id, name) in [
            (CheckId::AppleService, "apple_service"),
            (CheckId::Wintun, "wintun"),
            (CheckId::Dns, "dns"),
            (CheckId::WirelessAccessPoint, "wireless_access_point"),
        ] {
            assert_eq!(serde_json::to_string(&id).unwrap(), format!("\"{name}\""));
        }
    }

    #[tokio::test]
    async fn reply_limit_is_larger_than_request_limit() {
        let big = format!("{}\n", "x".repeat(MAX_LINE + 10));
        let mut r = tokio::io::BufReader::new(big.as_bytes());
        assert_eq!(
            read_line_limited(&mut r, MAX_REPLY_LINE)
                .await
                .unwrap()
                .unwrap()
                .len(),
            MAX_LINE + 10
        );
    }

    #[tokio::test]
    async fn read_line_limits_length() {
        let mut ok = tokio::io::BufReader::new(&b"{\"cmd\":\"status\"}\nrest"[..]);
        assert_eq!(
            read_line(&mut ok).await.unwrap().unwrap(),
            b"{\"cmd\":\"status\"}"
        );
        let mut eof = tokio::io::BufReader::new(&b""[..]);
        assert!(read_line(&mut eof).await.unwrap().is_none());
        let long = vec![b'x'; MAX_LINE + 10];
        let mut too_long = tokio::io::BufReader::new(&long[..]);
        assert_eq!(
            read_line(&mut too_long).await.unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
}
