//! Fluxer application state and reducers; headless and deterministic
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.
//!
//! The whole client state is one [`App`]. Everything that happens — a gateway dispatch, a
//! REST answer, a click — is a [`CoreEvent`] fed to [`App::apply`], which changes the state
//! and returns the [`Effect`]s the runtime has to execute. Nothing in this crate performs
//! I/O, reads a clock or spawns a task.

pub mod admin;
pub mod app;
pub mod branding;

/// The product name shown to people (not an application identifier).
pub const APP_DISPLAY_NAME: &str = branding::name(cfg!(feature = "preview"));
pub mod browser_signin;
pub mod channel_create;
pub mod channels;
pub mod chat;
pub mod client;
pub mod cosmetics;
pub mod desktop_tabs;
pub mod effect;
pub mod error;
pub mod event;
pub mod games;
pub mod guild_tags;
pub mod guilds;
pub mod identify;
pub mod ids;
pub mod invites;
pub mod keynav;
pub mod machine;
pub mod media_urls;
pub mod member_list;
pub mod menus;
pub mod messages;
pub mod notif_settings;
pub mod notifications;
pub mod overlay;
pub mod persist;
pub mod presence;
pub mod profile_edit;
pub mod profiles;
pub mod read_aloud;
pub mod read_state;
pub mod record_debug;
pub mod recovery;
pub mod registration;
pub mod rejoin;
pub mod report;
pub mod selectors;
pub mod session;
pub mod settings;
pub mod settings_tabs;
// The settings search (#1252).
pub mod settings_search;
pub mod shell;
pub mod social;
mod start_place;
pub mod status_page;
pub mod switcher;
pub mod template_import;
pub mod theme_css;
pub mod time;
pub mod typing;
pub mod ui;
pub mod unread_counts;
pub mod update;
pub mod users;
pub mod voice;

pub use admin::{Admin, AdminAction};
pub use app::{AccountOutput, App, CoreConfig, NO_INSTANCE, is_no_instance, no_instance};
pub use channels::Channels;
pub use chat::Chat;
pub use client::{
    Account, AccountKey, Client, ClientAction, ClientEvent, ClientLoad, ClientSnapshot, ClientView,
    LoadedAccount,
};
pub use effect::{
    ApiRequest, Effect, FLAGS_NOT_AVAILABLE, MediaUrls, Notification, NotificationScope,
    PERSONAL_NOT_AVAILABLE,
    PersistOp, SWITCHES_NOT_AVAILABLE, TAGS_NOT_AVAILABLE, WindowCommand, strip_flag_fields,
    strip_personal_fields, strip_switch_fields, strip_tag_fields,
};
pub use error::{AuthError, CoreError};
pub use event::{
    AddGuildAction, AddGuildStep, ApiResult, ChannelCreateAction, CoreEvent, CustomStatusDraft,
    Dir, FriendAction, FriendSurface, FriendsTab, GatewayState, GuildKey, GuildNotifChange, IdKind,
    IdleState, InviteAction, InviteSettings, MediaItem, MuteDuration, MuteTarget, NavAction,
    OverrideChange, PersistResult, ProfileTab, ReportAction, SettingsTab, StatusDuration,
    SwitcherAction, UserAction,
};
pub use guilds::{GuildRecord, Guilds};
pub use identify::{Identify, IdentifyAction, IdentifyError, IdentifyStep};
pub use ids::{EffectId, TimerId};
pub use machine::settings::{AccountLocal, AccountRecord, AccountsStored, MachineSettings};
pub use machine::{Machine, MachineOutput, MachineRequest, Scope, effect_scope};
pub use media_urls::{
    Avatar, AvatarSource, MediaImage, avatar_url, channel_icon, game_icon, guild_banner,
    guild_embed_splash, guild_icon, guild_icon_url, guild_splash, member_avatar, member_banner,
    user_avatar, user_banner,
};
pub use member_list::{
    ListedMember, MemberList, MemberListRow, MemberListSection, MemberLists, REFRESH_AFTER,
    RowPresence, SETTLE_AFTER,
};
pub use messages::{ChannelMessages, MessageRecord, MessageState, Messages, PendingMessage};
pub use persist::{
    ChannelVisit, LastLocation, LocalSettings, NavigationStored, StatusApiSettings, VoiceRejoin,
    WindowSettings,
};
pub use presence::{OwnPresence, PresenceState};
pub use profiles::{OpenProfile, ProfileAnchor, ProfileEntry, ProfileKey, ProfileModal, Profiles};
pub use read_state::{ReadStates, has_unread_messages, mention_count, unread};
pub use recovery::{Recovery, RecoveryAction};
pub use registration::{Registration, RegistrationError, RegistrationForm};
pub use session::{Auth, SelfAssignableRolesEligibility, Session, SoundboardSupport};
pub use shell::{ShellAction, ShellCommand, ShellEvent, ShellSettings, ShellState};
pub use typing::{TypingState, typing_users};
pub use ui::{MainArea, UiState};
pub use unread_counts::{ChannelUnread, UnreadCounts, guild_unread_count, unread_count};
pub use update::{
    UpdateAction, UpdateCommand, UpdateEvent, UpdateSettings, UpdateState, UpdateStatus,
};
pub use users::Users;
pub use voice::{
    AudioCommand, AudioEvent, Call, Calls, CaptureCommand, CaptureEvent, LiveParticipant, LiveRoom,
    LocalVoiceState, ParticipantVolumes, Streams, TransmitMode, Voice, VoiceCommand,
    VoiceConnection, VoiceEvent, VoiceFailure, VoiceSettingChange, VoiceSettings, VoiceStates,
    VoiceTarget, capture_config, effective_deaf, effective_mute,
};
