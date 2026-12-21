//! What the pages bind to: text already translated, colours only as a meaning. Every field is
//! snake_case, an `Option` is `null`, and there are no tuples or fixed-size arrays (named
//! structs and `Vec` instead), so C# can read them with plain records. `ui::` types are reused
//! as they are; where one of them is a tuple or a fixed array (`menu_layout`, `phone_options`,
//! `GROUPS`, `AutoConnectSwitch`), the view carries a named shape instead.
//!
//! Everything here is a pure function of its arguments: the time and the time zone come from
//! the caller.

mod apple;
mod chrome;
mod history;
mod leak;
mod overview;
mod speed;
mod wireless;

pub use apple::{AppleDevicesView, AppleWord, apple_devices, word as apple_word};
pub use chrome::{
    BadgesView, ChromeView, MenuItemView, MenuKind, SidebarGroupView, SidebarItemView, chrome,
};
pub use history::{
    CheckRowView, DetailItem, HistoryRowView, HistoryView, TickView, checks, history,
};
pub(crate) use leak::{LeakOutcome, leak};
pub use leak::{LeakResultView, LeakView, ResolverGroupView};
// The map's page is shared with the Linux app: it lives in cg-tools.
pub use cg_tools::map::{
    ExitRowView, GlobeData, GlobeExit, GlobePlace, MapPhase, MapView, PlaceRowView,
};
pub(crate) use cg_tools::map::{Located, MapState, map};
// So is the update reminder.
pub use cg_tools::update::{UpdateDialogView, UpdatePhase, UpdateView, update};
pub use overview::{
    BatteryView, HealthRowView, HeatView, OverviewView, PhoneCardView, SettingsView, overview,
};
pub use speed::{SpeedDialog, SpeedLegView, SpeedRecordView, SpeedView, StageView};
pub(crate) use speed::{SpeedLeg, SpeedPage, speed};
pub use wireless::{
    PairedPhoneView, WirelessInfoView, WirelessPhase, WirelessSettingsView, WirelessView,
    wireless_info, wireless_phase,
};
