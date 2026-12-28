//! Text chat (Text chat spec §6): the composer, uploads, reactions, expressions, message
//! actions and pins, navigation and read markers, search, threads, DMs, the chat settings
//! and inline media.
//!
//! Each concern has its own module with its state type and a reducer, all called from
//! [`reduce`] in a fixed order; [`App::apply`](crate::App::apply) calls it once per event
//! while an account is logged in. File bytes never enter this module: it holds
//! [`FileRef`]s and emits [`Effect::Upload`](crate::Effect::Upload),
//! [`Effect::Clipboard`](crate::Effect::Clipboard) and
//! [`Effect::OpenFileDialog`](crate::Effect::OpenFileDialog).
//!
//! Text chat 10 lands the state, the ports and stub reducers; Text chat 11–19 fill them in,
//! each in its own module. Text chat 38 does the same for the channel types of spec §18
//! ([`channel_kinds`], [`forums`], [`announcements`], [`thread_admin`], [`links`]); Text chat
//! 39 and 40 fill the forum, announcement and thread administration ones.

pub mod actions;
pub mod announcements;
pub mod archive;
pub mod attachment_actions;
pub mod auth_tokens;
pub mod autocomplete;
pub mod channel_kinds;
pub mod composer;
pub mod content;
pub mod dms;
pub mod expressions;
pub mod favorites;
pub mod forums;
pub mod known;
pub mod links;
pub mod media;
pub mod navigation;
pub mod pins;
pub mod polls;
pub mod port;
pub mod reactions;
mod saved;
pub mod search;
pub mod settings;
pub mod state;
pub mod system_text;
pub mod text_previews;
pub mod thread_admin;
pub mod threads;
pub mod uploads;
pub mod video;
pub mod voice_note;

use std::time::Duration;

use fluxer_proto::{Timestamp, UserPrivate};

use crate::app::App;
use crate::channels::Channels;
pub(crate) use crate::effect::Effects;
use crate::event::CoreEvent;
use crate::guilds::Guilds;
use crate::messages::Messages;
use crate::read_state::ReadStates;
use crate::session::Session;
use crate::social::Social;
use crate::ui::UiState;
use crate::users::Users;

pub use actions::{
    ActionBlock, ActionsModel, BarItem, Confirm, ForwardRequest, Forwards, MenuGroup, MenuItem,
    MessageAction, RelationshipConfirm, can_report_message, message_actions, message_link,
};
pub use announcements::{Announcements, CrosspostCardModel, SourceCard};
pub use attachment_actions::{AttachmentActions, SavedMediaDraft};
pub use auth_tokens::{Held, forward_needs_token_warning, held_forward_is_current};
pub use autocomplete::{
    AutocompleteItem, AutocompleteModel, AutocompleteSection, AutocompleteState, SectionKind,
    Trigger,
};
pub use channel_kinds::{ChannelView, view_of};
pub use composer::{
    Composers, Draft, EditState, MentionKind, MentionSpan, PendingAttachment, ReplyTo, StickerRef,
};
pub use content::{WireContent, to_wire};
pub use dms::{
    DmRefusal, Dms, FriendPicker, GROUP_ICON_MAX_SIZE, GROUP_NAME_MAX_CHARS, GroupIconPick,
    IconRefusal, check_group_icon,
};
pub use expressions::{Expressions, GifState, PrefsFields, PrefsSync, Usability};
pub use forums::{
    ArchivedFilter, CardMedia, ComposerTag, DefaultReactionModel, FORUM_ARCHIVED_PAGE,
    FORUM_FILTERS_MAX, ForumComposer, ForumComposerError, ForumComposerModel, ForumFilters,
    ForumKind, ForumState, ForumViewModel, Forums, ListState, PostCardModel, PostList, PostPreview,
    PostSection, PostUnread, SearchBoxModel, SearchBoxState, TagPill, UnreadLabel,
};
pub use links::{LinkWarning, Links};
pub use media::{Lightbox, MediaPlayback, PlaybackRates, Playing};
pub use navigation::{ChannelHistory, HistoryEntry, JumpTarget, Navigation};
pub use pins::{Inbox, InboxRefusal, PINS_PAGE_SIZE, Pins, PinsList};
pub use polls::{
    PollAnswerModel, PollBlock, PollError, PollModel, PollPrivacy, PollResultModel, Polls, Voters,
    poll_block, poll_model, poll_summary,
};
pub use port::{
    ArchivedBefore, ArchivedKind, AutocompleteAction, BrowserTab, ClipboardWrite, CopyWhat,
    EmojiRef, FileDialog, FilePurpose, FileRef, FileSource, FilesPicked, ForumAction,
    ForumPostUploadSpec, GifRef, GifView, InboxTab, MediaRef, MediaSaved, PickTarget, RefreshedUrl,
    SearchAction, SearchScope, SortBy, SortOrder, ThreadBrowserAction, ThreadEdit,
    ThreadNotifyLevel, ThreadOpenMode, UploadCommand, UploadEvent, UploadJobSpec, UploadPath,
};
pub use reactions::{
    KNOWN_PRUNE_AT, ModerationOp, ReactionModel, ReactionOp, ReactionOps, ReactionRefusal,
    Reactors, Removal, TooltipFetch,
};
pub use search::Search;
pub use settings::{
    ChatSettingChange, ChatSettings, DisplaySettings, LocalChatSettings, SyncedDisplay,
};
pub use state::{Chat, ChatLimits, limits};
pub use thread_admin::{
    ARCHIVED_PAGE, BrowserRow, BrowserSearch, BrowserState, MemberRow, StarterModel, ThreadAdmin,
    ThreadBrowserModel, ThreadBrowserState, ThreadHeaderModel, ThreadMenuAction, ThreadNotice,
    WelcomeModel,
};
pub use threads::Threads;
pub use uploads::{
    FileKind, ForumPostJob, TrayItem, UploadJob, UploadRefusal, UploadState, Uploads,
};
pub use video::{
    GifvView, MAX_GIFV_PLAYERS, MAX_VIDEO_PLAYERS, MediaCommand, MediaEvent, MediaVolume, PlayerId,
    VIDEO_PLAYBACK_RATES, VideoError, VideoKind, VideoPlayer, VideoPlayerModel, VideoPlayers,
    VideoState, VideoTarget, format_media_time,
};

/// The rest of the store, as the chat reducers read it. Built by
/// [`App::apply`](crate::App::apply) after the other domains have taken the event in.
#[derive(Clone, Copy, Debug)]
#[allow(
    dead_code,
    reason = "the stub reducers read nothing yet; Text chat 11–19 do"
)]
pub(crate) struct ChatCtx<'a> {
    /// This `SendDraft` was sent by the Foundation path (`ui.drafts` had text), so the
    /// composer leaves it alone.
    pub legacy_send: bool,
    pub now: Timestamp,
    pub me: &'a UserPrivate,
    pub session: &'a Session,
    pub guilds: &'a Guilds,
    pub channels: &'a Channels,
    pub messages: &'a Messages,
    pub read_state: &'a ReadStates,
    pub users: &'a Users,
    pub ui: &'a UiState,
    /// Relationships live in `social` (Daily use 11b); DMs read them from there.
    pub social: &'a Social,
    /// The soundboard's favourite keys, which the synced preferences carry (#92).
    pub soundboard_favourites: &'a [String],
    /// Whether those favourites were ever in step with the synced preferences on this
    /// machine (`Soundboard::favourites_synced`).
    pub soundboard_synced: bool,
    /// "Send file messages in order" (the synced `sequential_file_send`, Settings plan
    /// Task 20): a channel's sends with files go one after another.
    pub sequential_file_send: bool,
    /// "Enable /tts speech playback" (the synced `enable_tts_command`, field 49; read aloud
    /// Task 14): a draft starting with `/tts ` is sent as a `/tts` message.
    pub tts_command: bool,
    /// The capture settings a voice message records with (the call's, voice messages spec
    /// §6; the runtime drops the gate).
    pub voice_capture: crate::voice::port::CaptureConfig,
    /// Another account's voice message recorder runs (one recorder app-wide, spec §5.6).
    pub voice_note_busy: bool,
    /// The store's clock on its monotonic count.
    pub monotonic_now: Duration,
}

impl<'a> ChatCtx<'a> {
    /// The context of a logged-in store, for selectors; `None` while logged out.
    pub(crate) fn of(app: &'a App) -> Option<Self> {
        Some(Self {
            legacy_send: false,
            now: app.notif_settings.now(),
            me: app.session.user()?,
            session: &app.session,
            guilds: &app.guilds,
            channels: &app.channels,
            messages: &app.messages,
            read_state: &app.read_state,
            users: &app.users,
            ui: &app.ui,
            social: &app.social,
            soundboard_favourites: &app.voice.soundboard.favourites,
            soundboard_synced: app.voice.soundboard.favourites_synced,
            sequential_file_send: crate::selectors::settings_pages::accessibility(app)
                .sequential_file_send,
            tts_command: crate::selectors::settings_pages::accessibility(app).enable_tts_command,
            voice_capture: crate::voice::settings::capture_config(app),
            voice_note_busy: app.machine.voice.voice_note_busy && !app.chat.voice_note.busy(),
            monotonic_now: app.notif_settings.monotonic(),
        })
    }
}

/// Runs every chat reducer on one event. The order is fixed: the composer first (a send
/// reads the draft), uploads after it (a send with files becomes a job), then the rest.
pub(crate) fn reduce(
    chat: &mut Chat,
    event: &CoreEvent,
    ctx: &ChatCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let env = composer::ComposerEnv {
        ctx,
        expressions: &chat.expressions,
        settings: &chat.settings,
        threads: &chat.threads,
    };
    chat.composer.reduce(
        event,
        &env,
        &mut chat.confirm,
        &mut chat.thread_admin.toast,
        effects,
    );
    // Before the uploads: a voice message's job joins the ones started by this event.
    chat.voice_note
        .reduce(event, ctx, &mut chat.composer, effects);
    chat.uploads
        .reduce(&mut chat.composer, event, &env, &mut chat.confirm, effects);
    chat.reactions.reduce(event, ctx, effects);
    chat.polls.reduce(
        event,
        ctx,
        &mut chat.confirm,
        &mut chat.thread_admin.toast,
        effects,
    );
    chat.expressions
        .reduce(event, ctx, &mut chat.composer, &chat.settings, effects);
    let listed = known::Listed::new(&chat.pins, &chat.search, &chat.inbox);
    actions::reduce(
        &mut chat.confirm,
        &mut chat.forwards,
        &mut chat.nav,
        listed,
        event,
        ctx,
        effects,
    );
    chat.attachments.reduce(
        &mut chat.confirm,
        &mut chat.forwards,
        &chat.expressions.memes,
        listed,
        event,
        ctx,
        effects,
    );
    chat.text_previews.reduce(event, effects);
    chat.pins.reduce(event, ctx, effects);
    chat.inbox
        .reduce(event, ctx, &mut chat.thread_admin.toast, effects);
    chat.nav.reduce(event, ctx, effects);
    chat.search.reduce(event, ctx, effects);
    chat.threads.reduce(event, ctx, effects);
    let env = composer::ComposerEnv {
        ctx,
        expressions: &chat.expressions,
        settings: &chat.settings,
        threads: &chat.threads,
    };
    let forum_env = forums::ForumEnv {
        composer: &env,
        threads: &chat.threads,
    };
    chat.forums.reduce(
        event,
        &forum_env,
        &mut chat.composer,
        &mut chat.uploads,
        &mut chat.confirm,
        effects,
    );
    chat.announcements
        .reduce(&mut chat.confirm, event, ctx, effects);
    chat.thread_admin
        .reduce(&mut chat.confirm, &chat.threads, event, ctx, effects);
    chat.links
        .reduce(&mut chat.link_warning, event, ctx, effects);
    chat.dms.reduce(&mut chat.confirm, event, ctx, effects);
    settings::reduce(&mut chat.settings, &mut chat.display, event, ctx, effects);
    // The videos first: the audio attachment's player reads the volume they set and makes
    // room among them.
    chat.video.reduce(event, ctx, effects);
    let listed = known::Listed::new(&chat.pins, &chat.search, &chat.inbox);
    chat.media
        .reduce(event, ctx, listed, &mut chat.video, effects);
}
