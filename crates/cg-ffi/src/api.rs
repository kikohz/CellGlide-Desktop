//! The messages between the DLL and the app, as JSON. Every message type the C# side reads is
//! here (or a `cg_ipc::describe::ui` type it refers to); fields are snake_case, an `Option` is
//! `null`, and nothing is a tuple or a fixed-size array.

use crate::views::{
    CheckRowView, ChromeView, HistoryView, LeakView, MapView, OverviewView, SpeedView, UpdateView,
    WirelessInfoView,
};
use cg_i18n::tr;
use cg_ipc::DiagRange;
use cg_ipc::describe;
use cg_tools::prefs::Prefs;
use serde::{Deserialize, Serialize};

#[cfg(any(test, feature = "testing"))]
mod samples;

#[doc(hidden)]
#[cfg(any(test, feature = "testing"))]
pub use samples::{command_samples, event_samples};

/// What the app asks for. `cg_send` answers each with a number; the result comes back as an
/// [`Event::Reply`] with that number.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// Keep sending [`Event::State`] (and [`Event::ServiceGone`] while the service is away).
    Subscribe,
    /// One request to the service, in the pipe's own JSON (see [`request_json`]).
    Request {
        #[serde(with = "request_json")]
        request: cg_ipc::Request,
    },
    /// Connect or disconnect, whichever the last snapshot calls for.
    Toggle,
    SpeedStart {
        include_wifi: bool,
        /// The user accepted the data warning for this test.
        confirmed: bool,
        /// Smaller amounts than the default test (development and acceptance only).
        caps: Option<SpeedCaps>,
    },
    SpeedCancel,
    SpeedHistoryClear,
    LeakStart,
    LeakCancel,
    /// The destination map page opened (or Try Again): sends [`Event::MapProgress`] now and every
    /// 2 seconds until `MapStop`. Downloads the IP location database first when there is none.
    MapStart,
    /// The map page closed: no more `MapProgress`, and its rates are forgotten.
    MapStop,
    /// Ask the service for the bundle, for the user to review.
    DiagnosticsPrepare {
        range: DiagRange,
        email: String,
        note: String,
    },
    /// Upload the reviewed bundle.
    DiagnosticsSend {
        json: String,
    },
    /// Save the bundle to `path`, or to the Downloads folder (never over a file there). An
    /// existing file at `path` is replaced only with `overwrite`, which the app sets once the
    /// user has confirmed replacing it.
    DiagnosticsSave {
        json: String,
        path: Option<String>,
        #[serde(default)]
        overwrite: bool,
    },
    /// `zh-CN`, `en`, …; empty for the system's language.
    SetLang {
        lang: String,
    },
    GetPrefs,
    /// The version, the Telegram channel and the third-party licenses, for the About page.
    GetAbout,
    SetPrefs {
        prefs: Prefs,
    },
    /// "Connect Wirelessly": opens the access point and waits for the iPhone (`ConnectWireless`).
    WirelessStart,
    /// Ends the wireless attempt or session and closes the access point (`CancelWireless`).
    WirelessCancel,
    /// The user's answer to the code (`ConfirmCode`). The app sends only `true`: a cancel ends
    /// the attempt (`WirelessCancel`).
    WirelessConfirm {
        matches: bool,
    },
    /// Removes a paired iPhone (`ForgetPhone`); a wireless session with it ends first.
    WirelessForget {
        peer_id: String,
    },
    /// Pairs a paired iPhone by code again (`RepairPhone`), replacing its pairing once saved.
    WirelessRepair {
        peer_id: String,
    },
    /// A new network name and password (`RegenerateAccessPoint`); refused while an attempt runs.
    WirelessRegenerate,
    /// The network name, the password and the steps for the steps card, and the paired iPhones
    /// ([`ReplyValue::Wireless`]). The only way the password reaches the app: asked for when the
    /// steps card is shown.
    WirelessInfo,
    /// Sends [`Event::Update`] with what is known now, then checks `pkg.cellglide.com` for a
    /// newer version about a minute later and every day after, while "Check for updates
    /// automatically" is on. Sent again, it only sends the event again.
    UpdateWatch,
    /// "Check for Updates": checks now, whatever the switch says. Sends [`Event::Update`]
    /// (checking, then the result) and replies [`ReplyValue::Update`] with the result.
    UpdateCheck,
    /// "Skip this version": the banner and the tray line stop showing `version` (remembered in
    /// `update.json`), then [`Event::Update`].
    UpdateSkip {
        version: String,
    },
}

/// Limits for a small speed test.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SpeedCaps {
    pub download_bytes: u64,
    pub upload_bytes: u64,
    pub seconds: u32,
}

/// What the DLL tells the app, in order, on its own thread.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// The result of command `id`.
    Reply {
        id: u64,
        result: ReplyResult,
    },
    /// Boxed only to keep `Event` small; the JSON is the view itself.
    State {
        view: Box<OverviewView>,
    },
    /// No state for now, and why; the last state no longer holds.
    ServiceGone {
        text: String,
        not_in_group: bool,
        /// The tray, its menu, the sidebar and its dots while there is no state.
        chrome: ChromeView,
    },
    PhonePlugged {
        serial: String,
    },
    SpeedProgress {
        view: SpeedView,
    },
    LeakProgress {
        view: LeakView,
    },
    /// The destination map, while its page is open (`MapStart`). Boxed only to keep `Event`
    /// small; the JSON is the view itself.
    MapProgress {
        view: Box<MapView>,
    },
    /// The preferences changed.
    Prefs {
        prefs: Prefs,
    },
    /// The update reminder changed: a check finished, a version was skipped, the switch or the
    /// language changed. Boxed only to keep `Event` small; the JSON is the view itself.
    Update {
        view: Box<UpdateView>,
    },
    /// Something inside the DLL panicked; the DLL carries on.
    Fault {
        message: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReplyResult {
    Ok {
        value: ReplyValue,
    },
    /// `message` is a sentence for the user, in the current language.
    Err {
        message: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReplyValue {
    Done,
    Checks {
        rows: Vec<CheckRowView>,
    },
    History {
        view: HistoryView,
    },
    /// `size_text` is the line under the preview ("123 KB in total"), as the Linux window's.
    Diagnostics {
        json: String,
        file_name: String,
        size_text: String,
    },
    /// The report code the server gave back.
    Sent {
        code: String,
    },
    Saved {
        path: String,
    },
    Prefs {
        prefs: Prefs,
    },
    /// `licenses` is the Rust list followed by the NuGet list, each without its generator's
    /// header line; `telegram_label` is the text the link shows.
    About {
        version: String,
        telegram_url: String,
        telegram_label: String,
        licenses: String,
    },
    /// The reply to [`Command::WirelessInfo`], with the access point's password.
    Wireless {
        view: WirelessInfoView,
    },
    /// The reply to `Request::Destinations`, as the service gave it. Memory only.
    Destinations {
        snapshot: cg_ipc::DestinationsSnapshot,
    },
    /// The reply to [`Command::UpdateCheck`]: what the check found. Boxed as in `Event::Update`.
    Update {
        view: Box<UpdateView>,
    },
}

impl ReplyValue {
    /// A prepared bundle, with the size line the Linux window shows under its preview.
    pub fn diagnostics(json: String, file_name: String) -> ReplyValue {
        let size_text = tr(
            "diag.preview_size",
            &[("size", &describe::amount(json.len() as i64))],
        );
        ReplyValue::Diagnostics {
            json,
            file_name,
            size_text,
        }
    }
}

impl ReplyResult {
    pub fn done() -> ReplyResult {
        ReplyResult::Ok {
            value: ReplyValue::Done,
        }
    }

    pub fn err(message: impl Into<String>) -> ReplyResult {
        ReplyResult::Err {
            message: message.into(),
        }
    }
}

/// `cg_ipc::Request` inside [`Command::Request`]: the pipe's JSON, except that a contact's
/// missing email or note is `null` rather than left out, as every `Option` the app sees.
///
/// `cg_ipc::Contact` itself keeps leaving them out: it is also the `contact` of the
/// diagnostics bundle, which mirrors the Mac's (Swift leaves out nil, and so does
/// `cg_diag::DiagnosticsBundle`), so changing it would change what the support server
/// receives from Linux and Windows. Reading needs nothing special: a `null` and a missing
/// field both become `None`.
mod request_json {
    use cg_ipc::{Contact, DiagRange, Request};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(request: &Request, serializer: S) -> Result<S::Ok, S::Error> {
        match request {
            Request::Diagnostics { range, contact } => Diagnostics {
                range: *range,
                contact: contact.as_ref().map(ContactFields::from),
            }
            .serialize(serializer),
            other => other.serialize(serializer),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Request, D::Error> {
        Request::deserialize(deserializer)
    }

    /// `Request::Diagnostics`, field for field.
    #[derive(Serialize)]
    #[serde(tag = "cmd", rename = "diagnostics")]
    struct Diagnostics<'a> {
        range: DiagRange,
        contact: Option<ContactFields<'a>>,
    }

    /// `Contact` with both fields always there.
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ContactFields<'a> {
        email: Option<&'a str>,
        note: Option<&'a str>,
    }

    impl<'a> From<&'a Contact> for ContactFields<'a> {
        fn from(contact: &'a Contact) -> Self {
            // Every field named, so a new one fails to compile here until it is carried over.
            let Contact { email, note } = contact;
            ContactFields {
                email: email.as_deref(),
                note: note.as_deref(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_ipc::{Contact, Request};
    use serde_json::{Value, json};

    fn en() -> std::sync::MutexGuard<'static, ()> {
        let guard = cg_i18n::lock_for_tests();
        cg_i18n::set(cg_i18n::Lang::En);
        guard
    }

    #[test]
    fn the_diagnostics_reply_says_its_size() {
        let _g = en();
        let ReplyValue::Diagnostics { size_text, .. } =
            ReplyValue::diagnostics("x".repeat(123_000), "f.json".into())
        else {
            panic!("expected Diagnostics");
        };
        assert_eq!(size_text, "123 KB in total");
    }

    fn diagnostics(email: Option<&str>, note: Option<&str>) -> Command {
        Command::Request {
            request: Request::Diagnostics {
                range: DiagRange::Week,
                contact: Some(Contact {
                    email: email.map(str::to_string),
                    note: note.map(str::to_string),
                }),
            },
        }
    }

    #[test]
    fn a_contact_without_a_note_says_null_and_reads_back() {
        let command = diagnostics(Some("a@b.co"), None);
        let text = serde_json::to_string(&command).unwrap();
        assert_eq!(
            text,
            r#"{"type":"request","request":{"cmd":"diagnostics","range":"week","contact":{"email":"a@b.co","note":null}}}"#
        );
        assert_eq!(serde_json::from_str::<Command>(&text).unwrap(), command);
        // The pipe to the service is unchanged: there the missing note stays left out.
        let Command::Request { request } = &command else {
            unreachable!()
        };
        assert_eq!(
            String::from_utf8(cg_ipc::to_line(request)).unwrap(),
            "{\"cmd\":\"diagnostics\",\"range\":\"week\",\"contact\":{\"email\":\"a@b.co\"}}\n"
        );
        // And what the app sends with the field left out still reads.
        let sparse = json!({"type":"request","request":{"cmd":"diagnostics","range":"week","contact":{"email":"a@b.co"}}});
        assert_eq!(serde_json::from_value::<Command>(sparse).unwrap(), command);
    }

    #[test]
    fn apart_from_nulls_the_request_is_the_pipes_json() {
        let requests = [
            diagnostics(Some("a@b.co"), Some("hi")),
            diagnostics(None, Some("hi")),
            Command::Request {
                request: Request::Diagnostics {
                    range: DiagRange::Day,
                    contact: None,
                },
            },
            Command::Request {
                request: Request::SetSettings {
                    auto_connect: None,
                    phone: None,
                    strict_dns: Some(true),
                    wireless: None,
                },
            },
            Command::Request {
                request: Request::History { day: None },
            },
        ];
        for command in requests {
            let Command::Request { request } = &command else {
                unreachable!()
            };
            let mut ours = serde_json::to_value(&command).unwrap()["request"].take();
            let pipe: Value = serde_json::from_slice(&cg_ipc::to_line(request)).unwrap();
            if let Some(contact) = ours.get_mut("contact").and_then(Value::as_object_mut) {
                contact.retain(|_, v| !v.is_null());
            }
            assert_eq!(ours, pipe);
        }
    }
}
