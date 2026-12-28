//! The settings screen: the navigation on the left, the open tab's page on the right
//! (`fork:fluxer_app/src/features/app/components/dialogs/shared/SettingsModalLayout.module.css`).
//!
//! ```text
//! +-----------+--------------------------------------+
//! | nav       | title                            [x] |
//! | 252       +--------------------------------------+
//! | (groups   | section                              |
//! |  of tabs) | section                              |
//! +-----------+--------------------------------------+
//! ```
//!
//! The skeleton (tabs, groups, sections, who builds what) is
//! `flaxative_core::settings_tabs`, which mirrors the parity list in `docs/parity/`. A page is
//! its tab's sections, top to bottom: the ones built so far are real panels ([`account`],
//! [`appearance`], [`notifications`], [`desktop`], [`companion_apps`], [`voice_video`],
//! [`chat`], [`keybinds`], [`system_shortcuts`], [`profile`], [`game_activity`], [`themes`],
//! [`language`]), every
//! other one is a [`placeholder`] naming the sub-project that brings it. The Advanced tab
//! starts with the native client's own [`advanced`] Experimental section, which is not in
//! the parity list (the original has no such setting), then [`advanced_media`], the
//! screen-share settings the original keeps in its Advanced tab's Media category,
//! [`advanced_chat`], the chat settings of its Chat category, and the updater's section
//! ([`advanced::updates_view`]). Under the navigation, [`client_info`] says which build this
//! is; a click copies it.
//!
//! [`model`] computes what is shown from the store; [`view`] draws it; what the user does
//! comes out as a [`Message`], which [`update`] turns into `UserAction`s for the store or a
//! text for the clipboard. What the screen keeps itself, which dialog is open (the encoder
//! controls, a chat switch group), and the entrance sound section's scope, dialogs and file
//! on its way, is its [`State`] ([`apply_local`], [`update_with`], [`sync`], [`view_with`]).
//! The entrance sound section's file dialog, file read, outline and trim are [`Outcome`]s
//! the shell runs with its injected file services.
//!
//! While the profile form is dirty (`flaxative_core::selectors::profile_edit::bar`), the header
//! is the community settings' unsaved-changes bar (`entity_settings::bar`): its "Reset" and
//! "Save changes" are [`Message::ProfileReset`] and [`Message::ProfileSave`]; the tabs and
//! the close button send their actions as before, and the store's guard answers them.
//! While `selectors::profile_edit::username` is `Some`, [`username_modal`] is over the page
//! ([`Message::Username`]).

pub mod account;
pub mod advanced;
pub mod advanced_chat;
pub mod advanced_media;
pub mod appearance;
pub mod blocked_users;
pub mod chat;
pub mod client_info;
pub mod companion_apps;
pub mod desktop;
pub mod game_activity;
pub mod keybinds;
pub mod nav;
pub mod notifications;
pub mod placeholder;
pub mod profile;
pub mod system_shortcuts;
pub mod username_modal;
pub mod voice_video;
// Account → Sign-in details and Danger zone, their modals (Settings plan, Task 15).
pub mod danger_modals;
pub mod password_modal;
pub mod recovery_kit_modal;
// Settings plan Task 12.
pub mod language;
pub mod themes;
// The user's own CSS theme, in place of the original's theme studio (D8).
pub mod custom_theme;

// Settings plan Task 16: Account → Security, Devices, Authorized apps and their modals.
pub mod authorized_apps;
pub mod backup_codes_modal;
pub mod devices;
pub mod security;
pub mod totp_modal;

// Settings plan Task 18: Settings → Privacy and its data-request wizard.
pub mod data_request;
pub mod privacy;
// Settings plan Task 19: Settings → Accessibility.
pub mod accessibility;
// Settings plan Task 22: Appearance → Streaming privacy, and the gate of the account pages.
pub mod streamer;
// The settings search (#1252).
pub mod search;
pub mod search_keywords;
// Settings → Accounts (multi-instance plan Task 22).
pub mod accounts;

use std::fmt;

use flaxative_core::chat::settings::{ChatSettingChange, DisplaySettings};
use flaxative_core::profile_edit::ProfileAction;
use flaxative_core::selectors::profile_edit::ProfileBar;
use flaxative_core::selectors::{UpdateSettingsModel, update_settings};
use flaxative_core::settings_tabs::SettingsSection;
use flaxative_core::update::UpdateAction;
use flaxative_core::{App, ClientAction, ClientSnapshot, SettingsTab, UserAction};
use iced::widget::{Column, button, column, container, row, rule, scrollable, space, svg, text};
use iced::{Center, Fill, Padding};

pub use self::account::AccountModel;
pub use self::advanced::ExperimentalModel;
pub use self::advanced_chat::AdvancedChatModel;
pub use self::advanced_media::AdvancedMediaModel;
pub use self::companion_apps::CompanionAppsModel;
pub use self::nav::{NavGroup, NavItem};
pub use self::notifications::NotificationsModel;
pub use self::voice_video::screenshare::ScreenShareModel;
use crate::Element;
// The rows of the settings pages live in `widgets::form`, shared with the community and
// channel settings; the names the panels use stay.
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::form;
pub use crate::widgets::form::Choice;
pub(crate) use crate::widgets::form::{
    body_text, dropdown, labelled as labelled_value, section, switch_row as switch,
};
use crate::widgets::{key_press, modal, settings_shell};

/// `.desktopHeader { height: 3.75rem }`.
const HEADER_HEIGHT: f32 = 60.0;
/// The header's title: the body size, semibold.
const TITLE_SIZE: f32 = 16.0;
/// The close button and its glyph.
const CLOSE_BUTTON: f32 = 32.0;
const CLOSE_GLYPH: f32 = 20.0;
/// `--settings-edge-gutter` at the default window width.
pub(crate) const CONTENT_GUTTER: f32 = 32.0;
/// `.sectionDescription { font-size: 0.875rem; line-height: 1.35 }`, also the size of a
/// panel's own text (`widgets::form`'s).
pub(crate) const BODY_SIZE: f32 = form::BODY_SIZE;
pub(crate) const BODY_LINE_HEIGHT: f32 = form::BODY_LINE_HEIGHT;

/// What the user did on the settings screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A tab of the navigation was clicked.
    SelectTab(SettingsTab),
    /// Fold or unfold the selected tab's section links.
    ToggleSections(SettingsTab),
    /// Jump to a section of the tab currently on screen.
    JumpToSection(SettingsTab, &'static str),
    /// The close button was clicked (or Escape pressed).
    Close,
    /// "Log out" of the account panel.
    LogOut,
    /// The desktop notifications switch.
    NotificationsToggled(bool),
    /// The "Enable local status API" switch of the companion apps panel.
    StatusApiToggled(bool),
    /// "Copy" next to the status API's connection URL.
    CopyStatusUrl,
    /// "Regenerate" of the companion apps panel.
    RegenerateStatusToken,
    /// A control of Voice & video.
    Voice(voice_video::Message),
    /// Voice & video → "Entrance sound", or an answer for it.
    Entrance(voice_video::entrance::Message),
    /// Advanced → Experimental → "End-to-end encrypted voice".
    ExperimentalE2eeToggled(bool),
    /// Advanced → Experimental → native location-tab strip.
    LocationTabsToggled(bool),
    /// A control of Voice & video's video section.
    ScreenShare(voice_video::screenshare::Message),
    /// A control of Advanced → Media, or its encoder controls dialog.
    AdvancedMedia(advanced_media::Message),
    /// A control of Chat → Display or Input.
    Chat(ChatSettingChange),
    /// A control of Advanced → Chat, or of one of its dialogs.
    AdvancedChat(advanced_chat::Message),
    /// A control of Advanced → Updates.
    Update(UpdateAction),
    /// The client info footer was clicked: copy the build info.
    CopyClientInfo,
    /// Account → "Blocked users" (Daily use 33).
    BlockedUsers(blocked_users::Message),
    /// The confirm the store asks for over the settings (Unblock).
    Confirm(crate::screens::main::message_actions::confirm::Message),
    /// A switch of Desktop app → "Desktop window" (Desktop shell 38).
    Desktop(desktop::Message),
    /// "Let companion apps control your voice" of the companion apps panel (Desktop shell
    /// Task 40).
    StatusApiControlToggled(bool),
    /// A control of Keybinds → "Custom shortcuts", or its recorder (Desktop shell 36).
    Keybinds(keybinds::Message),
    /// Keybinds → "Search keybinds…" was typed in.
    KeybindSearch(keybinds::Query),
    /// A control of Notifications (Desktop shell 39), but the desktop notifications switch
    /// ([`Message::NotificationsToggled`]).
    Notifications(notifications::Message),
    /// The system picker answered for a local custom notification sound.
    CustomNotificationSoundPicked {
        sound: flaxative_core::shell::notif_prefs::NotificationSound,
        file: Option<crate::files::PickedFile>,
    },
    /// The bounded local custom sound file read returned.
    CustomNotificationSoundRead {
        sound: flaxative_core::shell::notif_prefs::NotificationSound,
        file_name: String,
        content_type: String,
        result: Result<flaxative_core::voice::SoundBytes, crate::files::FileError>,
    },
    /// A local custom sound save or delete finished.
    CustomNotificationSoundSaveFinished {
        sound: flaxative_core::shell::notif_prefs::NotificationSound,
        file_name: Option<String>,
        result: Result<(), crate::files::FileError>,
    },
    /// A control of Keybinds → "System-wide shortcuts" (Desktop shell 37).
    SystemShortcuts(system_shortcuts::Message),
    /// A control of Voice & video → Overlay (Overlay plan Task 11).
    Overlay(voice_video::overlay::Message),
    /// The unsaved-changes bar's "Reset" (Profile plan, Task 7).
    ProfileReset,
    /// The unsaved-changes bar's "Save changes" (Profile plan, Task 7).
    ProfileSave,
    /// A control of Settings → Profile, or an answer for it (Profile plan, Task 9).
    Profile(profile::Message),
    /// A control of the username modal (Profile plan, Task 10).
    Username(username_modal::Message),
    /// A control of Privacy & safety → "Game activity" (Game activity plan, Task 13).
    Games(game_activity::Message),
    /// A control of its "Add a game" dialog.
    AddGame(crate::screens::main::modals::add_game::Message),
    /// A control of Account → Security, Devices, Authorized apps or one of their modals
    /// (Settings plan Task 16).
    Security(security::Message),
    /// A control of Account → "Sign-in details", "Danger zone" or their modals (Settings
    /// plan, Task 15).
    Account(account::AccountMessage),
    /// A control of Settings → Themes (Settings plan, Task 12).
    Themes(themes::Message),
    /// A control of Themes → "Custom theme", or an answer for it: the shell's
    /// ([`crate::user_theme::UserTheme`]).
    CustomTheme(custom_theme::Message),
    /// A control of Settings → Appearance (Settings plan, Task 12).
    Appearance(appearance::Message),
    /// A control of Settings → Language (Settings plan, Task 12).
    Language(language::Message),
    /// A switch of the Advanced rows' sections (Settings plan, Task 20).
    AdvancedRows(advanced::RowMessage),
    /// A control of Settings → Privacy or one of its modals (Settings plan, Task 18).
    Privacy(privacy::Message),
    /// A control of Settings → Accessibility (Settings plan Task 19).
    Accessibility(accessibility::Message),
    /// A switch of Appearance → Streaming privacy, or the gate's button (Settings plan Task
    /// 22).
    Streamer(streamer::Message),
    /// The settings search: its field, its results (#1252).
    Search(search::Message),
    /// A button of Settings → Accounts (multi-instance plan Task 22).
    Accounts(accounts::Message),
}

/// The unsaved-changes bar of the community settings, reused as this screen's header while
/// the profile form is dirty: its "Reset" and "Save changes" are the profile's, its close the
/// screen's.
impl From<crate::screens::entity_settings::shell::Message> for Message {
    fn from(message: crate::screens::entity_settings::shell::Message) -> Self {
        use crate::screens::entity_settings::shell::Message as Bar;
        match message {
            Bar::Reset => Self::ProfileReset,
            Bar::Save => Self::ProfileSave,
            Bar::Close => Self::Close,
        }
    }
}

/// What the settings screen keeps itself rather than in the store.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The encoder controls dialog of Advanced → Media is open.
    pub encoder_controls: bool,
    /// The switch group dialog of Advanced → Chat that is open.
    pub chat_group: Option<advanced_chat::Group>,
    /// The dialog of an Advanced → Chat switch that asks first, open (Daily use 37c).
    pub chat_confirm: Option<advanced_chat::Confirm>,
    /// Voice & video → "Entrance sound": the chosen scope, its dialogs, the file on its way.
    pub entrance: voice_video::entrance::EntranceViewState,
    /// The client info footer was clicked: it says "Copied" until the tab changes.
    pub client_info_copied: bool,
    /// "Blocked users": its open more menu.
    pub blocked: blocked_users::State,
    /// Shift is held (the shell follows the window's modifiers): it skips the Unblock
    /// confirm.
    pub shift: bool,
    /// Notifications → Sounds lists every sound ("Show more sound effects").
    pub notification_sounds_expanded: bool,
    /// Confirmed device-local custom sounds, keyed by cue. Only display names are kept here.
    pub custom_notification_sounds: std::collections::BTreeMap<
        flaxative_core::shell::notif_prefs::NotificationSound,
        String,
    >,
    /// Cues with an in-flight picker, read, save, or delete operation.
    pub custom_notification_sounds_pending:
        std::collections::BTreeSet<flaxative_core::shell::notif_prefs::NotificationSound>,
    /// A generic local operation error; never contains a path or file contents.
    pub custom_notification_sound_error: Option<String>,
    /// Voice & video's camera: the list asked for since the page opened, the camera test
    /// (Camera plan, Task 15). Kept across tabs: leaving the page ends the test.
    pub camera: voice_video::camera::TestState,
    /// Settings → Profile: its crop step and the pictures of the picked files (Profile plan,
    /// Task 9). Kept across a tab click: the store refuses to leave a dirty form, and the
    /// page follows the store ([`sync`]).
    pub profile: profile::State,
    /// The username modal was open at the last snapshot: its field takes the focus when it
    /// opens (Profile plan, Task 10).
    pub username: username_modal::State,
    /// "Add a game": what is typed and picked (Game activity plan, Task 13). Whether it is
    /// open, and the candidates, are the store's.
    pub add_game: crate::screens::main::modals::add_game::Form,
    /// Account → Security, Devices, Authorized apps: what their fields hold while a modal is
    /// open, and the details open (Settings plan Task 16). `Debug` holds none of it.
    pub security: security::State,
    /// Account → "Sign-in details": "Reveal", and the password fields while the store's
    /// modal is open (Settings plan, Task 15). Its `Debug` is its name.
    pub account: account::State,
    /// Settings → Appearance: the zoom slider while it is dragged, the stops it wrote
    /// (Settings plan, Task 12).
    pub appearance: appearance::State,
    /// Settings → Privacy: the data-request wizard's date fields as typed (Settings plan,
    /// Task 18). Its `Debug` is its name.
    pub privacy: data_request::State,
    /// Settings → Accessibility: the saturation slider while it is dragged (Settings plan
    /// Task 19).
    pub accessibility: accessibility::State,
    /// The settings search: the query, what it found, the row it opens (#1252). A tab click
    /// or closing the settings empties it, as the original's `handleTabSelect`.
    pub search: search::State,
    /// The selected tab's collapsible navigation tree.
    pub tree: nav::SectionTree,
    /// Settings → Accounts: the account whose "Remove account" asks for a confirm.
    pub removing_account: Option<flaxative_core::AccountKey>,
    /// Keybinds → "Search keybinds…", kept while the tab is open.
    pub keybind_query: keybinds::Query,
    /// Themes → "Custom theme"; `None` where themes cannot be kept.
    pub custom_theme: Option<custom_theme::Model>,
}

impl State {
    /// The window shows another account (#1379): what the screen holds of the account that
    /// leaves goes, so none of it lands in the other account's settings: Profile's crop step
    /// and picked pictures, the "Sign-in details" and Security fields, "Add a game", the
    /// entrance sound's dialogs and the file on its way, Privacy's data-request fields, the
    /// blocked users' menu and Advanced → Chat's dialogs. A file read or a dialog answered
    /// later is for the account that asked ([`crate::message::UiMessage::ForAccount`]), so it
    /// finds nothing waiting here. What the leaving account's store is to hear: the entrance
    /// trimmer's preview stops.
    pub fn leave_account(&mut self) -> Vec<UserAction> {
        let stop = self
            .entrance
            .trimmer
            .as_ref()
            .is_some_and(crate::screens::main::soundboard::trimmer::State::is_playing)
            .then_some(UserAction::StopPreview);
        self.entrance = voice_video::entrance::EntranceViewState::default();
        self.custom_notification_sounds_pending.clear();
        self.profile = profile::State::default();
        self.username = username_modal::State::default();
        self.add_game = crate::screens::main::modals::add_game::Form::default();
        self.security = security::State::default();
        self.account = account::State::default();
        self.privacy = data_request::State::default();
        self.blocked = blocked_users::State::default();
        self.chat_group = None;
        self.chat_confirm = None;
        self.tree = nav::SectionTree::default();
        stop.into_iter().collect()
    }
}

/// Takes in what `message` changes of the screen's own [`State`]: the dialogs open and
/// close; leaving the tab or the settings closes them. Called for every message, before
/// [`update`].
pub fn apply_local(state: &mut State, message: &Message) {
    match message {
        Message::AdvancedMedia(advanced_media::Message::OpenEncoderControls) => {
            state.encoder_controls = true;
        }
        Message::AdvancedMedia(advanced_media::Message::CloseEncoderControls) => {
            state.encoder_controls = false;
        }
        Message::AdvancedChat(advanced_chat::Message::Open(group)) => {
            state.chat_group = Some(*group);
        }
        Message::AdvancedChat(advanced_chat::Message::Close) => state.chat_group = None,
        Message::AdvancedChat(advanced_chat::Message::Ask(confirm)) => {
            state.chat_confirm = Some(*confirm);
        }
        Message::AdvancedChat(
            advanced_chat::Message::Answer(..) | advanced_chat::Message::Dismiss,
        ) => state.chat_confirm = None,
        Message::CopyClientInfo => state.client_info_copied = true,
        Message::KeybindSearch(query) => state.keybind_query = query.clone(),
        Message::Accounts(message) => accounts::apply_local(&mut state.removing_account, message),
        Message::Notifications(notifications::Message::ToggleMoreSounds) => {
            state.notification_sounds_expanded = !state.notification_sounds_expanded;
        }
        // "Add a game" opens the dialog empty.
        Message::Games(game_activity::Message::AddGame) => {
            state.add_game = crate::screens::main::modals::add_game::Form::default();
        }
        Message::Appearance(message) => appearance::apply_local(&mut state.appearance, *message),
        Message::Accessibility(message) => {
            accessibility::apply_local(&mut state.accessibility, *message);
        }
        // Opening a row of the search's results leaves the tab as a click on it does (#1252).
        // The search is kept here: `update_with` empties it once it knows the tab changes
        // (unsaved profile edits keep the tab and the query), and its marks count on, so
        // that an old mark's end leaves a newer one.
        Message::SelectTab(_) | Message::Close | Message::Search(search::Message::Open(_)) => {
            *state = State {
                shift: state.shift,
                camera: state.camera.clone(),
                profile: std::mem::take(&mut state.profile),
                username: state.username,
                search: std::mem::take(&mut state.search),
                custom_theme: std::mem::take(&mut state.custom_theme),
                ..State::default()
            };
        }
        _ => {}
    }
}

/// Takes in a new snapshot of the store: what the screen has to tell it (opening Voice &
/// video asks for the entrance-sound library, once per opening). Called after every
/// snapshot, however the settings were opened.
pub fn sync(state: &mut State, app: &App) -> Vec<UserAction> {
    // The password fields are forgotten once the store's modal closes (Settings plan, Task
    // 15).
    account::forget_closed(&mut state.account, app);
    // Opening the page also lists the cameras; leaving it ends the camera test.
    // Opening Settings → Profile asks for the own profile, for its preview (Profile plan,
    // Task 9).
    // A closed security modal drops what its field held (Settings plan Task 16).
    security::sync(&mut state.security, app);
    // The wizard's typed dates go with it (Settings plan, Task 18).
    data_request::sync(&mut state.privacy, app);
    // What the search found follows the store; closing the settings empties it (#1252).
    search::sync(&mut state.search, app);
    state.tree.sync(app.ui.settings);
    // The confirm of "Remove account" lasts while the Accounts tab is open: closing the
    // settings, or another tab, gives it up (review of #1455, finding 3).
    if app.ui.settings != Some(flaxative_core::SettingsTab::Accounts) {
        state.removing_account = None;
    }
    if app.ui.settings != Some(SettingsTab::Keybinds) {
        state.keybind_query = keybinds::Query::default();
    }
    state
        .entrance
        .sync(app)
        .into_iter()
        .chain(state.camera.sync(app))
        .chain(profile::sync(&mut state.profile, app))
        // Appearance writes the stop it shows for an off-stop value (Settings plan, Task 12).
        .chain(appearance::sync(&mut state.appearance, app))
        .collect()
}

/// What a [`Message`] asks the shell to do.
#[derive(Clone)]
pub enum Outcome {
    /// Tell the store.
    Action(UserAction),
    /// Tell the store these, in order.
    Actions(Vec<UserAction>),
    /// Put this text on the clipboard.
    Copy(String),
    /// Put this secret (a recovery key, backup codes) on the clipboard, and clear it after
    /// [`crate::files::SECRET_CLEAR_AFTER`] if the clipboard still holds it (#1469).
    CopySecret(secrecy::SecretString),
    /// Show the open dialog for the entrance sound section, and answer with
    /// `PickRequest::answer` in [`Message::Entrance`].
    PickSoundFile(voice_video::entrance::PickRequest),
    /// Read the picked sound file, and answer with `FileRequest::answer`.
    ReadSoundFile(voice_video::entrance::FileRequest),
    /// Open the bounded audio picker for one notification cue.
    PickCustomNotificationSound(flaxative_core::shell::notif_prefs::NotificationSound),
    /// Read the selected custom sound, bounded to the official 2 MiB limit.
    ReadCustomNotificationSound {
        sound: flaxative_core::shell::notif_prefs::NotificationSound,
        file: crate::files::PickedFile,
    },
    /// Decode and persist a device-local custom sound.
    SaveCustomNotificationSound {
        sound: flaxative_core::shell::notif_prefs::NotificationSound,
        file_name: String,
        content_type: String,
        bytes: flaxative_core::voice::SoundBytes,
    },
    /// Remove one cue's device-local custom sound.
    DeleteCustomNotificationSound(flaxative_core::shell::notif_prefs::NotificationSound),
    /// Outline the sound for the entrance trimmer, and answer with `OutlineRequest::answer`
    /// in `entrance::Message::Trimmer`.
    OutlineSound(crate::screens::main::soundboard::trimmer::OutlineRequest),
    /// Trim the sound for the entrance trimmer, and answer with `TrimRequest::answer`.
    TrimSound(crate::screens::main::soundboard::trimmer::TrimRequest),
    /// Nothing: the message no longer applies to the state it was sent for.
    None,
    /// Settings → Profile: show the open dialog for this picture, name the file with
    /// `LocalFiles` and answer with `profile::Message::Picked` (Profile plan, Task 9).
    PickProfileImage(flaxative_core::profile_edit::ImageSlot),
    /// Read the picked file (at most `max` bytes), and answer with `profile::Message::Read`.
    ReadProfileImage(profile::ReadRequest),
    /// Name the cropped avatar's PNG with `LocalFiles::keep_pasted`, and answer with
    /// `profile::Message::Cropped`.
    KeepCroppedAvatar(std::sync::Arc<Vec<u8>>),
    /// Crop every frame of an animated pick on a thread, answering with
    /// `profile::Message::CropProgress` (#1096).
    CropAnimatedProfileImage {
        file_id: u64,
        job: crate::screens::main::dms::animated_crop::Job,
    },
    /// Name the cropped GIF with `LocalFiles::keep_downloaded`, and answer with
    /// `profile::Message::Cropped` (#1096).
    KeepCroppedGif {
        gif: std::sync::Arc<Vec<u8>>,
        name: String,
    },
    /// Download the GIF chosen as the avatar or banner, keep it with
    /// `LocalFiles::keep_downloaded`, and answer with `profile::Message::Read` or
    /// `profile::Message::GifFailed` (#1097).
    DownloadProfileGif(profile::GifDownload),
    /// Scroll the page to this row and mark it: `search::reveal` (#1252).
    Reveal(search::Target),
    /// Scroll the settings pane to an explicit section anchor.
    JumpToSection(&'static str),
    /// Send this message to the screen after this long (the search's mark ends, #1252).
    Later(std::time::Duration, Message),
    /// Tell the client this, about the accounts themselves (Settings → Accounts,
    /// multi-instance plan Task 22).
    Client(ClientAction),
    /// "Add an account": as the rail's button (multi-instance spec §6.3).
    AddAccount,
}

impl fmt::Debug for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Action(action) => f.debug_tuple("Action").field(action).finish(),
            Self::Actions(actions) => f.debug_tuple("Actions").field(actions).finish(),
            // What is copied here holds the status API token.
            Self::Copy(_) => f.write_str("Copy([redacted])"),
            Self::CopySecret(_) => f.write_str("CopySecret([redacted])"),
            Self::PickSoundFile(request) => f.debug_tuple("PickSoundFile").field(request).finish(),
            Self::ReadSoundFile(request) => f.debug_tuple("ReadSoundFile").field(request).finish(),
            Self::PickCustomNotificationSound(sound) => f
                .debug_tuple("PickCustomNotificationSound")
                .field(sound)
                .finish(),
            Self::ReadCustomNotificationSound { sound, file } => f
                .debug_struct("ReadCustomNotificationSound")
                .field("sound", sound)
                .field("size", &file.size)
                .field("content_type", &file.content_type)
                .finish_non_exhaustive(),
            Self::SaveCustomNotificationSound { sound, bytes, .. } => f
                .debug_struct("SaveCustomNotificationSound")
                .field("sound", sound)
                .field("size", &bytes.len())
                .finish_non_exhaustive(),
            Self::DeleteCustomNotificationSound(sound) => f
                .debug_tuple("DeleteCustomNotificationSound")
                .field(sound)
                .finish(),
            Self::OutlineSound(_) => f.write_str("OutlineSound(..)"),
            Self::TrimSound(request) => f
                .debug_struct("TrimSound")
                .field("range", &request.range)
                .field("mono", &request.mono)
                .finish_non_exhaustive(),
            Self::None => f.write_str("None"),
            Self::PickProfileImage(slot) => f.debug_tuple("PickProfileImage").field(slot).finish(),
            Self::ReadProfileImage(request) => {
                f.debug_tuple("ReadProfileImage").field(request).finish()
            }
            // The picture's bytes are never logged.
            Self::CropAnimatedProfileImage { file_id, job } => f
                .debug_struct("CropAnimatedProfileImage")
                .field("file_id", file_id)
                .field("job", job)
                .finish(),
            Self::DownloadProfileGif(request) => {
                f.debug_tuple("DownloadProfileGif").field(request).finish()
            }
            Self::KeepCroppedGif { gif, name } => {
                write!(f, "KeepCroppedGif(<{} bytes>, {name:?})", gif.len())
            }
            Self::KeepCroppedAvatar(png) => {
                write!(f, "KeepCroppedAvatar(<{} bytes>)", png.len())
            }
            Self::Reveal(target) => f.debug_tuple("Reveal").field(target).finish(),
            Self::JumpToSection(id) => f.debug_tuple("JumpToSection").field(id).finish(),
            Self::Later(after, message) => {
                f.debug_tuple("Later").field(after).field(message).finish()
            }
            Self::Client(action) => f.debug_tuple("Client").field(action).finish(),
            Self::AddAccount => f.write_str("AddAccount"),
        }
    }
}

/// Turns a message into what the shell has to do about it, with the screen's own `state`
/// (the entrance sound section's). Call [`apply_local`] first.
pub fn update_with(state: &mut State, message: Message, app: &App) -> Outcome {
    use voice_video::entrance;
    // A tab clicked empties the search, unless unsaved profile edits keep the tab
    // (`handleTabSelect`: `checkUnsavedChanges` returns before `setSearchQuery('')`).
    if matches!(message, Message::SelectTab(_))
        && flaxative_core::selectors::profile_edit::bar(app).is_none()
    {
        search::leave(&mut state.search);
    }
    let message = match message {
        Message::Notifications(notifications::Message::UploadCustomSound(sound)) => {
            if state.custom_notification_sounds_pending.contains(&sound) {
                return Outcome::None;
            }
            state.custom_notification_sounds_pending.insert(sound);
            state.custom_notification_sound_error = None;
            return Outcome::PickCustomNotificationSound(sound);
        }
        Message::Notifications(notifications::Message::DeleteCustomSound(sound)) => {
            if state.custom_notification_sounds_pending.contains(&sound)
                || !state.custom_notification_sounds.contains_key(&sound)
            {
                return Outcome::None;
            }
            state.custom_notification_sounds_pending.insert(sound);
            state.custom_notification_sound_error = None;
            return Outcome::DeleteCustomNotificationSound(sound);
        }
        Message::CustomNotificationSoundSaveFinished { sound, file_name, result } => {
            state.custom_notification_sounds_pending.remove(&sound);
            match result {
                Ok(()) => {
                    if let Some(file_name) = file_name {
                        state.custom_notification_sounds
                            .insert(sound, safe_custom_sound_file_name(&file_name));
                    } else {
                        state.custom_notification_sounds.remove(&sound);
                    }
                    state.custom_notification_sound_error = None;
                }
                Err(_) => {
                    state.custom_notification_sound_error = Some(if file_name.is_some() {
                        "Custom sound could not be saved. The previous sound was kept."
                    } else {
                        "Custom sound could not be removed. It is still available."
                    }.into());
                }
            }
            return Outcome::None;
        }
        Message::CustomNotificationSoundPicked { sound, file } => {
            return match file {
                Some(file) => Outcome::ReadCustomNotificationSound { sound, file },
                None => { state.custom_notification_sounds_pending.remove(&sound); Outcome::None }
            };
        }
        Message::CustomNotificationSoundRead {
            sound,
            file_name,
            content_type,
            result,
        } => {
            return match result {
                Ok(bytes) => Outcome::SaveCustomNotificationSound { sound, file_name, content_type, bytes },
                Err(_) => {
                    state.custom_notification_sounds_pending.remove(&sound);
                    state.custom_notification_sound_error = Some("Custom sound could not be read. The previous sound was kept.".into());
                    Outcome::None
                }
            };
        }
        other => other,
    };
    let message = match message {
        Message::ToggleSections(tab) if app.ui.settings == Some(tab) && !state.search.active() => {
            state.tree.toggle(tab);
            return Outcome::None;
        }
        Message::JumpToSection(tab, id)
            if app.ui.settings == Some(tab) && !state.search.active() =>
        {
            state.tree.select(tab, id);
            return Outcome::JumpToSection(id);
        }
        Message::Security(message) => return security::update(&mut state.security, message, app),
        Message::Search(message) => return search::update(&mut state.search, message, app),
        Message::Privacy(message) => return privacy::update(&mut state.privacy, message, app),
        Message::Profile(message) => {
            return match profile::update(&mut state.profile, message, app) {
                profile::Outcome::None => Outcome::None,
                profile::Outcome::Action(action) => Outcome::Action(action),
                profile::Outcome::Pick(slot) => Outcome::PickProfileImage(slot),
                profile::Outcome::Read(request) => Outcome::ReadProfileImage(request),
                profile::Outcome::Keep(png) => Outcome::KeepCroppedAvatar(png),
                profile::Outcome::CropAnimated { file_id, job } => {
                    Outcome::CropAnimatedProfileImage { file_id, job }
                }
                profile::Outcome::KeepGif { gif, name } => Outcome::KeepCroppedGif { gif, name },
                profile::Outcome::Actions(actions) => Outcome::Actions(actions),
                profile::Outcome::Download(request) => Outcome::DownloadProfileGif(request),
            };
        }
        Message::BlockedUsers(message) => {
            return blocked_users::update(&mut state.blocked, message, app, state.shift);
        }
        Message::Account(message) => {
            return account::update(&mut state.account, message, app);
        }
        // Settings → Appearance: the zoom slider's drag is the screen's (Settings plan, Task 12).
        Message::Appearance(message) if message != appearance::Message::OpenThemes => {
            return appearance::update(&mut state.appearance, message, app)
                .map_or(Outcome::None, Outcome::Action);
        }
        // Settings → Accessibility: the saturation slider's drag is the screen's (Settings
        // plan Task 19).
        Message::Accessibility(message) => {
            let mut actions = accessibility::update(&mut state.accessibility, message, app);
            return match actions.len() {
                0 => Outcome::None,
                1 => actions.pop().map_or(Outcome::None, Outcome::Action),
                _ => Outcome::Actions(actions),
            };
        }
        Message::AddGame(message) => {
            return crate::screens::main::modals::add_game::update(
                &mut state.add_game,
                message,
                app,
            )
            .map_or(Outcome::None, Outcome::Action);
        }
        Message::Confirm(message) => {
            let mut actions = crate::screens::main::message_actions::confirm::update(
                &mut crate::screens::main::message_actions::State::default(),
                message,
                app,
            );
            return match actions.len() {
                0 => Outcome::None,
                1 => actions.pop().map_or(Outcome::None, Outcome::Action),
                _ => Outcome::Actions(actions),
            };
        }
        // The camera test: the screen notes that it runs, so that leaving the page ends
        // it (Camera plan, Task 15).
        Message::ScreenShare(voice_video::screenshare::Message::Camera(
            voice_video::camera::Message::StartTest,
        )) => {
            let mut actions =
                voice_video::camera::update(voice_video::camera::Message::StartTest, app);
            if actions.is_empty() {
                return Outcome::None;
            }
            state.camera.started();
            return actions.pop().map_or(Outcome::None, Outcome::Action);
        }
        // Leaving the page closes the camera test with it.
        Message::Close | Message::SelectTab(_)
            if state.camera.testing()
                && app.voice.camera.preview_open()
                && !matches!(message, Message::SelectTab(SettingsTab::VoiceVideo)) =>
        {
            let close =
                UserAction::Camera(flaxative_core::voice::camera::CameraAction::ClosePreview);
            return match update(message, app) {
                Outcome::Action(action) => Outcome::Actions(vec![close, action]),
                Outcome::Actions(actions) => {
                    Outcome::Actions(std::iter::once(close).chain(actions).collect())
                }
                _ => Outcome::Action(close),
            };
        }
        other => other,
    };
    let Message::Entrance(message) = message else {
        return update(message, app);
    };
    match entrance::update(&mut state.entrance, message, app) {
        entrance::Outcome::None => Outcome::None,
        entrance::Outcome::Action(action) => Outcome::Action(action),
        entrance::Outcome::Pick(request) => Outcome::PickSoundFile(request),
        entrance::Outcome::Read(request) => Outcome::ReadSoundFile(request),
        entrance::Outcome::Outline(request) => Outcome::OutlineSound(request),
        entrance::Outcome::Trim(request) => Outcome::TrimSound(request),
    }
}

/// Keep only a short printable basename in the UI state; picker paths never reach Settings.
fn safe_custom_sound_file_name(input: &str) -> String {
    let name = input.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = name
        .chars()
        .filter(|ch| !ch.is_control())
        .take(96)
        .collect();
    if name.is_empty() { "Custom sound".into() } else { name }
}

/// Turns a message into what the shell has to do about it. `app` is the state the message
/// was sent for; it is only read. The entrance sound section's messages need the screen's
/// state: they go through [`update_with`] (here they do nothing).
#[must_use]
pub fn update(message: Message, app: &App) -> Outcome {
    let action = match message {
        // Leaving the page stops the shortcut recorder (Desktop shell 36) and closes "Add a
        // game" with its candidates (Game activity plan, Task 13).
        Message::SelectTab(tab) => {
            return with_recorder_stopped(app, UserAction::OpenSettings(Some(tab)));
        }
        Message::Close => return with_recorder_stopped(app, UserAction::CloseSettings),
        Message::ToggleSections(_) | Message::JumpToSection(..) => return Outcome::None,
        Message::LogOut => UserAction::Logout,
        Message::NotificationsToggled(enabled) => UserAction::SetNotificationsEnabled(enabled),
        Message::StatusApiToggled(enabled) => UserAction::SetStatusApiEnabled(enabled),
        Message::RegenerateStatusToken => UserAction::RegenerateStatusToken,
        Message::Voice(message) => return voice_video::update(message),
        Message::Entrance(_)
        | Message::CustomNotificationSoundPicked { .. }
        | Message::CustomNotificationSoundRead { .. }
        | Message::CustomNotificationSoundSaveFinished { .. } => return Outcome::None,
        Message::ExperimentalE2eeToggled(on) => {
            UserAction::SetVoiceSetting(advanced::e2ee_change(on))
        }
        Message::LocationTabsToggled(on) => {
            return Outcome::Client(ClientAction::DesktopTab(
                flaxative_core::desktop_tabs::DesktopTabAction::SetEnabled(on),
            ));
        }
        Message::CopyStatusUrl => {
            return companion_apps::model(app)
                .map_or(Outcome::None, |model| Outcome::Copy(model.url));
        }
        Message::ScreenShare(message) => {
            let mut actions = voice_video::screenshare::update(message, app);
            return match actions.len() {
                0 => Outcome::None,
                1 => actions.pop().map_or(Outcome::None, Outcome::Action),
                _ => Outcome::Actions(actions),
            };
        }
        Message::AdvancedMedia(message) => {
            return advanced_media::update(message, app).map_or(Outcome::None, Outcome::Action);
        }
        Message::Chat(change) => UserAction::SetChatSetting(change),
        Message::AdvancedChat(message) => {
            return advanced_chat::update(message).map_or(Outcome::None, Outcome::Action);
        }
        Message::Update(action) => {
            return advanced::update_action(action, app).map_or(Outcome::None, |action| {
                Outcome::Action(UserAction::Update(action))
            });
        }
        Message::CopyClientInfo => {
            return client_info::model(app).map_or(Outcome::None, Outcome::Copy);
        }
        Message::Desktop(message) => {
            return desktop::update(message, app).map_or(Outcome::None, Outcome::Action);
        }
        // They need the screen's state: `update_with`.
        Message::BlockedUsers(_) | Message::Confirm(_) | Message::Profile(_) => {
            return Outcome::None;
        }
        Message::StatusApiControlToggled(on) => {
            UserAction::Shell(flaxative_core::ShellAction::SetSetting(
                flaxative_core::shell::ShellSettingChange::StatusApiControl(on),
            ))
        }
        Message::Keybinds(message) => keybinds::update(message),
        Message::Notifications(message) => {
            return notifications::update(message, app).map_or(Outcome::None, Outcome::Action);
        }
        Message::SystemShortcuts(message) => return system_shortcuts::update(message),
        // The hint's link leaves the page: the recorder stops as with a tab.
        Message::Overlay(message) => {
            return match voice_video::overlay::update(message, app) {
                Some(action @ UserAction::OpenSettings(_)) => with_recorder_stopped(app, action),
                Some(action) => Outcome::Action(action),
                None => Outcome::None,
            };
        }
        Message::ProfileReset => UserAction::Profile(ProfileAction::Reset),
        Message::ProfileSave => UserAction::Profile(ProfileAction::Save),
        Message::Username(message) => {
            return username_modal::update(message, app).map_or(Outcome::None, Outcome::Action);
        }
        Message::Games(message) => {
            return game_activity::update(message, app).map_or(Outcome::None, Outcome::Action);
        }
        // It needs the screen's state: `update_with`.
        Message::AddGame(_) | Message::Account(_) => return Outcome::None,
        Message::Security(_) => return Outcome::None,
        // Settings plan, Task 12. The "Themes" link leaves the page as a tab does.
        Message::Themes(message) => {
            return themes::update(message, app).map_or(Outcome::None, Outcome::Action);
        }
        // The shell's own.
        Message::CustomTheme(_) => return Outcome::None,
        Message::Appearance(appearance::Message::OpenThemes) => {
            return with_recorder_stopped(app, UserAction::OpenSettings(Some(SettingsTab::Themes)));
        }
        Message::Appearance(message) => {
            return appearance::update(&mut appearance::State::default(), message, app)
                .map_or(Outcome::None, Outcome::Action);
        }
        Message::Language(message) => {
            return language::update(message, app).map_or(Outcome::None, Outcome::Action);
        }
        // Settings plan, Task 20.
        Message::AdvancedRows(advanced::RowMessage::ShowFavorites(_))
            if app.user_settings.queue.prefs().is_none() =>
        {
            return Outcome::None;
        }
        Message::AdvancedRows(message) => advanced::row_action(message),
        // Settings plan, Task 18 (the wizard's typed dates are `update_with`'s).
        Message::Privacy(message) => {
            return privacy::update(&mut data_request::State::default(), message, app);
        }
        // It needs the screen's state: `update_with` (Settings plan Task 19).
        Message::Accessibility(_) => return Outcome::None,
        // Settings plan Task 22. The gate's button leaves the page as a tab does.
        Message::Streamer(streamer::Message::OpenSettings) => {
            return with_recorder_stopped(app, streamer::update(streamer::Message::OpenSettings));
        }
        Message::Streamer(message) => streamer::update(message),
        // The search's state is the screen's (`update_with`).
        Message::Search(_) => return Outcome::None,
        // The screen keeps it (`apply_local`).
        Message::KeybindSearch(_) => return Outcome::None,
        // About the accounts themselves, for the client (multi-instance plan Task 22).
        Message::Accounts(message) => return accounts::update(message),
    };
    Outcome::Action(action)
}

/// `action`, after the shortcut recorder is stopped when it records and "Add a game" is
/// closed when it is open.
fn with_recorder_stopped(app: &App, action: UserAction) -> Outcome {
    let close_dialog = app
        .machine
        .games
        .add_dialog_open
        .then_some(UserAction::Games(
            flaxative_core::games::GamesAction::CloseAddDialog,
        ));
    // Leaving the page stops read aloud's sample (`AccessibilityTab.tsx:278-282`).
    let stop_sample = app
        .machine
        .read_aloud
        .sample_playing()
        .then_some(UserAction::ReadAloud(
            flaxative_core::read_aloud::machine::ReadAloudAction::LeftTtsPanel,
        ));
    let mut actions: Vec<UserAction> = keybinds::stop_recording(app)
        .into_iter()
        .chain(close_dialog)
        .chain(stop_sample)
        .collect();
    if actions.is_empty() {
        return Outcome::Action(action);
    }
    actions.push(action);
    Outcome::Actions(actions)
}

/// What the settings screen shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsModel {
    /// The navigation: every tab, group by group.
    pub nav: Vec<NavGroup>,
    /// The open tab.
    pub tab: SettingsTab,
    /// The page's title: the tab's name.
    pub title: &'static str,
    /// The page, top to bottom. Never empty.
    pub panels: Vec<Panel>,
    /// Anchors that correspond one-for-one with the page's actual visible panels.
    section_links: Vec<Option<nav::SectionLink>>,
    /// The account the settings are of, named over the navigation when there are several
    /// (multi-instance spec §6.5); `None` with one.
    pub header: Option<String>,
}

/// One block of a settings page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Panel {
    /// Account → "Sign-in details": the email (email instance), the password, the recovery
    /// kit (username instance), log out (Settings plan, Task 15).
    Account(AccountModel),
    /// A section of Appearance: the preview with "Theme", "App zoom level", "Messages",
    /// "Channel list" (Settings plan, Task 12).
    Appearance(appearance::AppearancePanel),
    /// Notifications → General, Mention preference or Sounds (Desktop shell 39), one panel
    /// each.
    Notifications(NotificationsModel),
    /// Desktop app → Companion apps: the local status API.
    CompanionApps(CompanionAppsModel),
    /// Voice & video → Audio: devices, volume, processing, mic test, soundboard.
    VoiceVideo(Box<voice_video::VoiceVideoModel>),
    /// Voice & video → Video: screen share quality, frame rate, bitrate.
    ScreenShare(Box<ScreenShareModel>),
    /// Advanced → Experimental: end-to-end encrypted voice.
    Experimental(ExperimentalModel),
    /// Advanced → Media: the screen share codec, opt-ins, preview behaviour, encoder.
    AdvancedMedia(Box<AdvancedMediaModel>),
    /// Advanced → Chat: the chat settings of the original's Advanced tab.
    AdvancedChat(Box<AdvancedChatModel>),
    /// Advanced → Updates: the version, the channel, the check, install on quit.
    Updates(UpdateSettingsModel),
    /// Chat → Display: media display, link previews, reactions, spoilers.
    ChatDisplay(DisplaySettings),
    /// Chat → Input: "Turn text smileys into emoji".
    ChatInput(bool),
    /// Account → "Blocked users", and the "Blocked users" tab.
    BlockedUsers(flaxative_core::social::BlockedUsersModel),
    /// Desktop app → "Desktop window": launch at login, start minimised, the window and tray
    /// switches (`flaxative_core::shell::autostart::desktop_model`).
    Desktop(Box<flaxative_core::shell::autostart::DesktopSettingsModel>),
    /// Keybinds → "Custom shortcuts": a row per action, the recorder (Desktop shell 36).
    Keybinds(Box<keybinds::KeybindsModel>),
    /// Keybinds → "Default shortcuts": the fixed table, read-only (Desktop shell 36).
    DefaultShortcuts(Box<keybinds::DefaultsModel>),
    /// Keybinds → "System-wide shortcuts", between the custom list and the defaults
    /// (`KeybindsTab.tsx`; Desktop shell 37), where something applies.
    SystemShortcuts(Box<flaxative_core::shell::system_shortcuts::SystemShortcutsPanel>),
    /// Voice & video → Overlay: the in-game voice overlay (Overlay plan Task 11).
    Overlay(Box<voice_video::overlay::OverlayModel>),
    /// Profile → "Profile customization": the "Profile type" selector, the form and its
    /// preview (Profile plan, Task 9; Community profiles 10).
    Profile(Box<profile::ProfilePanel>),
    /// Settings → Profile → "Badges" (#1095).
    ProfileBadges(Box<flaxative_core::selectors::profile_edit::BadgesSection>),
    /// Privacy & safety → "Game activity" (Game activity plan, Task 13).
    GameActivity(Box<game_activity::GameActivityModel>),
    /// Account → "Security" (Settings plan Task 16).
    Security(Box<security::SecurityModel>),
    /// Settings → Devices (Settings plan Task 16).
    Devices(Box<devices::DevicesModel>),
    /// Settings → Authorized apps (Settings plan Task 16).
    AuthorizedApps(Box<authorized_apps::AppsModel>),
    /// Account → "Danger zone": disable, delete (Settings plan, Task 15).
    DangerZone,
    /// Settings → Themes: the base theme and the sentence for the rest (Settings plan,
    /// Task 12).
    Themes(themes::ThemesModel),
    /// Language → "Time format" and "Date format" (Settings plan, Task 12).
    Language(Box<language::LanguageModel>),
    /// Advanced → Appearance or Developer: the Advanced rows (Settings plan, Task 20).
    AdvancedRows(advanced::RowsSection),
    /// A section of Settings → Privacy (Settings plan, Task 18).
    Privacy(Box<privacy::PrivacyPanel>),
    /// A section of Accessibility: Visual, Keyboard, Animation, Motion (Settings plan Task
    /// 19).
    Accessibility(accessibility::AccessibilityPanel),
    /// Appearance → "Streaming privacy" (Settings plan Task 22).
    StreamingPrivacy(streamer::StreamerModel),
    /// Account, Devices or Authorized apps while streaming privacy hides personal
    /// information: "Account and security details are hidden" (Settings plan Task 22).
    StreamerGate,
    /// Settings → Accounts: a row per account and "Add an account" (multi-instance plan
    /// Task 22).
    Accounts(Box<accounts::AccountsModel>),
    /// Not built yet: the section's heading (`None`: the rest of the tab) and the
    /// sub-project that brings it.
    Placeholder {
        section: Option<&'static str>,
        owner: u8,
    },
}

/// Computes what the settings screen shows: the open tab (the last one while the settings
/// are closed) and its page.
#[must_use]
pub fn model(app: &App) -> SettingsModel {
    let tab = app.ui.settings.unwrap_or(app.ui.last_settings_tab);
    let (panels, section_links) = panel_entries(tab, app).into_iter().unzip();
    SettingsModel {
        nav: nav::model_for(
            tab,
            app.session.premium_features,
            app.user_settings.developer_mode(),
        ),
        tab,
        title: tab.label(),
        panels,
        section_links,
        header: flaxative_core::selectors::accounts::settings_header(&app.machine),
    }
}

/// [`model`] for the store `app` of the client `client` (multi-instance plan Task 22): the
/// Accounts tab lists the client's accounts, and the header names the account in front when
/// the client lists several. Without a client, [`model`]: the store on its own.
#[must_use]
pub fn model_in(app: &App, client: Option<&ClientSnapshot>) -> SettingsModel {
    let mut model = model(app);
    let Some(client) = client else {
        return model;
    };
    model.header = flaxative_core::selectors::accounts::settings_header(&client.machine);
    for panel in &mut model.panels {
        if let Panel::Accounts(accounts) = panel {
            **accounts = accounts::model(client);
        }
    }
    model
}

/// The page of `tab`: one panel per section, then a placeholder for the settings outside
/// any section when every section is built (or there is none).
pub(crate) fn panels(tab: SettingsTab, app: &App) -> Vec<Panel> {
    panel_entries(tab, app)
        .into_iter()
        .map(|(panel, _)| panel)
        .collect()
}

/// Build navigation from the same panels the renderer uses, not a second list of tabs'
/// settings. Folded/unavailable controls do not get empty or misleading jump links.
fn panel_entries(tab: SettingsTab, app: &App) -> Vec<(Panel, Option<nav::SectionLink>)> {
    let entry = |panel, id, label| (panel, Some(nav::SectionLink { id, label }));
    // The account pages are the gate while streaming privacy hides personal information
    // (Settings plan Task 22; `AccountSecurityTab.tsx:27-35`).
    if streamer::gated(app, tab) {
        return vec![(Panel::StreamerGate, None)];
    }
    // The tab has no sections: its page is the list of accounts (multi-instance plan Task
    // 22); a store on its own is its one account ([`model_in`] lists the client's).
    if tab == SettingsTab::Accounts {
        return vec![(Panel::Accounts(Box::new(accounts::solo(app))), None)];
    }
    // The tab has no sections: its page is the list (Settings plan Task 16).
    if tab == SettingsTab::AuthorizedApps {
        return vec![(
            Panel::AuthorizedApps(Box::new(authorized_apps::model(app))),
            None,
        )];
    }
    let mut panels = Vec::new();
    if tab == SettingsTab::AdvancedSettings {
        panels.extend([
            entry(
                Panel::Experimental(advanced::model(app)),
                "experimental",
                "Experimental",
            ),
            entry(
                Panel::AdvancedRows(advanced::appearance_rows(app)),
                "advanced-appearance",
                "Appearance",
            ),
            entry(
                Panel::AdvancedRows(advanced::accessibility_rows(app)),
                "advanced-accessibility",
                "Accessibility",
            ),
            entry(
                Panel::AdvancedMedia(Box::new(advanced_media::model(app))),
                "media",
                "Media",
            ),
            entry(
                Panel::AdvancedChat(Box::new(advanced_chat::model(app))),
                "advanced-chat",
                "Chat",
            ),
            entry(
                Panel::AdvancedRows(advanced::developer_rows(app)),
                "developer",
                "Developer",
            ),
            entry(Panel::Updates(update_settings(app)), "updates", "Updates"),
        ]);
    }
    // The shell's "Desktop window" section comes before the tab's Companion apps section,
    // as in `DesktopSettingsTab.tsx`.
    if tab == SettingsTab::DesktopSettings {
        panels.push(entry(
            Panel::Desktop(Box::new(desktop::model(app))),
            "desktop-window",
            "Desktop window",
        ));
    }
    // The Themes tab is its base theme and the sentence in place of the rest (Settings spec
    // §6.3; Settings plan, Task 12).
    if tab == SettingsTab::Themes {
        return vec![(Panel::Themes(themes::model(app)), None)];
    }
    let mut all_built = true;
    for section in tab.sections() {
        if appearance::folded(tab, section.id)
            || privacy::hidden(tab, section.id)
            || accessibility::folded(tab, section.id)
            || profile::hidden(app, tab, section.id)
        {
            continue;
        }
        let (panel, link) = match built(tab, section, app) {
            Some(panel) => entry(panel, section.id, section.label),
            None => {
                all_built = false;
                (
                    Panel::Placeholder {
                        section: Some(section.label),
                        owner: section.owner,
                    },
                    None,
                )
            }
        };
        let custom = matches!(panel, Panel::Keybinds(_));
        panels.push((panel, link));
        // "System-wide shortcuts" follows the custom list (`KeybindsTab.tsx`).
        if custom && let Some(system) = system_shortcuts::model(app) {
            panels.push(entry(
                Panel::SystemShortcuts(Box::new(system)),
                "system-shortcuts",
                "System-wide shortcuts",
            ));
        }
    }
    // The Chat tab is its two sections: the original lists its other chat settings in the
    // Advanced tab only.
    // Devices is its one section (Settings plan Task 16). Account is whole once its
    // sign-in details, security section and danger zone are built (Tasks 15 and 16).
    // Accessibility is whole: its other sections are not shown (Settings plan Task 19).
    // Profile is whole with its badges (#1095): the Operator Pass sections are not on this
    // instance.
    // Blocked users is its list, with no extra section. Shortcuts has concrete
    // remaining controls, not an unspecified unsupported page.
    if all_built && tab == SettingsTab::Keybinds {
        panels.push((
            Panel::Placeholder {
                section: Some(keybinds::MISSING_CONTROLS),
                owner: tab.owner(),
            },
            None,
        ));
    }
    if all_built
        && tab != SettingsTab::BlockedUsers
        && tab != SettingsTab::Keybinds
        && tab != SettingsTab::MyProfile
        && tab != SettingsTab::ChatSettings
        && tab != SettingsTab::Devices
        && tab != SettingsTab::AccountSecurity
        && tab != SettingsTab::PrivacySafety
        && tab != SettingsTab::Accessibility
        && tab != SettingsTab::Appearance
    {
        panels.push((
            Panel::Placeholder {
                section: None,
                owner: tab.owner(),
            },
            None,
        ));
    }
    panels
}

/// The panel of a section that is built, when the store has what it shows.
fn built(tab: SettingsTab, section: &SettingsSection, app: &App) -> Option<Panel> {
    match (tab, section.id) {
        (SettingsTab::MyProfile, "profile-customization") => {
            Some(Panel::Profile(Box::new(profile::panel(app))))
        }
        (SettingsTab::MyProfile, "profile-badges") => Some(Panel::ProfileBadges(Box::new(
            flaxative_core::selectors::profile_edit::page(app).badges,
        ))),
        (SettingsTab::AccountSecurity, "account") => account::model(app).map(Panel::Account),
        (SettingsTab::AccountSecurity, "blocked_users")
        | (SettingsTab::BlockedUsers, "blocked-users") => {
            Some(Panel::BlockedUsers(blocked_users::model(app)))
        }
        // Settings plan Task 22.
        (SettingsTab::Appearance, "streamer-mode") => {
            streamer::model(app).map(Panel::StreamingPrivacy)
        }
        (SettingsTab::Appearance, id) => appearance::model(app, id).map(Panel::Appearance),
        (SettingsTab::Notifications, id) => notifications::NotificationsSection::from_id(id)
            .and_then(|section| notifications::model(app, section))
            .map(Panel::Notifications),
        (SettingsTab::DesktopSettings, "companion-apps") => {
            companion_apps::model(app).map(Panel::CompanionApps)
        }
        (SettingsTab::VoiceVideo, "audio") => {
            Some(Panel::VoiceVideo(Box::new(voice_video::model(app))))
        }
        (SettingsTab::VoiceVideo, "video") => Some(Panel::ScreenShare(Box::new(
            voice_video::screenshare::model(app),
        ))),
        (SettingsTab::VoiceVideo, "overlay") => {
            Some(Panel::Overlay(Box::new(voice_video::overlay::model(app))))
        }
        (SettingsTab::ChatSettings, "display") => {
            Some(Panel::ChatDisplay(chat::display_model(app)))
        }
        (SettingsTab::ChatSettings, "input") => Some(Panel::ChatInput(chat::input_model(app))),
        (SettingsTab::Keybinds, "custom-shortcuts") => {
            Some(Panel::Keybinds(Box::new(keybinds::model(app))))
        }
        (SettingsTab::Keybinds, "default-shortcuts") => Some(Panel::DefaultShortcuts(Box::new(
            keybinds::defaults_model(),
        ))),
        (SettingsTab::PrivacySafety, "game-activity") => {
            Some(Panel::GameActivity(Box::new(game_activity::model(app))))
        }
        // Settings plan Task 16.
        (SettingsTab::AccountSecurity, "security") => {
            security::model(app).map(|model| Panel::Security(Box::new(model)))
        }
        (SettingsTab::Devices, "signed-in-devices") => {
            Some(Panel::Devices(Box::new(devices::model(app))))
        }
        // "security" between the two is Settings plan Task 16's panel.
        (SettingsTab::AccountSecurity, "danger_zone") => {
            account::danger_zone(app).then_some(Panel::DangerZone)
        }
        (SettingsTab::Language, "time-format") => {
            Some(Panel::Language(Box::new(language::model(app))))
        }
        // Settings plan, Task 18: every section of Privacy but Game activity (above).
        (SettingsTab::PrivacySafety, id) => {
            privacy::model(app, id).map(|panel| Panel::Privacy(Box::new(panel)))
        }
        // Settings plan Task 19.
        (SettingsTab::Accessibility, id) => accessibility::model(app, id).map(Panel::Accessibility),
        _ => None,
    }
}

/// Draws the settings screen for the state in `app`, with no dialog open.
pub fn view<'a>(app: &App) -> Element<'a, Message> {
    view_with(app, &State::default())
}

/// Draws the settings screen for the state in `app` and the screen's own `state`: the
/// encoder controls dialog or a chat switch group over the page while it is open on the
/// Advanced tab.
pub fn view_with<'a>(app: &App, state: &State) -> Element<'a, Message> {
    view_with_images(app, state, None)
}

/// [`view_with`], with the loaded `images` (the guild icons of the entrance sound section);
/// the entrance section's delete confirmation or trimmer over the page while one is open.
pub fn view_with_images<'a>(
    app: &App,
    state: &State,
    images: Option<&crate::images::Images>,
) -> Element<'a, Message> {
    view_with_media(app, state, images, None)
}

/// [`view_with_images`], with the runtime's `frames`: while the camera preview is open
/// (Voice & video's camera test, Camera plan Task 15) the "Camera preview" modal is over
/// everything, its picture the camera's frames on the bus.
pub fn view_with_media<'a>(
    app: &App,
    state: &State,
    images: Option<&crate::images::Images>,
    frames: Option<&flaxative_video::FrameBus>,
) -> Element<'a, Message> {
    camera_over(app, screen_with(app, None, state, images, None), frames)
}

/// What the shell draws: [`view_with_media`] with the runtime's `media` (its images and
/// frames), held for the view's whole life, which Settings → Profile's preview card needs
/// (it is the profile popout's card, Profile plan Task 9). The other entry points draw that
/// page without its preview.
pub fn view_local<'a>(
    app: &'a App,
    state: &'a State,
    media: &'a crate::screens::main::media::State,
) -> Element<'a, Message> {
    view_client_local(app, None, state, media, None)
}

/// [`view_local`] for the store `app` of the client `client` ([`model_in`]: the Accounts
/// tab lists the client's accounts, the header names the one in front among several). What
/// the window draws (multi-instance plan Task 22). `fonts`, the name fonts loaded this run,
/// draw Settings → Profile's "Name style" card (member cosmetics plan Task 30).
pub fn view_client_local<'a>(
    app: &'a App,
    client: Option<&ClientSnapshot>,
    state: &'a State,
    media: &'a crate::screens::main::media::State,
    fonts: Option<&'a crate::cosmetic_fonts::LoadedFonts>,
) -> Element<'a, Message> {
    let profile = ProfileView {
        app,
        state: &state.profile,
        media,
        fonts,
    };
    let screen = screen_with(app, client, state, Some(&media.images), Some(profile));
    // Settings → Profile's "Choose a GIF" (#1097).
    let screen = profile::gif_over(screen, app, &state.profile, media, Message::Profile);
    camera_over(app, screen, Some(&media.frames))
}

/// What Settings → Profile's preview is drawn with.
#[derive(Clone, Copy)]
struct ProfileView<'a> {
    app: &'a App,
    state: &'a profile::State,
    media: &'a crate::screens::main::media::State,
    /// The name fonts loaded this run, for the "Name style" card (member cosmetics).
    fonts: Option<&'a crate::cosmetic_fonts::LoadedFonts>,
}

/// `screen` with the camera test over it while it is open.
fn camera_over<'a>(
    app: &App,
    screen: Element<'a, Message>,
    frames: Option<&flaxative_video::FrameBus>,
) -> Element<'a, Message> {
    // The username modal over the page and its dialogs (Profile plan, Task 10).
    let screen = username_modal::over(screen, app, Message::Username);
    // Camera 14's "Camera preview" modal, without "Turn on camera" (#991).
    match crate::screens::main::camera_preview::model(app, false) {
        Some(test) => {
            crate::screens::main::camera_preview::over(screen, &test, frames, |message| {
                Message::ScreenShare(voice_video::screenshare::Message::Camera(
                    voice_video::camera::from_preview(message),
                ))
            })
        }
        None => screen,
    }
}

/// The screen with the dialogs of its own state over it.
fn screen_with<'a>(
    app: &App,
    client: Option<&ClientSnapshot>,
    state: &State,
    images: Option<&crate::images::Images>,
    profile_view: Option<ProfileView<'a>>,
) -> Element<'a, Message> {
    let model = model_in(app, client);
    let entrance = model
        .panels
        .iter()
        .any(|panel| matches!(panel, Panel::VoiceVideo(_)))
        .then(|| voice_video::entrance::model(app, &state.entrance));
    let footer =
        client_info::model(app).map(|line| client_info::view(&line, state.client_info_copied));
    // While a query is typed, the navigation lists the tabs it finds (#1252).
    let room = settings_shell::Room::default();
    let groups = if state.search.active() {
        search::filter_nav(&model.nav, &state.search)
    } else {
        model.nav.clone()
    };
    let nav = nav::settings_view(&groups, &model, state, app, images, footer);
    let page = page(
        &model,
        app,
        state,
        entrance.as_ref(),
        images,
        profile_view,
        &room,
    );
    let card = settings_shell::dialog(&room, nav, page);
    let screen = modal::settings_layer(card, Message::Close);
    // The blocked user's more menu, then the store's confirm (Unblock) over the page.
    let screen = blocked_users::menu_over(screen, &state.blocked, Message::BlockedUsers);
    // Settings → Profile's crop step or refused-image alert (Profile plan, Task 9).
    let screen = profile::over(screen, app, &state.profile, Message::Profile);
    // The modals of Account → Security, Devices and Authorized apps (Settings plan Task 16),
    // and the Account page's password, recovery kit and danger modals (Settings plan, Task
    // 15); none of them over the gate (Settings plan Task 22).
    let gate = streamer::gated(app, model.tab);
    let screen = if gate {
        screen
    } else {
        security::over(screen, app, &state.security, Message::Security)
    };
    let screen = if gate {
        screen
    } else {
        account::over(screen, app, &state.account)
    };
    // Settings → Accounts' confirm of "Remove account".
    let removing = model.panels.iter().find_map(|panel| match panel {
        Panel::Accounts(accounts) => accounts::confirm_for(accounts, state.removing_account),
        _ => None,
    });
    let screen = accounts::over(screen, removing.as_ref(), Message::Accounts);
    // Settings → Privacy's wizard, question and confirmation (Settings plan, Task 18).
    let screen = privacy::over(screen, app, &state.privacy, Message::Privacy);
    // "Add a game" of Privacy & safety → Game activity (Game activity plan, Task 13).
    let screen = match crate::screens::main::modals::add_game::model(app, &state.add_game) {
        Some(dialog) => {
            crate::screens::main::modals::add_game::over(screen, &dialog, Message::AddGame)
        }
        None => screen,
    };
    if let Some(confirm) = crate::screens::main::message_actions::confirm::model(
        app,
        &crate::screens::main::message_actions::State::default(),
    ) {
        return crate::screens::main::message_actions::confirm::over(
            screen,
            &confirm,
            None,
            Message::Confirm,
        );
    }
    if let Some(entrance) = &entrance
        && (entrance.confirm.is_some() || entrance.trimmer.is_some())
    {
        return voice_video::entrance::dialog_over(screen, entrance, Message::Entrance);
    }
    let media = model.panels.iter().find_map(|panel| match panel {
        Panel::AdvancedMedia(media) if state.encoder_controls => Some(media),
        _ => None,
    });
    if let Some(media) = media {
        return advanced_media::encoder_controls_over(screen, &media.encoder);
    }
    if let Some(confirm) = state.chat_confirm {
        return advanced_chat::confirm_over(screen, confirm);
    }
    let chat = model
        .panels
        .iter()
        .find_map(|panel| match (panel, state.chat_group) {
            (Panel::AdvancedChat(chat), Some(group)) => Some((chat, group)),
            _ => None,
        });
    match chat {
        Some((chat, group)) => advanced_chat::group_over(screen, chat, group),
        None => screen,
    }
}

/// The right-hand side: the header (the unsaved-changes bar while the profile form is
/// dirty), then the open tab's panels in a scroller.
fn page<'a>(
    model: &SettingsModel,
    app: &App,
    state: &State,
    entrance: Option<&voice_video::entrance::EntranceSectionModel>,
    images: Option<&crate::images::Images>,
    profile_view: Option<ProfileView<'a>>,
    room: &settings_shell::Room,
) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let mut sections = Column::new();
    for (index, panel) in model.panels.iter().enumerate() {
        if index > 0 {
            // `.section { border-top: 0.0625rem solid var(--settings-border-color) }`
            sections = sections.push(border());
        }
        let panel = match panel {
            Panel::Account(account) => account::view(account, &state.account),
            Panel::Appearance(panel) => appearance::view(
                panel,
                app,
                &state.appearance,
                profile_view.map(|view| view.media),
            )
            .map(Message::Appearance),
            Panel::Notifications(notifications) => {
                notifications::view_with_custom(
                    notifications,
                    state.notification_sounds_expanded,
                    &state.custom_notification_sounds,
                    &state.custom_notification_sounds_pending,
                    state.custom_notification_sound_error.as_deref(),
                )
            }
            Panel::CompanionApps(companion) => companion_apps::view(companion),
            // The entrance section's model is computed with the panel (`view_with_images`).
            Panel::VoiceVideo(voice) => entrance.map_or_else(
                || space().into(),
                |entrance| voice_video::view(voice, entrance, images),
            ),
            Panel::ScreenShare(screenshare) => {
                voice_video::screenshare::view(screenshare).map(Message::ScreenShare)
            }
            Panel::Experimental(experimental) => advanced::view(experimental),
            Panel::AdvancedMedia(media) => advanced_media::view(media).map(Message::AdvancedMedia),
            Panel::AdvancedChat(chat) => advanced_chat::view(chat).map(Message::AdvancedChat),
            Panel::Updates(updates) => advanced::updates_view(updates),
            Panel::AdvancedRows(rows) => advanced::rows_view(*rows),
            Panel::ChatDisplay(display) => chat::view_display(display),
            Panel::ChatInput(convert) => chat::view_input(*convert),
            Panel::BlockedUsers(blocked) => {
                blocked_users::view(blocked, images).map(Message::BlockedUsers)
            }
            Panel::Desktop(desktop) => desktop::view(desktop).map(Message::Desktop),
            // The search is over the custom list, and filters the defaults too
            // (`KeybindsTab.tsx`).
            Panel::Keybinds(custom) => column![
                keybinds::search_field(&state.keybind_query, Message::KeybindSearch),
                keybinds::view(&custom.matching(&state.keybind_query)).map(Message::Keybinds),
            ]
            .spacing(spacing.s4)
            .into(),
            Panel::DefaultShortcuts(defaults) => {
                keybinds::defaults_view(&defaults.matching(&state.keybind_query))
            }
            Panel::SystemShortcuts(system) => {
                system_shortcuts::view(system).map(Message::SystemShortcuts)
            }
            Panel::Overlay(overlay) => voice_video::overlay::view(overlay).map(Message::Overlay),
            // With the store held for the view's life, the page and its preview; else the
            // page alone.
            Panel::Profile(panel) => match profile_view {
                Some(view) => profile::view(view.app, view.state, view.media, view.fonts),
                None => profile::view_form(panel),
            }
            .map(Message::Profile),
            Panel::ProfileBadges(section) => {
                profile::badges_view(section, profile_view.map(|view| view.media))
                    .map(Message::Profile)
            }
            Panel::GameActivity(games) => game_activity::view(games).map(Message::Games),
            Panel::Security(model) => security::view(model).map(Message::Security),
            Panel::Devices(model) => devices::view(model)
                .map(|message| Message::Security(security::Message::Devices(message))),
            Panel::AuthorizedApps(model) => authorized_apps::view(model)
                .map(|message| Message::Security(security::Message::Apps(message))),
            Panel::DangerZone => account::danger_zone_view(),
            Panel::Themes(themes) => match &state.custom_theme {
                None => themes::view(themes, app).map(Message::Themes),
                Some(custom) => column![
                    container(custom_theme::view(custom).map(Message::CustomTheme))
                        .id(nav::section_id(nav::CUSTOM_CSS.id))
                        .width(Fill),
                    container(themes::base_view(themes, app).map(Message::Themes))
                        .id(nav::section_id(nav::BASE_THEME.id))
                        .width(Fill),
                ]
                .spacing(spacing.s6)
                .into(),
            },
            Panel::Language(language) => language::view(language).map(Message::Language),
            Panel::Privacy(panel) => privacy::view(panel).map(Message::Privacy),
            Panel::Accessibility(panel) => {
                accessibility::view(panel, &state.accessibility).map(Message::Accessibility)
            }
            Panel::StreamingPrivacy(model) => streamer::view(model).map(Message::Streamer),
            Panel::StreamerGate => streamer::gate_view().map(Message::Streamer),
            Panel::Accounts(accounts) => {
                accounts::view(accounts, profile_view.map(|view| view.media)).map(Message::Accounts)
            }
            Panel::Placeholder { section, owner } => placeholder::view(model.tab, *section, *owner),
        };
        // `.section { padding-top: var(--spacing-6); padding-bottom: var(--spacing-6) }`
        let section = container(panel).width(Fill).padding(Padding {
            // The scroll column provides the first spacer. The canonical first section has
            // no additional top padding, unlike sections below a divider.
            top: if index == 0 { 0.0 } else { spacing.s6 },
            bottom: spacing.s6,
            ..Padding::ZERO
        });
        let section = match model.section_links[index] {
            Some(link) => section.id(nav::section_id(link.id)),
            None => section,
        };
        sections = sections.push(section);
    }
    // While a query is typed, the page is what it finds (#1252).
    let sections: Element<'a, Message> = if state.search.active() {
        search::results(&state.search)
    } else {
        sections.into()
    };
    let content = settings_shell::column(room, sections);
    let title = if state.search.active() {
        header(search::SEARCH_RESULTS, None)
    } else {
        header(model.title, nav::account_parent(model.tab))
    };
    let header = crate::screens::entity_settings::bar::header_in(
        title,
        flaxative_core::selectors::profile_edit::bar(app).map(unsaved_bar),
        crate::screens::main::media::reduced_motion(app),
        Some(room),
    );
    // The row opened from the search's results, marked a moment (#1252).
    let mark = state
        .search
        .mark
        .filter(|mark| mark.tab == model.tab && !state.search.active());
    let content = search::mark_over(content, mark);
    let scroller = iced::widget::keyed::Column::new()
        .push(
            (model.tab, state.search.active()),
            scrollable(content)
                .id(search::PAGE_ID)
                .width(Fill)
                .height(Fill),
        )
        .width(Fill)
        .height(Fill);
    column![header, border(), scroller]
        .width(Fill)
        .height(Fill)
        .into()
}

/// `.desktopHeader`: the tab's name on the left, the close button on the right.
fn header<'a>(title: &'static str, parent: Option<SettingsTab>) -> Element<'a, Message> {
    let close = button(
        container(
            svg(icons::svg(IconName::X))
                .width(CLOSE_GLYPH)
                .height(CLOSE_GLYPH)
                .style(palette::svg::icon),
        )
        .center(Fill),
    )
    .width(CLOSE_BUTTON)
    .height(CLOSE_BUTTON)
    .padding(0)
    .on_press(Message::Close)
    .style(palette::button::ghost);
    let close = key_press::key_press(
        close,
        Message::Close,
        key_press::id("settings-close"),
        6.0,
        true,
    );
    let title = text(title).size(TITLE_SIZE).font(FONT_SANS_SEMIBOLD);
    let label: Element<'_, Message> = if let Some(parent) = parent {
        let back = Message::SelectTab(parent);
        let link = button(
            text(parent.label())
                .size(TITLE_SIZE)
                .font(FONT_SANS_SEMIBOLD),
        )
        .padding([4, 6])
        .on_press(back.clone())
        .style(palette::button::ghost);
        row![
            key_press::key_press(link, back, key_press::id("settings-parent"), 6.0, true),
            svg(icons::svg(IconName::CaretRight))
                .width(16)
                .height(16)
                .style(palette::svg::icon_muted),
            title.width(Fill),
        ]
        .spacing(6)
        .width(Fill)
        .align_y(Center)
        .into()
    } else {
        title.width(Fill).into()
    };
    container(row![label, close].align_y(Center).spacing(8))
    .height(HEADER_HEIGHT - 1.0)
    .center_y(HEADER_HEIGHT - 1.0)
    // `.desktopHeader { padding: 0 1rem }`
    .padding(Padding {
        left: 16.0,
        right: 16.0,
        ..Padding::ZERO
    })
    .into()
}

/// The unsaved-changes bar of the community settings in the header's place (spec §8 "The
/// settings screen"): "You have unsaved changes.", "Reset", "Save changes" spinning while the
/// save is out, the save's error under the text, the red flash on a new count.
fn unsaved_bar(bar: ProfileBar) -> crate::screens::entity_settings::bar::BarModel {
    use crate::screens::entity_settings::bar::BarModel;
    use crate::screens::entity_settings::guild::{RESET, SAVE_CHANGES, UNSAVED_CHANGES};
    BarModel {
        text: UNSAVED_CHANGES.to_owned(),
        reset_label: RESET.to_owned(),
        save_label: SAVE_CHANGES.to_owned(),
        saving: bar.saving,
        error: bar.error,
        flash: bar.flash,
    }
}

/// A 1 px line in `--settings-border-color` (`--background-modifier-accent`).
pub(crate) fn border<'a, M: 'a>() -> Element<'a, M> {
    rule::horizontal(1)
        .style(|theme: &Theme| rule::Style {
            color: theme.colors().background_modifier_accent,
            ..palette::rule::default(theme)
        })
        .into()
}
