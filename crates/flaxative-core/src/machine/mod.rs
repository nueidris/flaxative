//! [`Machine`]: what belongs to this computer rather than to one account (multi-instance spec
//! §5.2).
//!
//! [`App`](crate::App) reads it through `app.machine`, an `Arc` so that cloning a store for a
//! snapshot stays cheap. Only [`Client`](crate::Client) writes it (multi-instance plan, Task
//! 10): an account's reducers return [`MachineRequest`]s
//! ([`App::apply_account`](crate::App::apply_account)), machine events run [`reduce`] once
//! ([`scope`]), and [`App::machine_changed`](crate::App::machine_changed) tells the accounts.

pub mod reduce;
pub mod request;
pub mod scope;
pub mod settings;
pub mod voice;

use std::time::Duration;

use fluxer_proto::Timestamp;
use time::{OffsetDateTime, UtcOffset};

use crate::client::AccountKey;
use crate::event::{CoreEvent, UserAction};
use crate::games::GamesState;
use crate::machine::settings::MachineSettings;
use crate::notif_settings::Clock;
use crate::overlay::OverlayState;
use crate::settings::streamer::StreamerState;
use crate::shell::ShellState;
use crate::ui::{SIDEBAR_WIDTH_DEFAULT, SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};
use crate::update::UpdateState;

pub use reduce::{MachineOutput, apply_request, reduce};
pub use request::MachineRequest;
pub use scope::{Scope, effect_scope, scope};
pub use voice::MachineVoice;

/// The machine-wide part of the client state.
#[derive(Clone, Debug, PartialEq)]
pub struct Machine {
    /// The updater: its status, settings and modals (Text chat 71).
    pub update: UpdateState,
    /// The desktop shell: tray, window, instance, autostart, badge, shortcuts (Desktop shell
    /// plan, Task 6).
    pub shell: ShellState,
    /// The in-game voice overlay: the shortcut's hide, the back end's availability, the
    /// outputs (Overlay plan Task 3). Its settings are in
    /// [`LocalSettings::overlay`](crate::LocalSettings::overlay).
    pub overlay: OverlayState,
    /// Game activity: whether a detector is ready, the games running, those seen this
    /// session, the "Add a game" candidates (Game activity plan Task 5). Its settings are in
    /// [`LocalSettings::games`](crate::LocalSettings::games).
    pub games: GamesState,
    /// Streaming privacy: whether a capture program runs (Settings plan, Task 21). Its
    /// switches are [`LocalSettings::streamer`](crate::LocalSettings::streamer).
    pub streamer: StreamerState,
    /// The system's offset from UTC ([`Machine::utc_offset`]).
    pub(crate) utc_offset: UtcOffset,
    /// A DM call to join again after the updater's restart, once announced (#784).
    pub(crate) rejoin: crate::rejoin::Rejoin,
    /// The machine's half of the local settings ([`MachineSettings`]); `None` until the
    /// runtime has sent the startup load. The account's half is
    /// [`App::local`](crate::App::local).
    pub settings: Option<MachineSettings>,
    /// The window's state: the channel sidebar's width, the focus, the system's reduced
    /// motion ([`MachineUi`]).
    pub ui: MachineUi,
    /// The machine's half of voice: devices, settings, transmit, own mute and deafen
    /// ([`MachineVoice`]).
    pub voice: MachineVoice,
    /// Where the client reads the time (plan decision 8). The account's
    /// [`NotifSettings`](crate::notif_settings::NotifSettings) keeps its own copy.
    pub clock: Clock,
    /// The account on screen; `None` until the client has accounts (plan Task 9).
    pub front: Option<AccountKey>,
    /// The account being added, shown in place of the front one (plan decision 5); `None`
    /// while none is. The front account is not seen behind it (finding 7 of the branch
    /// review): its open channel is not read, and its badge is the client's.
    pub adding: Option<AccountKey>,
    /// What every account is called and how it is, in rail order; empty until the client
    /// has accounts (plan Task 9). The only thing the machine knows of the accounts.
    pub accounts: Vec<AccountBrief>,
    /// The time since the last keyboard or pointer input, as the runtime last measured it
    /// ([`CoreEvent::Idle`]). Every account's own presence reads it (spec §9): each one
    /// decides idle and AFK with its own AFK timeout.
    pub idle_for: Duration,
    /// What the window draws (theme, zoom, the message list's display), the appearance
    /// account's (plan decision 11, Task 23): the first in rail order. Views read it, never
    /// an account's own settings, so that another account coming to the front changes none
    /// of it (spec §6.5).
    pub appearance: AppearanceSource,
    /// Read aloud's machine-wide speaker (read aloud plan Task 12): what plays and waits, and
    /// the natural voice's state.
    pub read_aloud: crate::read_aloud::machine::ReadAloud,
}

/// Where the window's appearance comes from (plan decision 11): the appearance account and
/// what its settings resolve to on this machine.
///
/// The [`Client`](crate::Client) refreshes it after every event from the first account in
/// rail order. `account` is `None` while nothing resolved it: a store on its own, or a
/// client that lists no account (the first one being added); a view then reads the store it
/// draws ([`selectors::settings_pages::appearance`](crate::selectors::settings_pages::appearance)).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppearanceSource {
    /// The appearance account.
    pub account: Option<AccountKey>,
    /// What its synced settings and this machine's `[appearance]` table resolve to.
    pub values: crate::settings::appearance::Resolved,
}

/// The machine's part of the window state (spec §5.2): the rest of
/// [`UiState`](crate::UiState) is the account's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MachineUi {
    /// Width of the channel sidebar in logical pixels, always within
    /// [`SIDEBAR_WIDTH_MIN`](crate::ui::SIDEBAR_WIDTH_MIN)`..=`[`SIDEBAR_WIDTH_MAX`](crate::ui::SIDEBAR_WIDTH_MAX).
    pub sidebar_width: u16,
    /// The window has the keyboard focus.
    pub window_focused: bool,
    /// When the window last lost the keyboard focus, on the store's clock; `None` while it
    /// has it. The tray's click reads it (#1545): clicking the tray takes the focus from the
    /// window just before the click arrives on Windows and some Linux panels.
    pub focus_lost_at: Option<Timestamp>,
    /// The system's reduced-motion setting as the shell last read it
    /// ([`UserAction::SystemReducedMotion`](crate::UserAction::SystemReducedMotion)); `None`
    /// while nothing answers (#1228).
    pub system_reduced_motion: Option<bool>,
    /// Last ordinary tab route response; the shell consumes a changed sequence for its owner.
    /// This is window state only, never stored in machine settings.
    pub ordinary_tab_notice: Option<(AccountKey, u64, crate::desktop_tabs::OrdinaryRouteNotice)>,
}

/// As [`UiState`](crate::UiState) started before: the default width, focused, nothing read.
impl Default for MachineUi {
    fn default() -> Self {
        Self {
            sidebar_width: SIDEBAR_WIDTH_DEFAULT,
            window_focused: true,
            focus_lost_at: None,
            system_reduced_motion: None,
            ordinary_tab_notice: None,
        }
    }
}

impl MachineUi {
    /// Follows the sidebar's drag, the window's focus (and when it was lost, at `now`) and
    /// the system's reduced motion. Runs where [`UiState`](crate::UiState)'s reducer runs,
    /// right after it.
    pub(crate) fn reduce(&mut self, event: &CoreEvent, now: Timestamp) {
        let CoreEvent::User(action) = event else {
            return;
        };
        match action {
            UserAction::SidebarResized(width) => {
                self.sidebar_width = (*width).clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX);
            }
            UserAction::WindowFocus(focused) => {
                // Only the loss counts: a repeated "unfocused" does not move it.
                if *focused {
                    self.focus_lost_at = None;
                } else if self.window_focused {
                    self.focus_lost_at = Some(now);
                }
                self.window_focused = *focused;
            }
            UserAction::SystemReducedMotion(answer) => self.system_reduced_motion = *answer,
            _ => {}
        }
    }
}

/// One account as the machine knows it (spec §6): its key, its label and its health. The
/// quick switcher's "Switch to" rows and every label come from here (plan decision 12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountBrief {
    pub key: AccountKey,
    /// What the account is called where accounts are told apart.
    pub label: String,
    /// The longer name shown on hover, when the label is shortened.
    pub tooltip: Option<String>,
    pub health: AccountHealth,
    /// The account's rail group is collapsed (#1576; [`AccountRecord::collapsed`]).
    ///
    /// [`AccountRecord::collapsed`]: crate::machine::settings::AccountRecord::collapsed
    pub collapsed: bool,
}

/// How an account's connection stands (spec §6.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountHealth {
    Connecting,
    Online,
    Unreachable,
    Rejected,
}

/// Written out because [`UtcOffset`] has no `Default`; UTC, as `App::new` started before.
impl Default for Machine {
    fn default() -> Self {
        Self {
            update: UpdateState::default(),
            shell: ShellState::default(),
            overlay: OverlayState::default(),
            games: GamesState::default(),
            streamer: StreamerState::default(),
            utc_offset: UtcOffset::UTC,
            rejoin: crate::rejoin::Rejoin::default(),
            settings: None,
            ui: MachineUi::default(),
            voice: MachineVoice::default(),
            clock: Clock::default(),
            front: None,
            adding: None,
            accounts: Vec::new(),
            idle_for: Duration::ZERO,
            appearance: AppearanceSource::default(),
            read_aloud: crate::read_aloud::machine::ReadAloud::default(),
        }
    }
}

impl Machine {
    /// Whether `self` and `other` are the same for a store out of sight (not shown, not in
    /// voice): they differ at most in the shell's state (badge, tray, window, shortcuts, links
    /// waiting for a login), the updater's, and the microphone's level and noise suppression
    /// report. Such a store reads none of them between its events and
    /// [`App::machine_changed`](crate::App::machine_changed) answers none of them, so the
    /// [`Client`](crate::Client) need not hand it a machine that changed only there.
    pub(crate) fn same_out_of_sight(&self, other: &Machine) -> bool {
        // Written out, so that a new field is placed on one side or the other.
        let Machine {
            update: _,
            shell: _,
            overlay,
            games,
            streamer,
            utc_offset,
            rejoin,
            settings,
            ui,
            voice,
            clock,
            front,
            adding,
            accounts,
            idle_for,
            appearance,
            // Only the shown store reads it (the message menu, Accessibility).
            read_aloud: _,
        } = self;
        let MachineVoice {
            local,
            settings: voice_settings,
            devices,
            camera_devices,
            transmit,
            mic_test,
            input_level: _,
            denoise_status: _,
            owner,
            unmute_on_undeafen,
            recording_hold,
            voice_note_busy,
        } = voice;
        *overlay == other.overlay
            && *games == other.games
            && *streamer == other.streamer
            && *utc_offset == other.utc_offset
            && *rejoin == other.rejoin
            && *settings == other.settings
            && *ui == other.ui
            && *local == other.voice.local
            && *voice_settings == other.voice.settings
            && *devices == other.voice.devices
            && *camera_devices == other.voice.camera_devices
            && *transmit == other.voice.transmit
            && *mic_test == other.voice.mic_test
            && *owner == other.voice.owner
            && *unmute_on_undeafen == other.voice.unmute_on_undeafen
            && *recording_hold == other.voice.recording_hold
            && *voice_note_busy == other.voice.voice_note_busy
            && *clock == other.clock
            && *front == other.front
            && *adding == other.adding
            && *accounts == other.accounts
            && *idle_for == other.idle_for
            && *appearance == other.appearance
    }

    /// The system's offset from UTC now: every time and date the client shows is in it
    /// (#1001). The startup load reads it from the system
    /// ([`LocalSettings::utc_offset_minutes`](crate::LocalSettings::utc_offset_minutes)) and
    /// the runtime reports each change
    /// ([`CoreEvent::SystemUtcOffset`](crate::CoreEvent::SystemUtcOffset)); UTC until either,
    /// as in tests that set neither.
    #[must_use]
    pub fn utc_offset(&self) -> UtcOffset {
        self.utc_offset
    }

    /// `at` in the system's time zone ([`utc_offset`](Self::utc_offset)), for its calendar
    /// day and clock time; an instant the offset would push out of range stays in UTC
    /// (server data must never panic).
    #[must_use]
    pub fn local(&self, at: Timestamp) -> OffsetDateTime {
        let utc = at.as_offset_date_time();
        utc.checked_to_offset(self.utc_offset()).unwrap_or(utc)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{App, CoreConfig};

    #[test]
    fn app_starts_with_a_default_machine() {
        let app = App::new(CoreConfig::new(
            url::Url::parse("https://fluxer.example").expect("url"),
        ));
        let machine = &app.machine;
        let defaults = Machine::default();
        // `UpdateState` and `Rejoin` have no `PartialEq`; their `Debug` shows every field.
        assert_eq!(
            format!("{:?}", machine.update),
            format!("{:?}", defaults.update)
        );
        assert_eq!(machine.shell, defaults.shell);
        assert_eq!(machine.overlay, defaults.overlay);
        assert_eq!(machine.games, defaults.games);
        assert_eq!(machine.streamer, defaults.streamer);
        assert_eq!(machine.utc_offset, UtcOffset::UTC);
        assert_eq!(machine.utc_offset, defaults.utc_offset);
        assert_eq!(
            format!("{:?}", machine.rejoin),
            format!("{:?}", defaults.rejoin)
        );

        let clone = app.clone();
        assert!(Arc::ptr_eq(&app.machine, &clone.machine));
    }
}
