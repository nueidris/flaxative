//! Persistence as the store sees it: what is written to local storage ([`PersistOp`]), what
//! comes back ([`PersistResult`]), the machine-local settings ([`LocalSettings`]) and the
//! reducer that decides when to write.
//!
//! The store performs no I/O. The runtime loads everything once at startup and sends
//! [`PersistResult::Loaded`] as the first event; `flaxative-platform` does the reading and
//! writing.

use std::collections::BTreeMap;

use fluxer_proto::{GatewayEvent, Message, ReadyPayload, Snowflake};
use secrecy::{ExposeSecret, SecretString};
use time::UtcOffset;
use url::Url;
use uuid::Uuid;

use crate::chat::search::normalized_recent_searches;
use crate::chat::{Chat, LocalChatSettings, MediaVolume, PlaybackRates};
use crate::desktop_tabs::DesktopTabs;
use crate::effect::{Effect, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::games::GamesSettings;
use crate::machine::settings::{AccountLocal, AccountsStored, MachineSettings};
use crate::machine::{MachineUi, MachineVoice};
use crate::overlay::{OverlayAction, OverlaySettings};
use crate::session::Session;
use crate::settings::SettingsAction;
use crate::settings::local::{
    AccessibilityLocal, AppearanceLocal, ChatLocal, LocalChange, ReadAloudLocal, StreamerLocal,
    Tables,
};
use crate::shell::keybinds::Keybinds;
use crate::shell::settings::{StoredKeybinds, StoredNotificationSounds};
use crate::shell::{ShellAction, ShellSettingChange, ShellSettings};
use crate::ui::{SIDEBAR_WIDTH_DEFAULT, SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};
use crate::update::UpdateSettings;
use crate::voice::stream::StreamAudioPrefs;
use crate::voice::{
    EntranceListenerPrefs, LocalVoiceState, ParticipantVolumes, SoundboardPrefs, Voice,
    VoiceSettingChange, VoiceSettings,
};

/// A local-storage operation, carried by [`Effect::Persist`].
///
/// Its `Debug` never prints an account half's drafts or searches, which are user text: a
/// [`SaveAccountLocal`](Self::SaveAccountLocal) shows its table names and their sizes only.
#[derive(Clone)]
pub enum PersistOp {
    /// Store the session token in the OS keyring.
    SaveToken(SecretString),
    /// Remove the session token from the OS keyring. The cache belongs to the account that
    /// token was for, so the runtime empties it too.
    ClearToken,
    /// Write the machine's half of the settings (multi-instance plan, Task 5). Emitted on
    /// every change (a sidebar drag changes the width many times a second); the runtime may
    /// coalesce writes as long as the last one lands. The runtime keeps the last of each
    /// half and writes the file they make together ([`LocalSettings::join`]).
    SaveMachineSettings(Box<MachineSettings>),
    /// Write the account's half of the settings (multi-instance plan, Task 5), as
    /// [`SaveMachineSettings`](Self::SaveMachineSettings) does the machine's.
    SaveAccountLocal(Box<AccountLocal>),
    /// Add a fetched page of history to the message cache.
    CacheMessages {
        channel_id: Snowflake,
        messages: Vec<Message>,
    },
    /// Replace the cached `READY` snapshot, which the next start opens with.
    CacheReady(Box<ReadyPayload>),
    /// Generate a new status API token. The store has no randomness, so the runtime makes
    /// one and answers with [`PersistResult::StatusToken`]; the store then puts it into the
    /// settings and saves them.
    RegenerateStatusToken,
    /// Write the `[navigation]` table (the last channel per guild, the recent visits, the
    /// last place) and leave the rest of the file as it is. Emitted by
    /// [`AccountLocal::set_navigation`], which keeps the account half's own copy in step so
    /// a later [`SaveAccountLocal`](Self::SaveAccountLocal) writes the same table.
    Navigation(NavigationStored),
    /// Write the account list (`[[accounts]]`, `front` and `next_account_key` in
    /// `settings.toml`, multi-instance plan, Task 14): emitted by the client when a record
    /// changes. A machine effect: it carries no account's key.
    SaveAccounts(AccountsStored),
    /// File the account's token under its user id (`<[scheme://]host[:port]>#<user id>`, spec §10.1):
    /// emitted once, when the account's user id first becomes known. An account effect.
    RekeyToken { user_id: Snowflake },
}

impl std::fmt::Debug for PersistOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SaveToken(token) => f.debug_tuple("SaveToken").field(token).finish(),
            Self::ClearToken => f.write_str("ClearToken"),
            Self::SaveMachineSettings(settings) => f
                .debug_tuple("SaveMachineSettings")
                .field(settings)
                .finish(),
            // Drafts and recent searches are user text: their tables and sizes only.
            Self::SaveAccountLocal(local) => f
                .debug_struct("SaveAccountLocal")
                .field("instance_url", &local.instance_url.as_str())
                .field("drafts", &local.drafts.len())
                .field("recent_searches", &local.recent_searches.len())
                .field("trusted_domains", &local.trusted_domains.len())
                .field("forum_filters", &local.forum_filters.entries().len())
                .field("navigation", &local.navigation.recent_visits.len())
                .finish_non_exhaustive(),
            Self::CacheMessages {
                channel_id,
                messages,
            } => f
                .debug_struct("CacheMessages")
                .field("channel_id", channel_id)
                .field("messages", messages)
                .finish(),
            Self::CacheReady(ready) => f.debug_tuple("CacheReady").field(ready).finish(),
            Self::RegenerateStatusToken => f.write_str("RegenerateStatusToken"),
            Self::Navigation(navigation) => f.debug_tuple("Navigation").field(navigation).finish(),
            // The records name users: their keys only.
            Self::SaveAccounts(stored) => f
                .debug_struct("SaveAccounts")
                .field(
                    "accounts",
                    &stored
                        .accounts
                        .iter()
                        .map(|record| record.key.to_string())
                        .collect::<Vec<_>>(),
                )
                .field("front", &stored.front.map(|key| key.to_string()))
                .field("next_key", &stored.next_key)
                .finish(),
            // Logs never name an account by its user id.
            Self::RekeyToken { .. } => f.write_str("RekeyToken { .. }"),
        }
    }
}

/// Outcome of a local-storage operation, carried by
/// [`CoreEvent::Persisted`](crate::CoreEvent::Persisted).
#[derive(Clone, Debug)]
#[allow(
    clippy::large_enum_variant,
    reason = "`Loaded` is sent once, at startup; boxing it would touch every place that builds it"
)]
pub enum PersistResult {
    /// What local storage held at startup. The runtime sends this once, before any other
    /// event. With a `token`, the session checks it (`Discover`, then `Me`) and connects;
    /// until the live `READY` arrives, `cached_ready` fills the store, marked
    /// [`App::stale`](crate::App::stale).
    Loaded {
        token: Option<SecretString>,
        settings: LocalSettings,
        /// The `READY` of the last session, if the cache has one.
        cached_ready: Option<Box<ReadyPayload>>,
    },
    /// The operation was carried out.
    Ok,
    /// The answer to [`PersistOp::RegenerateStatusToken`]: the new status API token.
    StatusToken(SecretString),
}

/// Settings that belong to this machine, not to the account: `settings.toml` in the platform
/// config directory. `flaxative-platform` reads and writes the file and generates the two
/// random values; this crate only holds the data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalSettings {
    /// Base URL of the instance the client talks to.
    pub instance_url: Url,
    /// Sent as `X-Fluxer-Client-Installation-ID`; generated once per installation.
    pub installation_id: Uuid,
    /// Width of the channel sidebar in logical pixels.
    pub sidebar_width: u16,
    pub window: WindowSettings,
    /// The native desktop's open channel tabs and groups, shared across accounts.
    pub desktop_tabs: Box<DesktopTabs>,
    pub notifications_enabled: bool,
    pub status_api: StatusApiSettings,
    /// The user's mute and deafen switches (the `[voice]` section). A file from before
    /// voice has none: nothing is muted.
    pub voice: LocalVoiceState,
    /// How loud the user wants to hear each other user, and whom not at all (the
    /// `[voice.volumes]` table and `voice.local_mutes`). A file from before voice has
    /// neither: everyone is at 100 % and nobody is muted. Boxed so that the settings, which
    /// travel inside [`PersistOp`] and [`PersistResult`], stay small next to the other
    /// variants.
    pub participant_volumes: Box<ParticipantVolumes>,
    /// The voice settings (the `[voice.settings]` table). A file from before them has
    /// none, and one from another version may lack some: those are the defaults. Boxed for
    /// the same reason.
    pub voice_settings: Box<VoiceSettings>,
    /// The starred soundboard sounds and the users whose sounds the user does not want to
    /// hear (the `[voice.soundboard]` table). A file from before the soundboard has none.
    /// Boxed for the same reason.
    pub soundboard: Box<SoundboardPrefs>,
    /// The volume and mute of each screen-share stream, with the store time they are
    /// measured in (the `[voice.stream_audio]` table). A file from before screen share has
    /// none. Boxed for the same reason.
    pub stream_audio: Box<StreamAudioPrefs>,
    /// How loud other people's entrance sounds play, and whose not at all (the
    /// `[voice.entrance]` table). A file from before them has none: everyone at 100 %,
    /// nobody muted. Boxed for the same reason.
    pub entrance: Box<EntranceListenerPrefs>,
    /// The local chat settings, the unsent drafts and the recent searches (the `[chat]`
    /// section, Text chat 19 and 21). A file from before text chat has none: the defaults.
    /// Boxed for the same reason.
    pub chat: Box<LocalChatSettings>,
    /// The volume and mute of every video player (the `[media]` table, Text chat 66). A
    /// file from before video playback has none: full volume, not muted.
    pub media: MediaVolume,
    /// The playback rate of audio files and of voice messages (`audio_rate` and
    /// `voice_message_rate` in the `[media]` table, #575). A file without them: 1 and 1.
    pub media_rates: PlaybackRates,
    /// The update channel and "Install updates automatically when quitting" (the `[update]`
    /// table, Text chat 71/72). A file without it: the build's channel, automatic on. Two
    /// bytes, so not boxed: a box would make the settings too large inside [`PersistOp`].
    pub update: UpdateSettings,
    /// The last channel per guild and the recently visited channels (the `[navigation]`
    /// table, Daily use 7). A file from before it has none. Boxed like the others.
    pub navigation: Box<NavigationStored>,
    /// The voice channel to go back to after a restart the app performs itself (the
    /// updater's, #784, and `ShellCommand::Restart`, #1261), the `[rejoin_voice]` table:
    /// written just before that restart while the user is in voice, consumed by the next
    /// start. `None` almost always. Boxed like the others.
    pub rejoin_voice: Option<Box<VoiceRejoin>>,
    /// The system's offset from UTC in minutes, east positive, when the settings were
    /// loaded: the store's first [`App::utc_offset`](crate::App::utc_offset), in which every
    /// time and search date is shown and read (#315, #1001); `CoreEvent::SystemUtcOffset`
    /// keeps it current. `flaxative-platform` computes it at load; it is never saved.
    pub utc_offset_minutes: i16,
    /// The desktop shell's switches (the `[shell]` table, Desktop shell plan Task 6). A file
    /// from before them has none: the defaults. Boxed like the others.
    pub shell: Box<ShellSettings>,
    /// The bindings of the global and in-window shortcuts (the `[keybinds]` table, Desktop
    /// shell plan Task 7), as stored: `shell::keybinds` reads them into `app.machine.shell.keybinds`
    /// at the startup load and writes each edit back (#925), ids it does not know kept. A
    /// file from before them has none: every action has its defaults. Boxed like the others.
    pub keybinds: Box<StoredKeybinds>,
    /// The notification sound settings (the `[notifications.sounds]` table, Desktop shell
    /// plan Task 7): the only stored form, every name kept, known or not. `shell::notif_prefs`
    /// (Task 14) reads it as `NotificationPrefs::from_stored` and changes it through
    /// `NotificationPrefsAction::apply_to`. A file from before them has none: the defaults.
    /// Boxed like the others.
    pub notification_sounds: Box<StoredNotificationSounds>,
    /// The in-game overlay's settings (the `[overlay]` table, Overlay plan Task 3), read value
    /// by value. A file from before the overlay has none: the defaults. Boxed like the others.
    pub overlay: Box<OverlaySettings>,
    /// Game activity's settings (the `[games]` table, Game activity plan Task 5): the
    /// switches read value by value, the hidden and added games. A file from before game
    /// activity has none: the defaults, detection off. Boxed like the others.
    pub games: Box<GamesSettings>,
    /// This machine's zoom and how the theme is chosen (the `[appearance]` table, Settings
    /// plan Task 5, spec §5.4). A file from before it has none: the defaults. Boxed like the
    /// others; the tables below too.
    pub appearance: Box<AppearanceLocal>,
    /// The reduced-motion switches (the `[accessibility]` table, spec §5.4, §10.2).
    pub accessibility: Box<AccessibilityLocal>,
    /// The keys the `[chat]` table gains (spec §5.4): written into that table next to
    /// [`chat`](Self::chat)'s.
    pub chat_local: Box<ChatLocal>,
    /// Streaming privacy's switches (the `[streamer]` table, spec §5.4, §11).
    pub streamer: Box<StreamerLocal>,
    /// Read aloud's device settings (the `[read_aloud]` table, read aloud spec §5.3). A file
    /// from before read aloud has none: the defaults. Three bytes, so not boxed: it fits in
    /// this struct's padding and `PersistResult::Loaded` keeps its size.
    pub read_aloud: ReadAloudLocal,
    /// Until when registration is blocked on this machine (`age_block_until`, #1352): set
    /// for [`AGE_BLOCK`](crate::registration::AGE_BLOCK) when an instance refused a date of
    /// birth under its minimum age, as the original's `fluxer.age_block_until`
    /// (`AccountEntryStorage.ts`). `None` almost always.
    pub age_block_until: Option<fluxer_proto::Timestamp>,
}

impl LocalSettings {
    /// The defaults, around the two values that are random per installation.
    ///
    /// No instance is named ([`crate::NO_INSTANCE`], #1556): a fresh install has none.
    #[must_use]
    pub fn new(installation_id: Uuid, status_api_token: String) -> Self {
        Self {
            instance_url: crate::app::no_instance(),
            installation_id,
            sidebar_width: SIDEBAR_WIDTH_DEFAULT,
            window: WindowSettings::default(),
            desktop_tabs: Box::default(),
            notifications_enabled: true,
            status_api: StatusApiSettings {
                enabled: false,
                token: status_api_token,
            },
            voice: LocalVoiceState::default(),
            participant_volumes: Box::default(),
            voice_settings: Box::default(),
            soundboard: Box::default(),
            stream_audio: Box::default(),
            entrance: Box::default(),
            chat: Box::default(),
            media: MediaVolume::default(),
            media_rates: PlaybackRates::default(),
            update: UpdateSettings::default(),
            navigation: Box::default(),
            rejoin_voice: None,
            utc_offset_minutes: 0,
            shell: Box::default(),
            keybinds: Box::default(),
            notification_sounds: Box::default(),
            overlay: Box::default(),
            games: Box::default(),
            appearance: Box::default(),
            accessibility: Box::default(),
            chat_local: Box::default(),
            streamer: Box::default(),
            read_aloud: ReadAloudLocal::default(),
            age_block_until: None,
        }
    }

    /// [`utc_offset_minutes`](Self::utc_offset_minutes) as an offset; one no time zone has
    /// is UTC.
    #[must_use]
    pub fn utc_offset(&self) -> UtcOffset {
        UtcOffset::from_whole_seconds(i32::from(self.utc_offset_minutes) * 60)
            .unwrap_or(UtcOffset::UTC)
    }
}

/// Recent visits kept (`MAX_RECENTLY_VISITED_CHANNELS` of `SelectedChannel.ts`).
pub const MAX_RECENTLY_VISITED_CHANNELS: usize = 20;

/// One visit to a channel (`ChannelVisit` of `SelectedChannel.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelVisit {
    pub channel_id: Snowflake,
    /// `None`: a DM or a group (the original's `@me`).
    pub guild_id: Option<Snowflake>,
    /// When, in Unix milliseconds.
    pub ts: u64,
}

/// What the original persists of `SelectedChannel` (`selectedChannelIds`,
/// `recentlyVisitedChannels`): the `[navigation]` table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NavigationStored {
    /// The last channel per guild; `None` is the DM list (`@me`). The stored form of
    /// [`UiState::last_channel_per_guild`](crate::UiState::last_channel_per_guild).
    pub selected_channels: BTreeMap<Option<Snowflake>, Snowflake>,
    /// Newest first, at most [`MAX_RECENTLY_VISITED_CHANNELS`].
    pub recent_visits: Vec<ChannelVisit>,
    /// The place that was on screen, which the next start goes back to (the original's
    /// `Location.lastLocation`, #615). `None`: nothing stored (a fresh profile, or a file
    /// from before it), and the app starts on the home.
    pub last_location: Option<LastLocation>,
}

/// A place of the app: a guild and its channel, a DM, or the home (the original's channel
/// routes, `/channels/<guild or @me>[/<channel>]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LastLocation {
    /// `None`: the DM list (`@me`).
    pub guild_id: Option<Snowflake>,
    /// `None`: no channel open (the home in the DM list).
    pub channel_id: Option<Snowflake>,
}

/// Where the user was in voice when the app restarted itself (#784, #1261): what the next
/// start joins again, once, if it is soon enough and the same account
/// ([`REJOIN_EXPIRY`](crate::rejoin::REJOIN_EXPIRY)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceRejoin {
    /// The account that was in voice.
    pub user_id: Snowflake,
    /// `None`: the call of a DM or a group DM.
    pub guild_id: Option<Snowflake>,
    pub channel_id: Snowflake,
    /// The user's own switches at the restart.
    pub self_mute: bool,
    pub self_deaf: bool,
    /// When it was written, in Unix milliseconds.
    pub at_ms: u64,
    /// The account whose call it was (multi-instance spec §8, §10.1): only that account's
    /// first live `READY` joins it again. `None` in an intent written before there were
    /// several accounts: it reads as the first account in rail order.
    pub account: Option<crate::client::AccountKey>,
}

impl NavigationStored {
    /// The visits newest first (`sortedRecentVisits`), one per channel and guild (the
    /// newest), at most [`MAX_RECENTLY_VISITED_CHANNELS`] (`pruneRecentVisits`).
    #[must_use]
    pub fn normalized(mut self) -> Self {
        // Stable: visits with the same time keep their order.
        self.recent_visits
            .sort_by_key(|visit| std::cmp::Reverse(visit.ts));
        let mut kept: Vec<ChannelVisit> = Vec::with_capacity(self.recent_visits.len());
        for visit in self.recent_visits {
            if !kept.iter().any(|known| {
                known.channel_id == visit.channel_id && known.guild_id == visit.guild_id
            }) {
                kept.push(visit);
            }
        }
        kept.truncate(MAX_RECENTLY_VISITED_CHANNELS);
        self.recent_visits = kept;
        self
    }
}

/// Where the main window was when it was last closed. The default is the original's size,
/// 1280×800 (`DC/Constants.ts:41-42`), placed by the window manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSettings {
    /// Position of the top-left corner; `None` lets the window manager place the window.
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// Size of the content area in the monitor's logical pixels (physical / the monitor's
    /// factor), which the app's zoom does not change (#1214); the position too.
    pub w: u32,
    pub h: u32,
    pub maximized: bool,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            x: None,
            y: None,
            w: crate::shell::window::DEFAULT_WINDOW_WIDTH,
            h: crate::shell::window::DEFAULT_WINDOW_HEIGHT,
            maximized: false,
        }
    }
}

/// The local status API (`127.0.0.1:21863/status?token=`).
#[derive(Clone, PartialEq, Eq)]
pub struct StatusApiSettings {
    pub enabled: bool,
    /// The shared secret a caller must present. Not printed by `Debug`.
    pub token: String,
}

impl std::fmt::Debug for StatusApiSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusApiSettings")
            .field("enabled", &self.enabled)
            .field("token", &"[redacted]")
            .finish()
    }
}

/// Takes the loaded settings into the store. The session reducer has already seen the same
/// event and taken the instance and the token from it.
pub(crate) fn load(settings: &LocalSettings, ui: &mut MachineUi) -> LocalSettings {
    ui.sidebar_width = settings
        .sidebar_width
        .clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX);
    settings.clone().normalized()
}

impl LocalSettings {
    /// These settings as the store takes them at the startup load: every table brought
    /// into range. The runtime keeps the file it writes the same way, so a half the store
    /// saves is joined with the other half as the store holds it (multi-instance plan,
    /// Task 5).
    #[must_use]
    pub fn normalized(self) -> Self {
        let mut settings = self;
        settings.voice = settings.voice.normalized();
        *settings.participant_volumes =
            std::mem::take(&mut *settings.participant_volumes).normalized();
        *settings.voice_settings = std::mem::take(&mut *settings.voice_settings).normalized();
        *settings.soundboard = std::mem::take(&mut *settings.soundboard).normalized();
        *settings.stream_audio = std::mem::take(&mut *settings.stream_audio).normalized();
        settings.media = settings.media.normalized();
        settings.media_rates = settings.media_rates.normalized();
        *settings.entrance = std::mem::take(&mut *settings.entrance).normalized();
        settings.chat.recent_searches =
            normalized_recent_searches(std::mem::take(&mut settings.chat.recent_searches));
        *settings.navigation = std::mem::take(&mut *settings.navigation).normalized();
        settings.shell.normalize();
        settings.overlay.normalize();
        settings.games.normalize();
        settings.appearance.normalize();
        settings
    }
}

/// Emits the writes an event calls for. Runs after every other reducer, so it sees the
/// state the event produced. Each half of the settings is written when it changed, the
/// machine's first (multi-instance plan, Task 5).
///
/// Nothing is written before the startup load (`machine` and `local` are `None`): local
/// storage is about to be read, and writing first would lose what it holds. `logged_in` is false while
/// a stored token is still being checked: nothing of an account is cached before the
/// instance has confirmed it.
#[expect(
    clippy::too_many_arguments,
    reason = "the parts of the store whose state is written, borrowed"
)]
pub(crate) fn reduce(
    event: &CoreEvent,
    machine: &mut Option<MachineSettings>,
    local: &mut Option<AccountLocal>,
    session: &Session,
    machine_ui: &MachineUi,
    voice: &Voice,
    machine_voice: &MachineVoice,
    chat: &Chat,
    keybinds: &Keybinds,
    logged_in: bool,
    effects: &mut Effects<'_>,
) {
    let (Some(settings), Some(local)) = (machine, local) else {
        return;
    };
    // The stream volumes change with the user's actions and with the passing of store time
    // (their prune timer): whatever the event, a change is written.
    let stream_audio_changed = *local.stream_audio != voice.streams.audio_prefs;
    if stream_audio_changed {
        (*local.stream_audio).clone_from(&voice.streams.audio_prefs);
    }
    // The soundboard favourites change with the user's stars and with the account's synced
    // preferences (another device's list, taken on any snapshot): whatever the event, a
    // change is written, or a restart would bring back what the account dropped.
    let soundboard = voice.soundboard.prefs();
    let soundboard_changed = *local.soundboard != soundboard;
    if soundboard_changed {
        *local.soundboard = soundboard;
    }
    // The trusted domains of an earlier version (and hosts trusted before the first
    // `READY`) leave the file only once the account's list holds them (Daily use 22c).
    let trusted_changed = local.trusted_domains != chat.links.local;
    if trusted_changed {
        local.trusted_domains.clone_from(&chat.links.local);
    }
    // The forums' archived-post filters (#780) change with the user's choice and with a
    // forum's deletion: whatever the event, a change is written.
    let forum_filters_changed = local.forum_filters != chat.forums.filters;
    if forum_filters_changed {
        local.forum_filters.clone_from(&chat.forums.filters);
    }
    // Also on the events that cache something (a `READY` is one that changes the
    // favourites), so the save is decided after the match.
    let mut save_machine = false;
    let mut save_local =
        stream_audio_changed || soundboard_changed || trusted_changed || forum_filters_changed;
    match event {
        CoreEvent::Gateway(GatewayEvent::Ready(ready)) if logged_in => {
            effects.push(Effect::Persist(PersistOp::CacheReady(ready.clone())));
        }
        CoreEvent::Api(ApiResult::Messages {
            channel_id, items, ..
        }) if logged_in && !items.is_empty() => {
            effects.push(Effect::Persist(PersistOp::CacheMessages {
                channel_id: *channel_id,
                messages: items.clone(),
            }));
        }
        CoreEvent::User(action) => {
            let machine_before = settings.clone();
            let local_before = local.clone();
            match action {
                UserAction::SidebarResized(_) => settings.sidebar_width = machine_ui.sidebar_width,
                UserAction::SetInstance(_) => local.instance_url = session.instance.clone(),
                UserAction::SetNotificationsEnabled(enabled) => {
                    settings.notifications_enabled = *enabled;
                }
                UserAction::SetStatusApiEnabled(enabled) => settings.status_api.enabled = *enabled,
                UserAction::ToggleSelfMute | UserAction::ToggleSelfDeaf => {
                    settings.voice = machine_voice.local;
                }
                UserAction::SetUserVolume { .. } | UserAction::SetLocalMute { .. } => {
                    (*local.participant_volumes).clone_from(&voice.volumes);
                }
                UserAction::SetEntranceListenerMute { .. }
                | UserAction::SetEntranceListenerVolume { .. } => {
                    (*local.entrance).clone_from(&voice.entrance_listeners);
                }
                // The key setting is the first push-to-talk combo: both are written (#925).
                UserAction::SetVoiceSetting(VoiceSettingChange::PttKey(_)) => {
                    (*settings.voice_settings).clone_from(&machine_voice.settings);
                    crate::shell::keybinds::store(keybinds, &mut settings.keybinds);
                }
                // A recorded, cleared, global-switched or reset binding (#925): the
                // `[keybinds]` table follows the bindings, unknown ids kept.
                UserAction::Shell(ShellAction::Keybind(_)) => {
                    crate::shell::keybinds::store(keybinds, &mut settings.keybinds);
                }
                // Watching a stream alone also puts the call view back in focus (#935).
                UserAction::SetVoiceSetting(_)
                | UserAction::Camera(crate::voice::camera::CameraAction::SelectDevice(_))
                | UserAction::WatchStream(_)
                | UserAction::SetMuteStreamAudio(_)
                | UserAction::SetInputDevice(_)
                | UserAction::SetOutputDevice(_)
                | UserAction::SetStreamOutputDevice(_) => {
                    (*settings.voice_settings).clone_from(&machine_voice.settings);
                }
                // A synced setting leaves the local ones as they are.
                UserAction::SetChatSetting(_) => {
                    settings.chat.settings.clone_from(&chat.settings);
                }
                // The rate of one kind of player (#575).
                UserAction::CycleAttachmentRate { .. } => settings.media_rates = chat.media.rates,
                // Needs randomness, which the store does not have: the runtime generates
                // the token and answers with `PersistResult::StatusToken`.
                // The desktop shell's switches (Desktop shell plan, Task 6).
                UserAction::Shell(ShellAction::SetSetting(change)) => {
                    settings.shell.apply(*change);
                    // "Remember size & position" off deletes the stored state
                    // (`D/IpcHandlers.ts:396-398`; Task 9).
                    if *change == ShellSettingChange::RememberWindowState(false) {
                        settings.window = WindowSettings::default();
                    }
                }
                // The notification sounds (Desktop shell plan, Task 14): written into the
                // stored table, the name changed only (Task 7's carrier keeps the others).
                UserAction::Shell(ShellAction::NotificationPrefs(action)) => {
                    action.apply_to(&mut settings.notification_sounds);
                }
                // The overlay's settings (Overlay plan Task 3): written at once.
                UserAction::Overlay(OverlayAction::Set(change)) => {
                    settings.overlay.apply(change.clone());
                }
                // Game activity's settings (Game activity plan Task 5): written at once.
                UserAction::Games(action) => crate::games::store(&mut settings.games, action),
                // The user settings' local tables (Settings plan Task 5): written at once.
                UserAction::Settings(SettingsAction::Local(change)) => {
                    change.apply_to(Tables {
                        appearance: &mut settings.appearance,
                        accessibility: &mut settings.accessibility,
                        chat: &mut settings.chat_local,
                        streamer: &mut settings.streamer,
                        read_aloud: &mut settings.read_aloud,
                    });
                }
                // "Show member name styles" (member cosmetics plan Task 23): written at once.
                UserAction::SetShowMemberNameStyles(on) => {
                    LocalChange::ShowMemberNameStyles(*on).apply_to(Tables {
                        appearance: &mut settings.appearance,
                        accessibility: &mut settings.accessibility,
                        chat: &mut settings.chat_local,
                        streamer: &mut settings.streamer,
                        read_aloud: &mut settings.read_aloud,
                    });
                }
                // "Show community tags" (#1530): written at once.
                UserAction::SetShowCommunityTags(on) => {
                    LocalChange::ShowCommunityTags(*on).apply_to(Tables {
                        appearance: &mut settings.appearance,
                        accessibility: &mut settings.accessibility,
                        chat: &mut settings.chat_local,
                        streamer: &mut settings.streamer,
                        read_aloud: &mut settings.read_aloud,
                    });
                }
                UserAction::RegenerateStatusToken => {
                    effects.push(Effect::Persist(PersistOp::RegenerateStatusToken));
                }
                _ => {}
            }
            // "Don't show again" on the publish nudge (Text chat 38, 40).
            settings.chat.hide_crosspost_nudge = chat.announcements.hide_nudge;
            // A submitted search (#315).
            if local.recent_searches != chat.search.recent {
                local.recent_searches.clone_from(&chat.search.recent);
            }
            save_machine |= *settings != machine_before;
            save_local |= *local != local_before;
        }
        // An empty token would leave the status API open to anyone on the machine.
        CoreEvent::Persisted(PersistResult::StatusToken(token))
            if !token.expose_secret().is_empty() =>
        {
            token
                .expose_secret()
                .clone_into(&mut settings.status_api.token);
            save_machine = true;
        }
        _ => {}
    }
    if save_machine {
        effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
            settings.clone(),
        ))));
    }
    if save_local {
        effects.push(Effect::Persist(PersistOp::SaveAccountLocal(Box::new(
            local.clone(),
        ))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_settings_name_no_instance() {
        let settings = LocalSettings::new(Uuid::nil(), String::new());
        assert!(crate::is_no_instance(&settings.instance_url));
        assert_eq!(settings.sidebar_width, 320);
        assert!(settings.notifications_enabled);
        assert!(!settings.status_api.enabled);
    }
}
