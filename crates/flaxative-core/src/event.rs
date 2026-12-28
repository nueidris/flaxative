//! [`CoreEvent`]: everything that can happen to the store.

use std::time::Duration;

use flaxative_emoji::SkinTone;
use fluxer_proto::gateway::GatewayError;
use fluxer_proto::models::{
    AccountDeleteResponse, ArchivedThreads, AuthSession, BackupCodes, CrosspostSource,
    FavoriteMeme, FollowedChannel, FollowerStats, ForumPostCreated, Gif, GifFeatured, Guild,
    GuildBan, GuildEmoji, GuildMember, GuildSticker, Harvest, HarvestCreated, HarvestDownload,
    InviteMetadata, InviteResponse, MemberSearchResponse, MessageNotifications,
    OAuth2Authorization, Passkey, PinsPage, PollCreate, PollVoters, PostData, PurgeResult,
    ReactionUsersPage, ReadStateAckEntry, RecoveryKit, RecoveryKitStatus, Relationship, ReportFlow,
    ReportResponse, Role, RtcRegion, SavedMessage, SearchResponse, SelfAssignableRoleSection,
    ThreadSearchQuery, ThreadSearchResponse, UserGuildSettings, UserNote, UserNotes, UserSettings,
};
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{
    AuthToken, CallEligibility, Channel, EntranceSound, EntranceSoundLibrary, EntranceSoundScope,
    GatewayEvent, LoginResponse, Message, ReactionEmoji, Snowflake, SoundboardSound, Timestamp,
    UserPrivate, UserProfileResponse, UserStatus, WellKnown,
};
use secrecy::SecretString;
use url::Url;

use crate::admin::AdminAction;
use crate::chat::port::{
    ArchivedKind, AutocompleteAction, CopyWhat, EmojiRef, FileDialog, FileRef, FilesPicked,
    ForumAction, GifRef, GifView, InboxTab, MediaSaved, PickTarget, RefreshedUrl, SearchAction,
    ThreadBrowserAction, ThreadEdit, ThreadNotifyLevel, UploadEvent,
};
use crate::chat::settings::ChatSettingChange;
use crate::chat::video::{MediaEvent, PlayerId, VideoTarget};
use crate::error::CoreError;
use crate::games::{GamesAction, GamesEvent};
use crate::ids::{EffectId, TimerId};
use crate::overlay::{OverlayAction, OverlayEvent};
pub use crate::persist::PersistResult;
use crate::profile_edit::ProfileAction;
use crate::profiles::ProfileAnchor;
use crate::settings::{Private, SettingsAction};
use crate::shell::{ShellAction, ShellEvent};
use crate::update::{UpdateAction, UpdateEvent};
use crate::voice::camera::{CameraAction, CameraEvent};
use crate::voice::port::{AudioEvent, CaptureEvent, DeviceId, SourceChoice, VoiceEvent};
use crate::voice::settings::VoiceSettingChange;
use crate::voice::soundboard::{MediaPurpose, SoundBytes, SoundEmoji};

/// One input to [`App::apply`](crate::App::apply).
#[derive(Clone, Debug)]
pub enum CoreEvent {
    /// A dispatch from the gateway.
    Gateway(GatewayEvent),
    /// The gateway connection changed state.
    GatewayState(GatewayState),
    /// An [`Effect::Api`](crate::Effect::Api) request succeeded.
    Api(ApiResult),
    /// The user did something in the UI.
    User(UserAction),
    /// A timer started with [`Effect::Schedule`](crate::Effect::Schedule) fired.
    Timer(TimerId),
    /// An [`Effect::Api`](crate::Effect::Api) request failed for good (the runtime has
    /// already done whatever retrying is safe).
    EffectFailed { id: EffectId, error: CoreError },
    /// An [`Effect::Persist`](crate::Effect::Persist) operation finished, or (first of all
    /// events) the startup load did.
    Persisted(PersistResult),
    /// The gateway refused a request made over it (op 12), in practice an op 4. The
    /// connection stays up.
    GatewayError(GatewayError),
    /// The LiveKit session reported something.
    Voice(VoiceEvent),
    /// The audio engine reported something.
    Audio(AudioEvent),
    /// The screen capture backend reported something.
    Capture(CaptureEvent),
    /// An [`Effect::Upload`](crate::Effect::Upload) job progressed, finished or failed.
    Upload(UploadEvent),
    /// The user chose files: in the file dialog, by a drop or by a paste.
    Files(FilesPicked),
    /// A video player reported something (Text chat 66).
    Media(MediaEvent),
    /// The updater runtime reported something (Text chat 71).
    Update(UpdateEvent),
    /// How long the user has been away from the keyboard, sent by the runtime every 15 s
    /// from the system idle time or, without one, the window's last input (Daily use 28).
    /// The own-presence reducer of Daily use 14 turns it into idle and `afk`.
    Idle(IdleState),
    /// The runtime holds a sudo token until `valid_until` (Server administration 9a, 22).
    /// The token itself never reaches the store (spec §12).
    SudoToken { valid_until: Timestamp },
    /// The desktop shell's platform side reported something: the tray, a second launch,
    /// autostart, displays, shortcuts, the session (Desktop shell plan, Task 6).
    Shell(ShellEvent),
    /// The camera capture backend reported something (Camera spec §5.3).
    Camera(CameraEvent),
    /// The system's offset from UTC, in minutes east, as the runtime reads it on its clock
    /// tick: a change of daylight saving time or of the system's time zone while the client
    /// runs (#1001). The startup load carries the first value
    /// ([`LocalSettings::utc_offset_minutes`](crate::persist::LocalSettings::utc_offset_minutes)).
    SystemUtcOffset { minutes: i16 },
    /// The overlay runtime reported something: whether a back end can show the overlay, the
    /// outputs (Overlay spec §5.1).
    Overlay(OverlayEvent),
    /// The games runtime reported something: a scan, whether a detector is ready, the "Add
    /// a game" candidates (Game activity spec §13).
    Games(GamesEvent),
    /// The streamer runtime reported whether a capture program runs, or why it cannot tell
    /// (Settings spec §11).
    Streamer(crate::settings::streamer::StreamerEvent),
    /// How saving an attachment ended (#1211): its toast.
    MediaSave(MediaSaved),
    /// An [`Effect::Api`](crate::Effect::Api) request's body is on its way: `sent` of its
    /// `total` bytes handed to the connection (a personal name banner's upload, #1546). The
    /// runtime sends it at most a few times a second, and the last one at `total`.
    RequestProgress { id: EffectId, sent: u64, total: u64 },
    /// Read aloud's speech runtime reports (machine scope).
    Speech(crate::read_aloud::machine::SpeechEvent),
    /// Appended (voice messages, sub-project 15): the voice message runtime reported
    /// something about a recording. Its `Debug` names no path and no file.
    VoiceNote(crate::chat::voice_note::VoiceNoteEvent),
}

/// State of the gateway connection, as reported by the runtime. It has the same variants as
/// `fluxer_gateway::GatewayState`; this crate cannot depend on `fluxer-gateway` (which pulls
/// in `tokio-tungstenite`), so the runtime converts one into the other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GatewayState {
    /// No connection and none being made.
    #[default]
    Disconnected,
    /// Opening the socket.
    Connecting,
    /// `IDENTIFY` sent, waiting for `READY`.
    Identifying,
    /// `RESUME` sent, waiting for `RESUMED`.
    Resuming,
    /// The session is live.
    Ready { session_id: String },
    /// The connection dropped; a new attempt is scheduled.
    Reconnecting,
    /// The gateway rejected the token (close code 4004). Terminal: the connection does not
    /// retry, and the session reducer logs the user out.
    AuthFailed,
}

/// The successful answer to an [`ApiRequest`](crate::ApiRequest).
#[derive(Clone, Debug)]
pub enum ApiResult {
    /// A discovery document that names no request: fixtures and replays only, the runtime
    /// answers with [`Discovered`](Self::Discovered). Ignored once a discovery was cancelled,
    /// as it could then be the cancelled one's.
    Discover(WellKnown),
    /// [`ApiRequest::Discover`](crate::ApiRequest::Discover): the document of `instance`, as
    /// the request `id` read it. Counts only for the discovery on its way, on its own origin.
    Discovered {
        id: EffectId,
        /// The instance that was asked.
        instance: Url,
        answer: Box<WellKnown>,
    },
    /// A password login's answer that names no request: fixtures and replays only, the runtime
    /// answers with [`LoginAnswered`](Self::LoginAnswered). Ignored once a login was cancelled.
    Login(LoginResponse),
    /// [`ApiRequest::Login`](crate::ApiRequest::Login): a session or a second-factor ticket, as
    /// the request `id` got it from `instance`. Counts only for the login on its way.
    LoginAnswered {
        id: EffectId,
        /// The instance that was asked.
        instance: Url,
        answer: Box<LoginResponse>,
    },
    /// A second factor's answer that names no request, as [`Login`](Self::Login).
    LoginTotp(AuthToken),
    /// [`ApiRequest::LoginTotp`](crate::ApiRequest::LoginTotp): the session, as the request `id`
    /// got it from `instance`. Counts only for the code being checked.
    LoginTotpAnswered {
        id: EffectId,
        /// The instance that was asked.
        instance: Url,
        answer: Box<AuthToken>,
    },
    /// [`ApiRequest::Register`](crate::ApiRequest::Register): the account exists.
    Registered(fluxer_proto::RegisterResponse),
    /// [`ApiRequest::Register`](crate::ApiRequest::Register): the server refused the form,
    /// naming the fields (400 `INVALID_FORM_BODY`).
    RegistrationRefused(Vec<fluxer_proto::errors::ApiFieldError>),
    /// [`ApiRequest::RecoverAccount`](crate::ApiRequest::RecoverAccount) (#1350): a session or
    /// a second-factor ticket, and the new recovery key.
    AccountRecovered(Box<fluxer_proto::RecoverAccountResponse>),
    /// [`ApiRequest::ConfirmWebApp`](crate::ApiRequest::ConfirmWebApp): the API endpoint
    /// that origin's own discovery document names.
    WebAppConfirmed {
        origin: Url,
        api: String,
    },
    /// [`ApiRequest::FetchStatusPage`](crate::ApiRequest::FetchStatusPage): what the page lists,
    /// `None` when it could not be read. A failure is an answer too, so that another server's
    /// 401 is never taken for the instance's word on the session.
    StatusPageRead {
        id: EffectId,
        events: Option<Vec<fluxer_proto::models::StatusEvent>>,
    },
    /// [`ApiRequest::CheckResetToken`](crate::ApiRequest::CheckResetToken): whether the reset
    /// link is valid and unexpired.
    ResetTokenChecked {
        valid: bool,
    },
    /// [`ApiRequest::ResetPassword`](crate::ApiRequest::ResetPassword): a session or a
    /// second-factor ticket.
    PasswordReset(LoginResponse),
    /// [`ApiRequest::ForgotPassword`](crate::ApiRequest::ForgotPassword) (#1461): the instance
    /// took the request (it says the same whether an account uses the address or not).
    ResetEmailSent,
    /// [`ApiRequest::CheckUsernameTag`](crate::ApiRequest::CheckUsernameTag) (#1093): whether
    /// the request's `username#discriminator` is taken.
    UsernameTagChecked {
        username: String,
        discriminator: String,
        taken: bool,
    },
    /// [`ApiRequest::UsernameSuggestions`](crate::ApiRequest::UsernameSuggestions) (#1351): the
    /// usernames suggested for `global_name` (the request's).
    UsernameSuggestions {
        global_name: String,
        suggestions: Vec<String>,
    },
    /// [`ApiRequest::UsernameAvailability`](crate::ApiRequest::UsernameAvailability): whether
    /// `username` (the request's) is free.
    UsernameAvailability {
        username: String,
        available: bool,
    },
    /// [`ApiRequest::StartBrowserSignIn`](crate::ApiRequest::StartBrowserSignIn) (#1534): the
    /// code to send the browser with, and the poll secret (its `Debug` redacts it).
    BrowserSignInStarted {
        /// The request's.
        serial: u64,
        answer: fluxer_proto::HandoffInitiateResponse,
    },
    /// [`ApiRequest::PollBrowserSignIn`](crate::ApiRequest::PollBrowserSignIn): the status of
    /// the hand-off `code` (the request's), with the session once completed (its `Debug`
    /// redacts the token).
    BrowserSignInStatus {
        code: String,
        answer: Box<fluxer_proto::HandoffStatusResponse>,
    },
    /// [`ApiRequest::CancelBrowserSignIn`](crate::ApiRequest::CancelBrowserSignIn): withdrawn.
    BrowserSignInCancelled,
    /// [`ApiRequest::Identify`](crate::ApiRequest::Identify) (official fluxer #4950): how the
    /// login signs in, and the ticket of the codes (its `Debug` redacts it).
    Identified {
        /// The request's.
        serial: u64,
        answer: fluxer_proto::IdentifyResponse,
    },
    /// [`ApiRequest::SendSignInCode`](crate::ApiRequest::SendSignInCode): a code was emailed.
    SignInCodeSent {
        /// The request's.
        serial: u64,
        answer: fluxer_proto::EmailCodeSendResponse,
    },
    /// [`ApiRequest::VerifySignInCode`](crate::ApiRequest::VerifySignInCode): the code was
    /// right; a session, a second-factor ticket, or an account waiting for approval.
    SignInCodeVerified {
        /// The request's.
        serial: u64,
        answer: Box<fluxer_proto::EmailCodeVerifyResponse>,
    },
    /// One of the three requests above: the server refused, naming the fields (400
    /// `INVALID_FORM_BODY`).
    IdentifyRefused {
        /// The request's.
        serial: u64,
        fields: Vec<fluxer_proto::errors::ApiFieldError>,
    },
    /// [`ApiRequest::RecoverAccount`](crate::ApiRequest::RecoverAccount) or
    /// [`ApiRequest::ResetPassword`](crate::ApiRequest::ResetPassword): the server refused,
    /// naming the fields (400 `INVALID_FORM_BODY`).
    RecoveryRefused(Vec<fluxer_proto::errors::ApiFieldError>),
    LoggedOut,
    Me(Box<UserPrivate>),
    /// The account-scoped `GET /experiments` response.
    ExperimentAssignments {
        request_id: EffectId,
        owner_id: Snowflake,
        response: Box<fluxer_proto::models::ExperimentAssignmentsResponse>,
    },
    /// A page of history, newest first, as asked for with `before`.
    Messages {
        channel_id: Snowflake,
        before: Option<Snowflake>,
        items: Vec<Message>,
    },
    /// The page of history around a message jumped to, newest first, as asked for with
    /// `around`.
    MessagesAround {
        channel_id: Snowflake,
        around: Snowflake,
        items: Vec<Message>,
    },
    /// The message sent with `nonce` now exists.
    Sent {
        nonce: String,
        message: Box<Message>,
    },
    /// The message as it is now: after an edit, after ending its poll, or as asked for with
    /// [`ApiRequest::FetchMessage`](crate::ApiRequest::FetchMessage).
    Edited(Box<Message>),
    Deleted {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    TypingOk,
    /// `POST /channels/{id}/typing` answered 200 under slowmode: the user may send again in
    /// `channel_id` after `message_send_cooldown_ms` (the server's
    /// `{message_send_cooldown_ms, thread_create_cooldown_ms}`) with a non-zero
    /// `message_send_cooldown_ms` (#307); a 204, or zero, stays [`ApiResult::TypingOk`].
    TypingCooldown {
        channel_id: Snowflake,
        message_send_cooldown_ms: u64,
    },
    AckOk,
    /// Whether the recipients of `channel_id` may be rung, as asked with
    /// [`ApiRequest::CallEligibility`](crate::ApiRequest::CallEligibility).
    CallEligibility {
        channel_id: Snowflake,
        eligibility: CallEligibility,
    },
    RingOk,
    StopRingingOk,
    EndCallOk,
    /// The sounds of a guild, as asked with
    /// [`ApiRequest::FetchGuildSounds`](crate::ApiRequest::FetchGuildSounds).
    GuildSounds {
        guild_id: Snowflake,
        sounds: Vec<SoundboardSound>,
    },
    DefaultSounds(Vec<SoundboardSound>),
    /// The answer (200) to [`ApiRequest::ProbeSoundboard`](crate::ApiRequest::ProbeSoundboard)
    /// with the same `probe`: the default sounds.
    SoundboardProbe {
        probe: u64,
        sounds: Vec<SoundboardSound>,
    },
    SoundSent,
    SoundCreated(Box<SoundboardSound>),
    SoundUpdated(Box<SoundboardSound>),
    SoundDeleted {
        guild_id: Snowflake,
        sound_id: Snowflake,
    },
    EntranceSounds(EntranceSoundLibrary),
    EntranceSoundPosted,
    /// The answer to
    /// [`ApiRequest::PutEntranceSoundSelection`](crate::ApiRequest::PutEntranceSoundSelection):
    /// the scope now plays this sound (`None`: no selection of its own).
    EntranceSelectionSet {
        scope_id: String,
        sound_id: Option<Snowflake>,
    },
    /// The answer to
    /// [`ApiRequest::UploadEntranceSound`](crate::ApiRequest::UploadEntranceSound) (201).
    EntranceSoundUploaded(EntranceSound),
    /// The answer to
    /// [`ApiRequest::RenameEntranceSound`](crate::ApiRequest::RenameEntranceSound).
    EntranceSoundRenamed(EntranceSound),
    /// The answer to
    /// [`ApiRequest::DeleteEntranceSound`](crate::ApiRequest::DeleteEntranceSound) (204).
    EntranceSoundDeleted(Snowflake),
    /// The member update asked for with
    /// [`ApiRequest::UpdateMemberVoice`](crate::ApiRequest::UpdateMemberVoice) was accepted.
    /// What changed arrives as a `VOICE_STATE_UPDATE`.
    MemberVoiceUpdated,
    /// The file asked for with [`ApiRequest::FetchMedia`](crate::ApiRequest::FetchMedia)
    /// is with the runtime (or the audio engine still has it).
    Media {
        purpose: MediaPurpose,
    },
    /// The text of the attachment asked for with `FetchMedia` and
    /// [`MediaPurpose::Text`]: `None` when the file is larger than
    /// [`TEXT_PREVIEW_MAX_BYTES`](crate::chat::text_previews::TEXT_PREVIEW_MAX_BYTES).
    AttachmentText {
        attachment_id: Snowflake,
        text: Option<String>,
    },
    /// A direct profile answer, or a current cache answer normalized by `App::run`.
    Profile {
        user_id: Snowflake,
        guild_id: Option<Snowflake>,
        profile: Box<UserProfileResponse>,
    },
    /// A cache fetch's correlated answer. Only `App::run` may accept it and turn it
    /// into `Profile`; an expired request must not hydrate another store.
    CachedProfile {
        id: EffectId,
        user_id: Snowflake,
        guild_id: Option<Snowflake>,
        profile: Box<UserProfileResponse>,
    },
    /// The DM asked for with [`ApiRequest::OpenDm`](crate::ApiRequest::OpenDm).
    DmOpened(Box<Channel>),
    /// The preview asked for with
    /// [`ApiRequest::UploadStreamPreview`](crate::ApiRequest::UploadStreamPreview) was
    /// uploaded. There is at most one share, so it needs no key.
    StreamPreviewUploaded,
    /// The answer to [`ApiRequest::FetchStreamPreview`](crate::ApiRequest::FetchStreamPreview):
    /// with `found` the image is in the `FrameBus` under `Preview { key }`; without, the
    /// server has none (yet).
    StreamPreview {
        key: StreamKey,
        found: bool,
    },
    // Text chat.
    /// [`ApiRequest::DeleteAttachment`](crate::ApiRequest::DeleteAttachment) succeeded.
    AttachmentDeleted {
        channel_id: Snowflake,
        message_id: Snowflake,
        attachment_id: Snowflake,
    },
    /// New signed URLs, as asked with
    /// [`ApiRequest::RefreshAttachmentUrls`](crate::ApiRequest::RefreshAttachmentUrls).
    AttachmentUrlsRefreshed(Vec<RefreshedUrl>),
    /// A reaction request (add, remove, remove for a user, an emoji or all) succeeded. What
    /// changed arrives as a gateway event.
    ReactionDone {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// A page of the users who reacted with `emoji`, after `after`.
    ReactionUsers {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
        after: Option<Snowflake>,
        /// The page size asked for: the reactors modal's pages and a tooltip's three
        /// are told apart by it.
        limit: u8,
        page: ReactionUsersPage,
    },
    /// The server took the user's vote: `answers` are all they vote for now.
    PollVoted {
        channel_id: Snowflake,
        message_id: Snowflake,
        answers: Vec<u32>,
    },
    /// A page of the users who voted for `answer`, after `after`. The answer does not say
    /// whether there are more: a page shorter than `limit` is the last.
    PollVoters {
        channel_id: Snowflake,
        message_id: Snowflake,
        answer: u32,
        after: Option<Snowflake>,
        limit: u8,
        page: PollVoters,
    },
    /// A page of pins, older than `before`.
    Pins {
        channel_id: Snowflake,
        before: Option<Timestamp>,
        page: PinsPage,
    },
    /// A pin or unpin succeeded.
    Pinned {
        channel_id: Snowflake,
        message_id: Snowflake,
        pinned: bool,
    },
    PinsAcked {
        channel_id: Snowflake,
    },
    /// The answer to [`ApiRequest::SearchMessages`](crate::ApiRequest::SearchMessages); `id`
    /// is the effect of the request it answers, so a superseded search's answer is dropped
    /// (#353).
    SearchResults {
        id: EffectId,
        response: Box<SearchResponse>,
    },
    Favorites {
        id: EffectId,
        reply: Box<crate::chat::favorites::Reply>,
    },
    /// A page of bookmarks, answering the request `id`.
    SavedMessages {
        id: EffectId,
        items: Vec<SavedMessage>,
    },
    /// Whether a message is bookmarked, answering the request `id`; `saved` is `None` when the
    /// server did not say.
    SavedState {
        id: EffectId,
        message_id: Snowflake,
        saved: Option<bool>,
    },
    /// A bookmark was added (`saved`) or removed.
    Saved {
        message_id: Snowflake,
        saved: bool,
    },
    /// A page of recent mentions.
    RecentMentions(Vec<Message>),
    RecentMentionDeleted {
        message_id: Snowflake,
    },
    RecipientAdded {
        channel_id: Snowflake,
        user_id: Snowflake,
    },
    RecipientRemoved {
        channel_id: Snowflake,
        user_id: Snowflake,
    },
    /// The channel as edited.
    ChannelEdited(Box<Channel>),
    /// The DM was closed, or the group DM left.
    ChannelClosed {
        channel_id: Snowflake,
    },
    Relationships(Vec<Relationship>),
    /// The account's settings after the patch; `id` is the effect of the
    /// [`ApiRequest::PatchUserSettings`](crate::ApiRequest::PatchUserSettings) it answers, so
    /// each writer releases only its own write (#1169).
    UserSettingsPatched {
        id: crate::ids::EffectId,
        settings: Box<UserSettings>,
    },
    GifsFeatured(Box<GifFeatured>),
    GifsTrending(Vec<Gif>),
    GifSearchResults {
        query: String,
        gifs: Vec<Gif>,
    },
    GifSuggestions {
        query: String,
        suggestions: Vec<String>,
    },
    GifShareRegistered,
    Memes(Vec<FavoriteMeme>),
    MemeSaved(Box<FavoriteMeme>),
    MemeDeleted {
        meme_id: Snowflake,
    },
    GuildEmojis {
        guild_id: Snowflake,
        emojis: Vec<GuildEmoji>,
    },
    GuildStickers {
        guild_id: Snowflake,
        stickers: Vec<GuildSticker>,
    },
    ThreadCreated(Box<Channel>),
    ActiveThreads {
        guild_id: Snowflake,
        threads: Vec<Channel>,
    },
    ThreadJoined {
        thread_id: Snowflake,
    },
    ThreadLeft {
        thread_id: Snowflake,
    },

    // Channel types (Text chat plan, Phase 5).
    /// The channel asked for with [`ApiRequest::FetchChannel`](crate::ApiRequest::FetchChannel).
    Channel(Box<Channel>),
    /// The post created with [`ApiRequest::CreateForumPost`](crate::ApiRequest::CreateForumPost).
    ForumPostCreated(Box<ForumPostCreated>),
    /// The answer to [`ApiRequest::SearchThreads`](crate::ApiRequest::SearchThreads), with
    /// the query it answers.
    ThreadSearch {
        channel_id: Snowflake,
        query: ThreadSearchQuery,
        response: ThreadSearchResponse,
    },
    /// The starter messages and owners asked for with
    /// [`ApiRequest::PostData`](crate::ApiRequest::PostData).
    PostData {
        forum_id: Snowflake,
        data: PostData,
    },
    /// A page of archived threads.
    ArchivedThreads {
        channel_id: Snowflake,
        kind: ArchivedKind,
        page: ArchivedThreads,
    },
    /// The thread as edited.
    ThreadEdited(Box<Channel>),
    /// [`ApiRequest::DeleteChannel`](crate::ApiRequest::DeleteChannel) succeeded.
    ChannelDeleted {
        id: Snowflake,
    },
    ThreadMemberAdded {
        thread_id: Snowflake,
        user_id: Snowflake,
    },
    ThreadMemberRemoved {
        thread_id: Snowflake,
        user_id: Snowflake,
    },
    /// The user's notification settings of the thread were changed.
    ThreadMemberSettingsPatched {
        thread_id: Snowflake,
    },
    /// The message as published to the followers.
    Crossposted(Box<Message>),
    /// Where a crossposted copy comes from.
    CrosspostSource {
        channel_id: Snowflake,
        message_id: Snowflake,
        source: CrosspostSource,
    },
    Followed(FollowedChannel),
    NotesPurged(PurgeResult),

    // Daily use (Daily use plan, Task 11a): the answers to the requests of Daily use 4 and 5.
    // Daily use 28 executes the requests; the tasks named give the answers their behaviour.
    /// The settings of one guild (or of `@me`) as they are after
    /// [`ApiRequest::PatchUserGuildSettings`](crate::ApiRequest::PatchUserGuildSettings);
    /// they replace the stored ones (Daily use 12).
    GuildSettingsPatched(Box<UserGuildSettings>),
    /// [`ApiRequest::AckReadStates`](crate::ApiRequest::AckReadStates) succeeded, through
    /// `POST /read-states/ack` or the per-channel fallback: these are the entries sent.
    ReadStatesAcked(Vec<ReadStateAckEntry>),
    /// A friend request by tag was sent (Daily use 15).
    FriendRequestSentByTag {
        username: String,
        discriminator: String,
    },
    FriendRequestSent {
        user_id: Snowflake,
    },
    FriendRequestAccepted {
        user_id: Snowflake,
    },
    UserBlocked {
        user_id: Snowflake,
    },
    /// The relationship is gone: a friend removed, a request ignored or cancelled, a user
    /// unblocked (all are `DELETE …/relationships/{id}`).
    RelationshipRemoved {
        user_id: Snowflake,
    },
    FriendNicknameSet {
        user_id: Snowflake,
        nickname: Option<String>,
    },
    /// The invite asked for with [`ApiRequest::FetchInvite`](crate::ApiRequest::FetchInvite).
    Invite {
        code: String,
        invite: Box<InviteResponse>,
    },
    /// The invite was accepted ([`ApiRequest::AcceptInvite`](crate::ApiRequest::AcceptInvite)).
    InviteAccepted {
        code: String,
        invite: Box<InviteResponse>,
    },
    /// The invite made with
    /// [`ApiRequest::CreateChannelInvite`](crate::ApiRequest::CreateChannelInvite).
    InviteCreated {
        channel_id: Snowflake,
        invite: Box<InviteMetadata>,
    },
    ChannelInvites {
        channel_id: Snowflake,
        invites: Vec<InviteMetadata>,
    },
    /// The guild made with [`ApiRequest::CreateGuild`](crate::ApiRequest::CreateGuild); a
    /// `GUILD_CREATE` follows.
    GuildCreated(Box<Guild>),
    /// The answer to [`ApiRequest::FetchTemplate`](crate::ApiRequest::FetchTemplate): the
    /// document, or why there is none (#1533).
    TemplateFetched {
        code: fluxer_proto::models::TemplateCode,
        outcome: Result<
            Box<fluxer_proto::models::TemplateDocument>,
            fluxer_proto::models::TemplateFetchError,
        >,
    },
    /// The channel made with
    /// [`ApiRequest::CreateGuildChannel`](crate::ApiRequest::CreateGuildChannel); a
    /// `CHANNEL_CREATE` follows (or came first), which is what puts it in the store.
    GuildChannelCreated(Box<Channel>),
    /// The user left the guild; a `GUILD_DELETE` follows. (Leaving a group DM answers
    /// [`ApiResult::ChannelClosed`].)
    GuildLeft {
        guild_id: Snowflake,
    },
    /// The report flow asked for with
    /// [`ApiRequest::FetchReportFlow`](crate::ApiRequest::FetchReportFlow).
    ReportFlow(Box<ReportFlow>),
    /// A report was filed, through the flow or the legacy endpoint.
    ReportSubmitted(ReportResponse),
    UserNote {
        user_id: Snowflake,
        note: UserNote,
    },
    UserNotes(UserNotes),
    NoteSaved {
        user_id: Snowflake,
    },
    DmPinned {
        channel_id: Snowflake,
        pinned: bool,
    },

    // Server administration (Server administration plan, Task 9a): the answers to the
    // requests of Tasks 4 and 5. Task 22 carries them out; until then the runtime fails them
    // without calling the server.
    /// The guild after [`ApiRequest::UpdateGuild`](crate::ApiRequest::UpdateGuild); a
    /// `GUILD_UPDATE` follows.
    GuildUpdated(Box<Guild>),
    /// [`ApiRequest::DeleteGuild`](crate::ApiRequest::DeleteGuild) went through; a
    /// `GUILD_DELETE` follows.
    GuildDeleted {
        guild_id: Snowflake,
    },
    /// The guild after [`ApiRequest::TransferOwnership`](crate::ApiRequest::TransferOwnership).
    OwnershipTransferred(Box<Guild>),
    RoleCreated {
        guild_id: Snowflake,
        role: Box<Role>,
    },
    RoleUpdated {
        guild_id: Snowflake,
        role: Box<Role>,
    },
    RoleDeleted {
        guild_id: Snowflake,
        role_id: Snowflake,
    },
    /// The server answered 204; `GUILD_ROLE_UPDATE_BULK` carries the new order.
    RolePositionsUpdated {
        guild_id: Snowflake,
    },
    /// The channel after [`ApiRequest::UpdateChannel`](crate::ApiRequest::UpdateChannel).
    ChannelUpdated(Box<Channel>),
    /// The server answered 204; `CHANNEL_UPDATE_BULK` carries the new order.
    ChannelPositionsUpdated {
        guild_id: Snowflake,
    },
    FollowerStats {
        channel_id: Snowflake,
        stats: FollowerStats,
    },
    MemberUpdated {
        guild_id: Snowflake,
        member: Box<GuildMember>,
    },
    OwnMemberUpdated {
        guild_id: Snowflake,
        member: Box<GuildMember>,
    },
    /// The answer to
    /// [`ApiRequest::UpdateOwnMemberProfile`](crate::ApiRequest::UpdateOwnMemberProfile): the
    /// member as changed (Community profiles, #1092). Never `OwnMemberUpdated`, so the
    /// nickname modal never takes a profile save for its own.
    OwnMemberProfileSaved {
        guild_id: Snowflake,
        member: Box<GuildMember>,
    },
    MemberRoleAdded {
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
    },
    MemberRoleRemoved {
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
    },
    SelfAssignableRoleSectionsUpdated {
        guild_id: Snowflake,
        sections: Vec<SelfAssignableRoleSection>,
    },
    MemberKicked {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    MemberBanned {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    Bans {
        guild_id: Snowflake,
        bans: Vec<GuildBan>,
    },
    MemberUnbanned {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// The answer to the search `seq` of
    /// [`ApiRequest::SearchMembers`](crate::ApiRequest::SearchMembers).
    MembersFound {
        guild_id: Snowflake,
        seq: u64,
        response: Box<MemberSearchResponse>,
    },
    GuildInvites {
        guild_id: Snowflake,
        invites: Vec<InviteMetadata>,
    },
    InviteDeleted {
        code: String,
    },
    RtcRegions {
        channel_id: Snowflake,
        regions: Vec<RtcRegion>,
    },
    /// The answer to [`ApiRequest::UpdateProfile`](crate::ApiRequest::UpdateProfile): the
    /// user as changed (Profile plan, Task 3). Never `Me`, whose answers the mention
    /// preference's writes take as theirs (spec §5.4 gap 2).
    ProfileSaved(Box<UserPrivate>),
    /// The answer to
    /// [`ApiRequest::PreviewProfileBadges`](crate::ApiRequest::PreviewProfileBadges) `id`
    /// (#1095).
    ProfileBadgePreview {
        id: EffectId,
        preview: Box<fluxer_proto::models::ProfileBadgePreview>,
    },

    // User settings (Settings plan Task 5; spec §5.3, §8, §9). Each answers the
    // `ApiRequest` named in its line; the page machines of later tasks take them.
    /// [`ApiRequest::WriteUserSettings`](crate::ApiRequest::WriteUserSettings) `seq` went
    /// through: the settings as the server now holds them.
    UserSettingsWritten {
        seq: u64,
        settings: Box<UserSettings>,
    },
    /// [`ApiRequest::FetchUserSettings`](crate::ApiRequest::FetchUserSettings).
    UserSettingsFetched(Box<UserSettings>),
    /// [`ApiRequest::ChangePassword`](crate::ApiRequest::ChangePassword) went through and the
    /// runtime has put the new token in the API client, the keyring and the gateway (spec
    /// §8.2). It carries nothing: the token never reaches the store.
    PasswordChanged,
    /// [`ApiRequest::FetchRecoveryKitStatus`](crate::ApiRequest::FetchRecoveryKitStatus).
    RecoveryKitStatus(RecoveryKitStatus),
    /// [`ApiRequest::CreateRecoveryKit`](crate::ApiRequest::CreateRecoveryKit): the key, shown
    /// once (its `Debug` is its name only).
    RecoveryKitCreated(RecoveryKit),
    /// [`ApiRequest::FetchSessions`](crate::ApiRequest::FetchSessions).
    Sessions(Vec<AuthSession>),
    /// [`ApiRequest::LogoutSessions`](crate::ApiRequest::LogoutSessions).
    SessionsLoggedOut,
    /// The runtime's answer to
    /// [`SettingsCommand::PrepareTotpSecret`](crate::settings::SettingsCommand::PrepareTotpSecret)
    /// (no request is made): the `otpauth://` text for the set-up modal. The secret itself
    /// stays with the runtime.
    TotpSecretPrepared {
        otpauth: SecretString,
    },
    /// [`ApiRequest::EnableTotp`](crate::ApiRequest::EnableTotp): the backup codes, shown once.
    TotpEnabled(BackupCodes),
    /// [`ApiRequest::DisableTotp`](crate::ApiRequest::DisableTotp).
    TotpDisabled,
    /// [`ApiRequest::FetchBackupCodes`](crate::ApiRequest::FetchBackupCodes).
    BackupCodes(BackupCodes),
    /// [`ApiRequest::FetchPasskeys`](crate::ApiRequest::FetchPasskeys).
    Passkeys(Vec<Passkey>),
    /// [`ApiRequest::RenamePasskey`](crate::ApiRequest::RenamePasskey) `id`.
    PasskeyRenamed {
        id: Private<String>,
    },
    /// [`ApiRequest::DeletePasskey`](crate::ApiRequest::DeletePasskey) `id`.
    PasskeyDeleted {
        id: Private<String>,
    },
    /// [`ApiRequest::FetchAuthorizations`](crate::ApiRequest::FetchAuthorizations).
    Authorizations(Vec<OAuth2Authorization>),
    /// [`ApiRequest::RevokeAuthorizations`](crate::ApiRequest::RevokeAuthorizations).
    AuthorizationsRevoked {
        application_ids: Vec<Snowflake>,
    },
    /// [`ApiRequest::DisableAccount`](crate::ApiRequest::DisableAccount): every session is
    /// revoked.
    AccountDisabled,
    /// [`ApiRequest::DeleteAccount`](crate::ApiRequest::DeleteAccount): every session is
    /// revoked.
    AccountDeleted(AccountDeleteResponse),
    /// [`ApiRequest::SetVoiceActivitySharing`](crate::ApiRequest::SetVoiceActivitySharing):
    /// the user as changed. Never `Me`, whose answers the mention preference's writes take
    /// as theirs.
    VoiceActivitySharingSet(Box<UserPrivate>),
    /// [`ApiRequest::RequestHarvest`](crate::ApiRequest::RequestHarvest).
    HarvestRequested(HarvestCreated),
    /// [`ApiRequest::FetchLatestHarvest`](crate::ApiRequest::FetchLatestHarvest): `None` when
    /// the account never asked for an export.
    LatestHarvest(Option<Box<Harvest>>),
    /// [`ApiRequest::FetchHarvestDownload`](crate::ApiRequest::FetchHarvestDownload): the
    /// link, to open and never keep (its `Debug` is its name only).
    HarvestDownload {
        harvest_id: Snowflake,
        download: HarvestDownload,
    },
    /// [`ApiRequest::BulkDeleteMyMessages`](crate::ApiRequest::BulkDeleteMyMessages) was
    /// accepted (202); the result arrives later as a system DM.
    MessagesDeletionRequested,
    /// [`SettingsCommand::CollectDiagnostics`](crate::settings::SettingsCommand::CollectDiagnostics)
    /// (no request is made): the text `--debug-info` prints, `None` when this runtime cannot
    /// gather it (#1226). Its `Debug` leaves the text out.
    DiagnosticsCollected(Option<crate::settings::diagnostics::DiagnosticsText>),
    /// [`ApiRequest::PreloadMessages`](crate::ApiRequest::PreloadMessages): the request's
    /// `serial` (REST answers carry no request id) and the newest message of each DM it
    /// asked for (#1259).
    PreloadedMessages {
        serial: u64,
        messages: fluxer_proto::models::PreloadedMessages,
    },
    /// [`ApiRequest::CosmeticsCatalogue`](crate::ApiRequest::CosmeticsCatalogue): the
    /// instance banners and fonts (Member cosmetics plan, Task 20).
    CosmeticsCatalogue(fluxer_proto::models::CosmeticsCatalogue),
    /// [`ApiRequest::GuildNameplates`](crate::ApiRequest::GuildNameplates): the request's
    /// community (a REST answer carries no request id) and its banners.
    GuildNameplates {
        guild_id: Snowflake,
        nameplates: Vec<fluxer_proto::models::Nameplate>,
    },
    /// [`ApiRequest::SetMemberCosmetics`](crate::ApiRequest::SetMemberCosmetics): the
    /// user's member in that community as saved (Member cosmetics plan, Task 21). The
    /// member cache follows `GUILD_MEMBER_UPDATE`, as for every member write. `id`, as in
    /// every cosmetics write's answer, is the effect it answers, so the answer frees exactly
    /// its own write and a failure its own (whole-branch review of the cosmetics branch).
    MemberCosmeticsSaved {
        id: EffectId,
        guild_id: Snowflake,
        member: Box<GuildMember>,
    },
    /// [`ApiRequest::SetCosmeticsEverywhere`](crate::ApiRequest::SetCosmeticsEverywhere):
    /// how many communities the choice goes to and how many block it (Task 21).
    CosmeticsEverywhere {
        id: EffectId,
        accepted: fluxer_proto::models::EverywhereAccepted,
    },
    /// [`ApiRequest::CreateNameplate`](crate::ApiRequest::CreateNameplate): the new banner.
    NameplateCreated {
        id: EffectId,
        guild_id: Snowflake,
        nameplate: Box<fluxer_proto::models::Nameplate>,
    },
    /// [`ApiRequest::RenameNameplate`](crate::ApiRequest::RenameNameplate): the banner as
    /// renamed.
    NameplateRenamed {
        id: EffectId,
        guild_id: Snowflake,
        nameplate: Box<fluxer_proto::models::Nameplate>,
    },
    /// [`ApiRequest::DeleteNameplate`](crate::ApiRequest::DeleteNameplate) (204).
    NameplateDeleted {
        id: EffectId,
        guild_id: Snowflake,
        nameplate_id: Snowflake,
    },
    /// [`ApiRequest::ResetMemberCosmetics`](crate::ApiRequest::ResetMemberCosmetics) (204).
    MemberCosmeticsReset {
        id: EffectId,
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// [`ApiRequest::NameplateBlocklist`](crate::ApiRequest::NameplateBlocklist): the
    /// community's blocklist, with the fetch's effect id: an answer older than a save answered
    /// since is dropped (cosmetics re-check, finding 6).
    NameplateBlocklist {
        id: EffectId,
        guild_id: Snowflake,
        nameplate_ids: Vec<Snowflake>,
    },
    /// [`ApiRequest::SetNameplateBlocklist`](crate::ApiRequest::SetNameplateBlocklist): the
    /// blocklist as saved.
    NameplateBlocklistSaved {
        id: EffectId,
        guild_id: Snowflake,
        nameplate_ids: Vec<Snowflake>,
    },
    /// [`ApiRequest::OwnGameIcon`](crate::ApiRequest::OwnGameIcon): the stored icon of that
    /// app, `None` when the instance has none (yet) or answered 404. Its `Debug` names
    /// neither the id nor the hash.
    OwnGameIcon {
        /// The request's effect id: an answer to a request the store no longer waits for
        /// (from before a logout or a capability change) is dropped.
        id: crate::EffectId,
        app_id: crate::games::icons::SteamAppId,
        icon: Option<fluxer_proto::models::GameIcon>,
    },
    /// [`ApiRequest::PersonalNameplates`](crate::ApiRequest::PersonalNameplates): the user's
    /// own banners and limits. Its `Debug` names no banner.
    PersonalNameplates(fluxer_proto::models::PersonalNameplates),
    /// [`ApiRequest::UploadPersonalNameplate`](crate::ApiRequest::UploadPersonalNameplate):
    /// the new banner; `id` is the effect it answers, as for every cosmetics write.
    PersonalNameplateUploaded {
        id: EffectId,
        nameplate: fluxer_proto::models::PersonalNameplate,
    },
    /// [`ApiRequest::ReplacePersonalNameplate`](crate::ApiRequest::ReplacePersonalNameplate):
    /// the banner with its new picture.
    PersonalNameplateReplaced {
        id: EffectId,
        nameplate: fluxer_proto::models::PersonalNameplate,
    },
    /// [`ApiRequest::DeletePersonalNameplate`](crate::ApiRequest::DeletePersonalNameplate)
    /// (204).
    PersonalNameplateDeleted {
        id: EffectId,
        slot: u8,
    },
    /// [`ApiRequest::MyGuildCosmetics`](crate::ApiRequest::MyGuildCosmetics): the user's own
    /// choices in that community. It names its request: one sent before a save there is
    /// older than the save and is dropped.
    MyGuildCosmetics {
        id: EffectId,
        guild_id: Snowflake,
        cosmetics: fluxer_proto::models::MyGuildCosmetics,
    },
    /// [`ApiRequest::GuildTagCard`](crate::ApiRequest::GuildTagCard): the community's tag
    /// card.
    GuildTagCard {
        id: EffectId,
        guild_id: Snowflake,
        card: Box<fluxer_proto::models::GuildTagCard>,
    },
    /// [`ApiRequest::SetGuildTag`](crate::ApiRequest::SetGuildTag) or
    /// [`ApiRequest::RemoveGuildTag`](crate::ApiRequest::RemoveGuildTag) succeeded.
    GuildTagSaved {
        id: EffectId,
        guild_id: Snowflake,
    },
    /// [`ApiRequest::WearGuildTag`](crate::ApiRequest::WearGuildTag) succeeded: the tag the
    /// user now wears, as the answer says (`{"tag": UserTag | null}`); `None` when the answer
    /// could not be read (`USER_UPDATE` follows either way).
    GuildTagWorn {
        id: EffectId,
        tag: Option<Option<fluxer_proto::models::UserTag>>,
    },
    /// [`ApiRequest::OwnGuildTag`](crate::ApiRequest::OwnGuildTag): the tag the user chose
    /// (`{"tag": UserTag | null}`); `None` when the answer could not be read.
    OwnGuildTag {
        id: EffectId,
        tag: Option<Option<fluxer_proto::models::UserTag>>,
    },
    /// [`ApiRequest::UnreadCounts`](crate::ApiRequest::UnreadCounts): the counts of the
    /// channels the server counted. A channel asked for and missing is one the server does
    /// not count for this user (unknown, not viewable, a DM or a thread); it never says which.
    UnreadCounts(fluxer_proto::models::UnreadCountsResponse),
}

/// Something the user did. The UI emits these and nothing else.
#[derive(Clone, Debug)]
pub enum UserAction {
    /// Point the client at another instance. Only honoured while logged out.
    SetInstance(Url),
    SubmitLogin {
        /// An e-mail address or a username, depending on the instance.
        login: String,
        password: SecretString,
    },
    SubmitTotp {
        code: String,
    },
    /// "Need an account? Register" (#1349): the login screen shows the registration form.
    /// Only honoured while logged out; fetches the instance's discovery document first when
    /// it is not known, for its registration settings.
    OpenRegistration,
    /// An admin's registration link (#1550, `fluxer://register?registration_url=<code>`, or
    /// the web app's `/register?registration_url=<code>` link of the instance): the
    /// registration form, with the link's code, also on a closed instance. Only honoured while
    /// logged out, as [`UserAction::OpenRegistration`].
    OpenRegistrationLink(crate::registration::RegistrationLinkCode),
    /// "Already have an account? Sign in": back to the sign-in form; cancels a registration
    /// in progress.
    CloseRegistration,
    /// The registration form's "Create account". Boxed: the form is larger than the other
    /// actions.
    SubmitRegistration(Box<crate::registration::RegistrationForm>),
    /// The registration form's display name or username changed (#1351): the username
    /// helpers ask the instance for suggestions and the availability, after their delays.
    RegistrationNames {
        global_name: String,
        username: String,
    },
    /// "Forgot your password?" and its pages (#1350).
    Recovery(crate::recovery::RecoveryAction),
    /// "Sign in with your browser" and its waiting card (#1534).
    BrowserSignIn(crate::browser_signin::BrowserAction),
    /// The identifier-first sign-in: "Continue", the emailed code and the way back (official
    /// fluxer #4950).
    Identify(crate::identify::IdentifyAction),
    /// Log out; while a login is in progress, cancel it.
    Logout,
    /// Select a guild, or `None` for the DM list.
    SelectGuild(Option<Snowflake>),
    /// Open a guild without naming a channel (a click on its guild rail item, "Go to
    /// community"): it lands on its last channel, else its first viewable channel by
    /// position, as the original's guild route redirects (`GuildChannelRouter.tsx`) and as
    /// the guild keys do ([`NavAction::GuildSlot`]). The guild shown with a channel open
    /// stays as it is (#645).
    OpenGuild(Snowflake),
    SelectChannel(Snowflake),
    /// The message list of this channel was scrolled to its oldest loaded message.
    ScrolledToOldest(Snowflake),
    DraftChanged {
        channel_id: Snowflake,
        text: String,
    },
    /// Send the draft of this channel.
    SendDraft(Snowflake),
    /// Send a failed message again.
    RetrySend {
        nonce: String,
    },
    /// Mark this channel as read.
    MarkRead(Snowflake),
    ToggleMemberList,
    /// The sidebar was dragged to this width in logical pixels.
    SidebarResized(u16),
    WindowFocus(bool),
    /// The window was shown (`true`) or hidden, minimised (`false`): playing videos are
    /// held while it is hidden (Text chat 66). The shell sends it once per change (#420).
    WindowVisible(bool),
    /// Open the settings, on this tab or on the last one.
    OpenSettings(Option<SettingsTab>),
    CloseSettings,
    /// Open a link in the system browser.
    OpenUrl(Url),
    RegenerateStatusToken,
    SetStatusApiEnabled(bool),
    SetNotificationsEnabled(bool),
    /// Join a voice channel, or move to it from another one. `guild_id` is `None` for the
    /// call of a DM.
    JoinVoice {
        guild_id: Option<Snowflake>,
        channel_id: Snowflake,
    },
    /// Leave voice, or give up joining.
    LeaveVoice,
    /// "Try again" on a failed voice connection.
    RetryVoice,
    /// The answer to "Voice connection confirmation" (#1539), asked by a join while the user
    /// is in that channel on another device.
    ConfirmVoiceConnection(crate::voice::VoiceConnectionChoice),
    /// "Dismiss" on a failed voice connection.
    DismissVoiceError,
    /// The mute button. Unmuting while deafened undeafens too.
    ToggleSelfMute,
    /// The deafen button. Deafening mutes; undeafening restores the mute state from before.
    ToggleSelfDeaf,
    /// Set how loud another user is heard, in percent (0–200; more is taken as 200). Kept
    /// in the local settings.
    SetUserVolume {
        user_id: Snowflake,
        percent: u8,
    },
    /// Mute another user for this listener only, or stop doing so. Kept in the local
    /// settings.
    SetLocalMute {
        user_id: Snowflake,
        muted: bool,
    },
    /// "Watch" on a stream: watch it alone. Outside its channel, this joins (or moves to)
    /// the channel, carrying the key in the join's op 4.
    WatchStream(StreamKey),
    /// "Add stream": watch it besides the others. Outside its channel, as
    /// [`UserAction::WatchStream`].
    AddStream(StreamKey),
    /// "Stop watching" on one stream.
    StopWatching(StreamKey),
    /// Stop watching every stream.
    StopWatchingAll,
    /// The info mark of a video tile: open the stream details panel of that video, or close
    /// it when it is the one open (#1166).
    OpenStreamDetails(crate::voice::details::DetailsTarget),
    /// Close the stream details panel (a click beside it, Escape). Harmless when none is
    /// open.
    CloseStreamDetails,
    /// Set how loud a stream's sound is heard, in percent (0–200; more is taken as 200).
    /// Kept in the local settings.
    SetStreamVolume {
        key: StreamKey,
        percent: u8,
    },
    /// Mute a stream's sound for this listener, or stop doing so. Kept in the local
    /// settings.
    SetStreamMuted {
        key: StreamKey,
        muted: bool,
    },
    /// A stream's preview is shown outside the selected channel (the sidebar's hover card):
    /// fetch it unless a fresh one is there, and refresh it once more if it is still asked
    /// for when the minute is over.
    RequestStreamPreview(StreamKey),
    /// Open the screen-share picker: the in-app one (the capture backend lists the sources),
    /// or, where there is none, the system's own (the capture starts at once). With
    /// `switch` the share that runs changes its source ("Change stream").
    OpenScreenSharePicker {
        switch: bool,
    },
    /// Close the in-app picker without choosing.
    CloseScreenSharePicker,
    /// Open the picker with only its Devices content (Capture card spec §3): "Share a
    /// capture device…" in the screen-share menus of a desktop without the in-app picker.
    /// With `switch` the running share changes its source to the device picked. Lists the
    /// cameras again; opens no device.
    OpenDevicePicker {
        switch: bool,
    },
    /// "Select" on a device of the picker's Devices tab: open it for the card's preview
    /// (closing the one previewed before); `None` when the selection is left (another
    /// tab). Refused for the device that is the camera's.
    PreviewShareDevice(Option<DeviceId>),
    /// Share this source; in the switch picker, change the running share to it.
    StartScreenShare(SourceChoice),
    /// Capture another source for the running share, keeping its publication.
    ChangeScreenShareSource(SourceChoice),
    /// "Stop streaming".
    StopScreenShare,
    /// Mute the sound of this client's own share for its viewers, or stop doing so. Kept in
    /// the local settings (`mute_stream_audio`).
    SetMuteStreamAudio(bool),
    /// Change one of the voice settings. Kept in the local settings.
    SetVoiceSetting(VoiceSettingChange),
    /// List the sound server's nodes again for the stream settings menu's "Audio sources"
    /// submenu (opening the menu, "Refresh audio sources"). Nothing while an answer is
    /// outstanding.
    RefreshAudioSources,
    /// Choose the microphone. Kept in the local settings; while the device is missing the
    /// system default is used instead.
    SetInputDevice(DeviceId),
    /// Choose the speakers. As [`UserAction::SetInputDevice`].
    SetOutputDevice(DeviceId),
    /// Choose where every sound except the voices plays (#933, #1000: watched streams,
    /// chimes, the soundboard, media), "Sounds and streams output device": `None` for "Same
    /// as output device". Kept in the local settings; while the device is missing those
    /// sounds play on the output device.
    SetStreamOutputDevice(Option<DeviceId>),
    /// The push-to-talk key went down or up while the window has the focus. Key repeats
    /// may be sent as they come. Means nothing unless the transmit mode is push-to-talk.
    PttKey {
        down: bool,
    },
    /// Start the settings' microphone test: the microphone is looped to the output with
    /// the current capture configuration. Closing the settings ends it.
    StartMicTest,
    StopMicTest,
    /// The call button of a DM: start a call there and ring its recipients, if the server
    /// lets this user ring them.
    StartCall(Snowflake),
    /// "Accept" on the incoming call of this DM, or "Join call" on one already going.
    AcceptCall(Snowflake),
    /// "Decline" on the incoming call of this DM.
    DeclineCall(Snowflake),
    /// Hang up: leave the call of this DM and stop ringing those who have not answered.
    EndCall(Snowflake),
    /// The soundboard popout opened: the lists of sounds it shows are fetched, once each.
    OpenSoundboard,
    /// Community settings → Soundboard opened on this guild (`GuildSoundboardTab.tsx`'s
    /// `loadGuild(guildId, true)`): its list of sounds is fetched again, unless a fetch is
    /// on its way. The sounds already known stay shown meanwhile.
    LoadGuildSounds(Snowflake),
    /// Play a sound in the voice channel this client is in. `source_guild_id` is `None` for
    /// a default sound.
    PlaySound {
        sound_id: Snowflake,
        source_guild_id: Option<Snowflake>,
    },
    /// Star or unstar a sound, by its [`favourite_key`](crate::voice::favourite_key). Kept
    /// in the local settings.
    ToggleFavouriteSound(String),
    /// Upload a sound to a guild. Checked (name, size, format, room in the guild) before
    /// anything is sent; the outcome is in `voice.soundboard.upload`.
    UploadSound {
        guild_id: Snowflake,
        name: String,
        bytes: SoundBytes,
        /// 0 to 1.
        volume: f64,
        emoji: Option<SoundEmoji>,
    },
    RenameSound {
        guild_id: Snowflake,
        sound_id: Snowflake,
        name: String,
    },
    /// Save the edit dialog of a sound (`GuildSoundboardSoundModal.tsx`, mode `edit`): only
    /// what differs from the stored sound is sent, nothing when nothing does. The name is
    /// checked as for an upload; the outcome is in `voice.soundboard.edit`.
    EditSound {
        guild_id: Snowflake,
        sound_id: Snowflake,
        name: String,
        /// 0 to 1.
        volume: f64,
        /// `None` removes the sound's emoji.
        emoji: Option<SoundEmoji>,
    },
    /// Audition a sound on this client only (`SoundboardPlaybackEngine.preview`): in or out
    /// of a call, whatever "Play soundboard sounds" and the listener mutes say. `guild_id`
    /// is `None` for a default sound; `volume` (0 to 1) replaces the sound's own, as the
    /// edit dialog's slider does. One preview plays at a time.
    PreviewSound {
        guild_id: Option<Snowflake>,
        sound_id: Snowflake,
        volume: Option<f64>,
    },
    /// Audition a file that is not uploaded yet (the trimmer's "Play selection", the edit
    /// dialog's "Preview" of a picked file), at `volume` (0 to 1) × the soundboard volume ×
    /// the output volume. Replaces the preview playing.
    PreviewLocalSound {
        bytes: SoundBytes,
        content_type: String,
        volume: f64,
    },
    /// Stop the preview, playing or still being fetched.
    StopPreview,
    DeleteSound {
        guild_id: Snowflake,
        sound_id: Snowflake,
    },
    /// Stop or start hearing another user's soundboard sounds. Kept in the local settings.
    SetSoundboardMute {
        user_id: Snowflake,
        muted: bool,
    },
    /// Load the user's entrance-sound library (the settings page opening): once per
    /// session, again only after a failed load.
    LoadEntranceSounds,
    /// Play `sound_id` when joining a voice channel of `scope`, or with `None` clear the
    /// scope's own selection (it then falls back to a wider scope).
    SetEntranceSound {
        scope: EntranceSoundScope,
        sound_id: Option<Snowflake>,
    },
    /// Add a sound (already trimmed) to the entrance-sound library and select it for
    /// `select_for` once it is there (`useEntranceSound.uploadTrimmedResult`). An empty
    /// name becomes "Entrance sound".
    UploadEntranceSound {
        name: String,
        bytes: SoundBytes,
        select_for: EntranceSoundScope,
    },
    RenameEntranceSound {
        sound_id: Snowflake,
        name: String,
    },
    /// Delete a sound from the library; every selection of it goes with it.
    DeleteEntranceSound(Snowflake),
    /// Audition a library sound on this client, at the output volume only
    /// (`EntranceSoundPlaybackEngine.playPreview`).
    PreviewEntranceSound(Snowflake),
    /// Stop or start hearing another user's entrance sound. Kept in the local settings.
    SetEntranceListenerMute {
        user_id: Snowflake,
        muted: bool,
    },
    /// How loud another user's entrance sound plays, 0 to 200 %. Kept in the local
    /// settings.
    SetEntranceListenerVolume {
        user_id: Snowflake,
        percent: u8,
    },
    /// Community mute: mute a member in every voice channel of the guild, or stop doing so.
    /// Needs `MUTE_MEMBERS`; the server checks it.
    ServerMute {
        guild_id: Snowflake,
        user_id: Snowflake,
        muted: bool,
    },
    /// Community deafen. Needs `DEAFEN_MEMBERS`; the server checks it.
    ServerDeafen {
        guild_id: Snowflake,
        user_id: Snowflake,
        deafened: bool,
    },
    /// Disconnect a member from voice: the one connection, or with `None` the member as a
    /// whole. Needs `MOVE_MEMBERS`; the server checks it.
    DisconnectUser {
        guild_id: Snowflake,
        user_id: Snowflake,
        connection_id: Option<String>,
    },
    /// Move a member's connection (or with `None` the member) to another voice channel of
    /// the guild. Needs `MOVE_MEMBERS`; the server checks it.
    MoveUser {
        guild_id: Snowflake,
        user_id: Snowflake,
        connection_id: Option<String>,
        channel_id: Snowflake,
    },
    /// A user was clicked: open their profile popout next to `anchor`, seen from `guild_id`
    /// (the guild of the surface, `None` in DMs). The same user and guild again closes it.
    OpenProfile {
        user_id: Snowflake,
        guild_id: Option<Snowflake>,
        anchor: ProfileAnchor,
    },
    /// Close the profile popout: Escape, a click outside it.
    CloseProfile,
    /// "Message" in a profile or a menu: open the DM with this user, creating it if need
    /// be. A blocked user's ("Open DM") asks first unless `confirmed`
    /// (`Confirm::OpenBlockedDm`, Daily use 18; no Shift bypass).
    MessageUser {
        user_id: Snowflake,
        confirmed: bool,
    },

    // Text chat (Text chat spec §6.2). Text chat 10 lands them; Text chat 11–19 give them
    // their behaviour.
    /// The composer's text or cursor changed. `cursor` is a byte offset into `text`.
    ComposerEdited {
        channel_id: Snowflake,
        text: String,
        cursor: usize,
    },
    /// The composer's own text box changed while a message of the channel is edited inline
    /// (#400): the draft's text, not the edit's, which `ComposerEdited` changes meanwhile.
    /// Announces no typing. Outside an edit it is `ComposerEdited`.
    DraftEdited {
        channel_id: Snowflake,
        text: String,
        cursor: usize,
    },
    /// A move in the autocomplete popup.
    ComposerAutocomplete(AutocompleteAction),
    /// Escape in the composer of this channel: closes, in order, the inline edit, the
    /// pending sticker, the attachments and the reply (spec §3.2).
    ComposerEscape(Snowflake),
    /// Reply to a message of `channel_id`, in that channel's composer: the selected
    /// channel's, or the thread's in the side panel (#621). `mention` is the "@ On" toggle's
    /// start state (Shift-click turns it off, as the toggle does).
    StartReply {
        channel_id: Snowflake,
        message_id: Snowflake,
        mention: bool,
    },
    /// The reply bar's "@ On" in this channel's composer; asks first
    /// ([`Confirm::ReplyMention`](crate::chat::Confirm::ReplyMention)) when the author wants
    /// the sender warned.
    ToggleReplyMention(Snowflake),
    /// The reply bar's "x" in this channel's composer.
    CancelReply(Snowflake),
    /// Edit a message of `channel_id` inline, in that channel's composer: the selected
    /// channel's, or the thread's in the side panel (#616).
    StartEdit {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// Up on the empty composer of this channel: edit the last own editable message.
    EditLastMessage(Snowflake),
    /// Enter in the inline edit box of this channel's composer.
    SaveEdit(Snowflake),
    /// Escape (or "cancel") in the inline edit box of this channel's composer.
    CancelEdit(Snowflake),
    /// The answer to the `@everyone` confirm: send, or go back to the draft.
    ConfirmEveryone(bool),
    /// "Send anyway" in the token warning: what it holds goes on, once. `CloseConfirm` goes
    /// back to the draft.
    ConfirmAuthToken,
    /// "Ignore preference" in the reply mention warning: the reply takes the mention the user
    /// chose; nothing is sent. `CloseConfirm` leaves the reply as it was.
    ConfirmReplyMention,
    /// Attach files to a channel's composer (after a drop or a paste).
    AddFiles {
        channel_id: Snowflake,
        files: Vec<FileRef>,
    },
    OpenFileDialog(FileDialog),
    RemoveAttachment {
        channel_id: Snowflake,
        index: usize,
    },
    /// Drag in the upload tray.
    MoveAttachment {
        channel_id: Snowflake,
        from: usize,
        to: usize,
    },
    SetAttachmentSpoiler {
        channel_id: Snowflake,
        index: usize,
        spoiler: bool,
    },
    /// "Save" in the attachment edit modal.
    EditAttachment {
        channel_id: Snowflake,
        index: usize,
        filename: String,
        description: Option<String>,
        spoiler: bool,
    },
    /// The pasted text is over the message limit: it becomes `message.txt`.
    PasteLongText {
        channel_id: Snowflake,
    },
    /// The modal saying why files were not added was closed: forget the refusal.
    DismissUploadRefusal,
    /// "Cancel upload" on a pending message.
    CancelUpload {
        nonce: String,
    },
    /// Click on a reaction pill, or pick from the reaction picker.
    ToggleReaction {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
    },
    /// Remove one reaction: the user's own (`None`) or another user's (moderators).
    RemoveReaction {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
        user_id: Option<Snowflake>,
    },
    /// "Remove reactions" for one emoji, or with `None` "Remove all reactions".
    RemoveAllReactions {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: Option<ReactionEmoji>,
    },
    /// "View reactions" on this emoji.
    OpenReactors {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
    },
    LoadMoreReactors,
    /// A reaction pill's tooltip opened: the first reactors are fetched for its names
    /// (`ReactionTooltip.tsx`, `getReactions(…, {limit: 3})`) unless they are on their way or
    /// known for the reaction's current count.
    OpenReactionTooltip {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
    },
    /// "Post" in the poll form: a message with only the poll, answering the composer's reply.
    SendPoll {
        channel_id: Snowflake,
        poll: Box<PollCreate>,
    },
    /// The user votes for exactly `answers`; none is "Remove vote".
    VotePoll {
        channel_id: Snowflake,
        message_id: Snowflake,
        answers: Vec<u32>,
    },
    /// "End poll" on the user's own poll: asks first
    /// ([`Confirm::EndPoll`](crate::chat::Confirm::EndPoll)) unless `confirmed`.
    EndPoll {
        channel_id: Snowflake,
        message_id: Snowflake,
        confirmed: bool,
    },
    /// The voter list, showing who voted for `answer`.
    OpenPollVoters {
        channel_id: Snowflake,
        message_id: Snowflake,
        answer: u32,
    },
    LoadMorePollVoters,
    ClosePollVoters,
    /// An emoji was picked; `keep_open` is Shift.
    PickEmoji {
        target: PickTarget,
        emoji: EmojiRef,
        keep_open: bool,
    },
    PickSticker {
        channel_id: Snowflake,
        sticker_id: Snowflake,
    },
    PickMeme {
        channel_id: Snowflake,
        meme_id: Snowflake,
    },
    /// A GIF was picked; `shift` inserts its URL instead of sending it.
    PickGif {
        channel_id: Snowflake,
        gif_id: String,
        shift: bool,
    },
    ToggleFavoriteEmoji(EmojiRef),
    /// Fold or unfold a section of the emoji picker, by its id
    /// ([`EmojiSection::id`](crate::chat::expressions::EmojiSection::id), #414). Synced.
    ToggleEmojiSection(String),
    /// Fold or unfold a section of the sticker picker, by its id
    /// ([`FREQUENT_STICKERS_SECTION`](crate::chat::expressions::FREQUENT_STICKERS_SECTION) or a
    /// guild's id, #414). Synced.
    ToggleStickerSection(String),
    ToggleFavoriteGif(GifRef),
    SetSkinTone(SkinTone),
    /// The GIF picker's search text changed.
    GifSearch(String),
    OpenGifView(GifView),
    /// "Delete message"; without `confirmed` (and without Shift) it asks first.
    DeleteMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
        confirmed: bool,
    },
    /// Pin (`pin`) or unpin; without `confirmed` it asks first.
    PinMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
        pin: bool,
        confirmed: bool,
    },
    SuppressEmbeds {
        channel_id: Snowflake,
        message_id: Snowflake,
        confirmed: bool,
    },
    MarkUnread {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// Copy something of the message `.2` in channel `.1`.
    CopyMessage(CopyWhat, Snowflake, Snowflake),
    ToggleBookmark {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// The bookmark action of a message came into view: ask the server whether it is
    /// bookmarked, if that is not known or stale.
    RefreshBookmark {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// Forward a message to up to 5 channels, with an optional comment.
    Forward {
        channel_id: Snowflake,
        message_id: Snowflake,
        destinations: Vec<Snowflake>,
        comment: String,
    },
    JumpToMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// "Jump to present" in this channel.
    JumpToPresent(Snowflake),
    /// The message list of this channel reached, or left, its newest message.
    ViewportAtBottom {
        channel_id: Snowflake,
        at_bottom: bool,
    },
    OpenPins(Snowflake),
    ClosePins,
    LoadMorePins,
    Search(SearchAction),
    OpenInbox(InboxTab),
    /// Close the inbox popout (Escape, a click outside it).
    CloseInbox,
    /// "Cancel" on a message confirm ([`Confirm`](crate::chat::Confirm) other than
    /// `Everyone`, which `ConfirmEveryone` answers).
    CloseConfirm,
    /// Show a thread in the side panel.
    OpenThread(Snowflake),
    CloseThread,
    /// Start a thread from a message, or (`None`) in the channel; `private` (in a text
    /// channel, not from a message) starts a private thread (type 12, #478). A `starter`
    /// that is not empty is sent into the thread once it is created (#392).
    CreateThread {
        channel_id: Snowflake,
        message_id: Option<Snowflake>,
        name: String,
        private: bool,
        starter: crate::chat::threads::ThreadStarter,
    },
    /// The files of the create pane's starter message in `parent` are now `files` (one
    /// removed or moved, or all dropped; #392).
    SetThreadStarterFiles {
        parent: Snowflake,
        files: Vec<crate::chat::FileRef>,
    },
    /// The inbox's open tab was scrolled near its end: its next page (#395).
    LoadMoreInbox,
    Favorites(Box<crate::chat::favorites::Action>),
    /// The X of a recent mention: "Remove mention" (`DELETE /users/@me/mentions/{mid}`,
    /// #395).
    RemoveRecentMention(Snowflake),
    /// One recipient opens a DM, several a group DM.
    CreateDm {
        recipients: Vec<Snowflake>,
    },
    /// Rename a group DM (`None` leaves the name), change its icon (`Some(None)` removes it).
    EditGroupDm {
        channel_id: Snowflake,
        name: Option<String>,
        icon: Option<Option<FileRef>>,
    },
    AddRecipients {
        channel_id: Snowflake,
        users: Vec<Snowflake>,
    },
    RemoveRecipient {
        channel_id: Snowflake,
        user_id: Snowflake,
    },
    /// Close a DM, or leave a group DM. From the DM menu it asks first unless `confirmed`
    /// (`Confirm::CloseDm`, Daily use 18; no Shift bypass).
    CloseDm {
        channel_id: Snowflake,
        confirmed: bool,
    },
    /// Open the "Select friends" modal: for a new DM or group (`None`), or to add friends to
    /// this group DM. Nobody is selected.
    OpenFriendPicker(Option<Snowflake>),
    /// Select a friend in the "Select friends" modal, or unselect them.
    ToggleFriendPick(Snowflake),
    CloseFriendPicker,
    SetChatSetting(ChatSettingChange),
    /// Play an audio attachment inline (one at a time).
    PlayAttachment {
        message_id: Snowflake,
        attachment_id: Snowflake,
    },
    /// Pause the attachment playing; `PlayAttachment` on it resumes it (#576).
    PauseAttachment,
    /// Close the attachment playing or paused.
    StopAttachment,
    /// "Download": the save dialog, then the download.
    SaveAttachment {
        url: String,
        filename: String,
    },
    /// A text or code attachment's preview is shown: fetch its text once (#377,
    /// [`crate::chat::text_previews`]).
    LoadTextPreview {
        attachment_id: Snowflake,
        url: String,
    },
    /// The expand button of a text attachment's preview: up to 100 lines, or back to 6.
    ToggleTextPreview(Snowflake),
    /// The copy button of a text attachment's preview: its whole text to the clipboard
    /// (#377).
    CopyTextPreview(Snowflake),
    /// "Wrap text" of a text preview's "More options" menu: long lines wrap in every
    /// preview, or scroll sideways again (`TextualPreview.toggleWrapText`, #377).
    ToggleTextPreviewWrap,
    /// Open the lightbox on the `index`th media item of a message.
    OpenMedia {
        channel_id: Snowflake,
        message_id: Snowflake,
        index: usize,
    },
    /// Open the lightbox on the `index`th item of the `embed_index`th embed of a message: of
    /// its gallery, else its own picture or GIFV (`chat::media::embed_items`, #319, #475).
    OpenEmbedMedia {
        channel_id: Snowflake,
        message_id: Snowflake,
        embed_index: usize,
        index: usize,
    },
    CloseMedia,
    /// Play a video: open its player, or resume it; an ended one starts over (the replay
    /// button).
    PlayVideo(VideoTarget),
    PauseVideo(PlayerId),
    /// Seek to a time, clamped to the duration.
    SeekVideo {
        id: PlayerId,
        to: std::time::Duration,
    },
    /// Seek by `delta` milliseconds (J/L, the arrows).
    SeekVideoBy {
        id: PlayerId,
        delta: i64,
    },
    /// Seek to a share of the duration, 0 to 100 (the digit keys).
    SeekVideoPercent {
        id: PlayerId,
        percent: u8,
    },
    /// The media volume, 0 to 1, for every player; 0 mutes.
    SetMediaVolume(f32),
    /// Mute or unmute every player; unmuting at volume 0 goes back to the last volume.
    ToggleMediaMute,
    /// The next playback rate (1, 1.5, 2, 0.75).
    CycleVideoRate(PlayerId),
    ToggleVideoFullscreen(PlayerId),
    CloseVideo(PlayerId),
    /// A GIFV came into view, left it, or was hovered: `url` is the one its embed carries.
    GifvView {
        target: VideoTarget,
        url: String,
        visible: bool,
        hovered: bool,
    },
    /// The update button, the Updates settings and the update modals (Text chat 71).
    Update(UpdateAction),

    // Channel types (Text chat plan, Phase 5; spec §18). Text chat 38 lands them and gives
    // the thread opening and the links their behaviour; Text chat 39 and 40 the others.
    /// "Open in full view", a sidebar thread row: the thread becomes the selected channel.
    /// A thread the store does not know is fetched first.
    OpenThreadFull(Snowflake),
    /// The thread browser of this channel.
    OpenThreadBrowser(Snowflake),
    CloseThreadBrowser,
    ThreadBrowser(ThreadBrowserAction),
    EditThread {
        thread_id: Snowflake,
        edit: ThreadEdit,
    },
    /// "Delete thread"; without `confirmed` it asks first.
    DeleteThread {
        thread_id: Snowflake,
        confirmed: bool,
    },
    JoinThread(Snowflake),
    /// "Leave thread"; a private thread asks first unless `confirmed`.
    LeaveThread {
        thread_id: Snowflake,
        confirmed: bool,
    },
    RemoveThreadMember {
        thread_id: Snowflake,
        user_id: Snowflake,
    },
    SetThreadNotifications {
        thread_id: Snowflake,
        level: ThreadNotifyLevel,
    },
    /// The "Thread members" popout of this thread opened, or (`None`) closed (Text chat 44):
    /// its member list is subscribed with op 14 `thread_member_lists` while it is open.
    ThreadMembers(Option<Snowflake>),
    /// "Mute thread" / "Unmute thread" (Text chat 40): until unmuted.
    MuteThread {
        thread_id: Snowflake,
        muted: bool,
    },
    Forum(ForumAction),
    /// "Publish" an announcement message; without `confirmed` (and without Shift) it asks
    /// first.
    Crosspost {
        channel_id: Snowflake,
        message_id: Snowflake,
        confirmed: bool,
    },
    /// Close the "publish your message" nudge; `forever` is "Don't show again".
    DismissCrosspostNudge {
        forever: bool,
    },
    /// "Follow" an announcement channel into `target_channel_id`.
    FollowChannel {
        channel_id: Snowflake,
        target_channel_id: Snowflake,
    },
    /// Open an external link: at once when its host is trusted, else behind the warning
    /// (`app.chat.link_warning`).
    OpenExternal {
        url: String,
    },
    /// "Visit site" in the external-link warning; `trust_host` is the "Always trust" box.
    ConfirmExternal {
        trust_host: bool,
    },
    /// "Cancel" in the external-link warning.
    CancelExternal,
    /// "Purge personal notes"; without `confirmed` it asks first.
    PurgeNotes {
        confirmed: bool,
    },

    // Daily use (Daily use plan, Task 11a; spec §3). They do nothing until the task named
    // in each gives them their behaviour.
    /// Mute a guild, category, channel or DM for `duration` (Daily use 12).
    Mute(MuteTarget, MuteDuration),
    Unmute(MuteTarget),
    /// A change in the "Notification settings" modal of a guild (or of `@me`), debounced
    /// 3 s with the others (Daily use 12).
    SetGuildNotifications {
        guild: GuildKey,
        change: GuildNotifChange,
    },
    /// "Hide muted channels" of a guild (Daily use 13, 17).
    SetHideMutedChannels {
        guild_id: Snowflake,
        hide: bool,
    },
    /// "Mark as read" on a category: every channel in it (Daily use 17).
    MarkCategoryRead(Snowflake),
    /// "Mark as read" on a guild: every unread channel and thread of it (Daily use 17).
    MarkGuildRead(Snowflake),
    /// Choose a status, until changed (`None`) or for a while (Daily use 14).
    SetStatus {
        status: UserStatus,
        duration: Option<StatusDuration>,
    },
    /// "Update my status" in the custom status modal, or with `None` clear it (Daily use 14).
    SetCustomStatus(Option<CustomStatusDraft>),
    /// The user area's status popout opened (Daily use 14, 32).
    OpenStatusPopout,
    CloseStatusPopout,
    /// A relationship action from one of the surfaces of spec §3.5; whether it asks first,
    /// and whether Shift may send `confirmed: true`, depends on the action and the surface
    /// (Daily use 15).
    Friend {
        action: FriendAction,
        surface: FriendSurface,
        confirmed: bool,
    },
    /// Open the friends page on this tab (Daily use 15).
    OpenFriends(FriendsTab),
    /// The friends page's search text changed.
    FriendsSearch(String),
    /// Invite links, cards and the invite modal (Daily use 16a, 16b).
    Invite(InviteAction),
    /// "Create or join a community" (Daily use 16b).
    AddGuild(AddGuildAction),
    /// "Create channel" and "Create category" (#663).
    ChannelCreate(ChannelCreateAction),
    /// "Leave community"; without `confirmed` it asks first, no Shift bypass (Daily use 16b).
    LeaveGuild {
        guild_id: Snowflake,
        confirmed: bool,
    },
    /// "Leave group", silently or not; without `confirmed` it asks first, no Shift bypass
    /// (Daily use 15).
    LeaveGroup {
        channel_id: Snowflake,
        silent: bool,
        confirmed: bool,
    },
    /// "Pin DM" (`pin`) / "Unpin DM" (Daily use 18).
    PinDm {
        channel_id: Snowflake,
        pin: bool,
    },
    /// "Copy … ID" of the menus (Daily use 17, 18).
    CopyId(IdKind, Snowflake),
    /// "Copy username" of the full profile's "More" menu (#629): the user's tag as the
    /// profile shows it (`displayUser.tag`).
    CopyUsername(Snowflake),
    /// "Debug user", "Debug member", "Debug channel", "Debug community" (developer mode):
    /// open the record's debug dialog ([`crate::record_debug`], #1243).
    OpenRecordDebug(crate::record_debug::RecordDebug),
    /// The debug dialog's X, its backdrop or Escape.
    CloseRecordDebug,
    /// "Copy channel link" (Daily use 17).
    CopyChannelLink(Snowflake),
    /// "Copy link" of a link channel: its URL (Daily use 17).
    CopyLinkChannelUrl(Snowflake),
    CopyEmojiUrl(Snowflake, bool),
    /// "Notification settings" of the channel and guild menus: open the guild's
    /// notification settings modal (Daily use 17). The modal is view state of `flaxative-ui`
    /// (Daily use 30), which opens it on this action; the store does nothing with it.
    OpenNotificationSettings {
        guild_id: Snowflake,
    },
    /// "Follow channel" of an announcement channel's menu: open the follow modal (Daily use
    /// 17). The modal is view state of `flaxative-ui` (Text chat 48), which opens it on this
    /// action; the store does nothing with it.
    OpenFollowChannel {
        channel_id: Snowflake,
    },
    /// Collapse or expand a category, synced as its override's `collapsed` (Daily use 17).
    ToggleCategory {
        channel_id: Snowflake,
    },
    /// "Collapse all categories" (`collapse`) / "Expand all categories" (Daily use 17).
    CollapseAllCategories {
        guild_id: Snowflake,
        collapse: bool,
    },
    /// "Hide muted channels by default", and with `apply_to_all` set it on every guild too
    /// (Daily use 22c).
    SetDefaultHideMutedChannels {
        hide: bool,
        apply_to_all: bool,
    },
    /// The quick switcher (Daily use 19).
    Switcher(SwitcherAction),
    /// A navigation keybind (Daily use 20).
    Navigate(NavAction),
    /// The report flow (Daily use 23).
    Report(ReportAction),
    /// Open the full profile modal on `tab` (Daily use 23).
    OpenProfileModal {
        user_id: Snowflake,
        guild_id: Option<Snowflake>,
        tab: ProfileTab,
    },
    CloseProfileModal,
    /// The full profile's "View global profile" (`true`) or "View community profile"
    /// (`false`, #629): which of the open profile's two to show.
    ShowGlobalProfile(bool),
    /// "Add note" (#629): the full profile on its Overview, its note taking the keyboard
    /// (`openUserProfile(id, undefined, true)`).
    AddNote {
        user_id: Snowflake,
    },
    /// The note of a profile was edited (saved on blur, Daily use 23).
    SaveNote {
        user_id: Snowflake,
        note: String,
    },
    /// "Delete attachment" (author only); without `confirmed` (and without Shift) it asks
    /// first (Daily use 22a).
    DeleteAttachment {
        channel_id: Snowflake,
        message_id: Snowflake,
        attachment_id: Snowflake,
        confirmed: bool,
    },
    /// Add an attachment or embed to saved media, or remove it when it is there
    /// (Daily use 22a).
    FavoriteAttachment {
        channel_id: Snowflake,
        message_id: Snowflake,
        media: MediaItem,
        name: String,
        alt_text: Option<String>,
        tags: Vec<String>,
    },
    /// "Copy media to clipboard" (Daily use 22a).
    CopyAttachmentImage {
        channel_id: Snowflake,
        message_id: Snowflake,
        media: MediaItem,
    },
    /// "Forward media": one attachment or embed to up to 5 channels (Daily use 22a).
    ForwardAttachment {
        channel_id: Snowflake,
        message_id: Snowflake,
        media: MediaItem,
        destinations: Vec<Snowflake>,
        comment: String,
    },
    /// "Mention", or Shift+click on a name: insert `@name` in the composer (Daily use 18):
    /// `channel_id`'s, the composer in use (the thread side panel's, #621), or with `None`
    /// the selected channel's.
    MentionUser {
        user_id: Snowflake,
        channel_id: Option<Snowflake>,
    },
    /// A desktop notification was clicked (Daily use 24).
    NotificationClicked {
        channel_id: Snowflake,
        message_id: Snowflake,
        scope: Option<crate::NotificationScope>,
    },
    /// Seek an audio attachment to a share of its length, 0 to 1 (Daily use 25).
    SeekAttachment {
        message_id: Snowflake,
        attachment_id: Snowflake,
        fraction: f32,
    },
    /// The playback rate button of an audio attachment (Daily use 25).
    CycleAttachmentRate {
        message_id: Snowflake,
        attachment_id: Snowflake,
    },
    /// Close the modal of a failed member moderation (Daily use 21).
    DismissModerationFailure,
    /// The row of a group of messages from blocked users was clicked (Daily use 22b): reveal
    /// the group that holds `message_id` (the row's first message), or hide the channel's
    /// revealed group with `None` — the original's `revealMessage(channelId, messageId)`
    /// (`BlockedMessageGroups.tsx:135-166`).
    RevealBlockedGroup {
        channel_id: Snowflake,
        message_id: Option<Snowflake>,
    },

    /// Server administration (Server administration plan, Task 9a; spec §4). The tasks of
    /// its Phase 1 give each action its behaviour; until then they do nothing.
    Admin(AdminAction),

    /// The desktop shell (Desktop shell plan, Task 6; spec §5.1): its settings, the tray,
    /// the window, links, keybinds. The tasks of its Phase 1 give each group its behaviour.
    Shell(ShellAction),

    /// The camera (Camera spec §5.3): on, off, the preview, the device, which remote
    /// cameras are shown. Camera plan Tasks 7 and 8 give each action its behaviour.
    Camera(CameraAction),

    /// The in-game voice overlay (Overlay spec §5.1): its settings, the "Toggle voice
    /// overlay" shortcut, the preview.
    Overlay(OverlayAction),

    /// Settings → Profile: the form, its bar and the username modal (Profile plan, Task 3;
    /// spec §6.1). Tasks 5 and 6 give each action its behaviour.
    Profile(ProfileAction),

    /// Fetch the profile of `user_id` seen from `guild_id` into the cache the popout reads,
    /// without opening anything: the cached answer stands, one on its way is not asked twice
    /// (Profile plan, Task 9: the preview of Settings → Profile asks for the own profile
    /// when the tab opens, spec §8 "The preview").
    FetchProfile {
        user_id: Snowflake,
        guild_id: Option<Snowflake>,
    },
    /// The pointer entered (`hovered`) or left a profile trigger (a member row, a message
    /// author): resting on it for [`PROFILE_HOVER_PRELOAD`](crate::profiles::PROFILE_HOVER_PRELOAD)
    /// fetches the profile (`useUserProfileHoverPreload.ts`, #218).
    HoverProfile {
        user_id: Snowflake,
        guild_id: Option<Snowflake>,
        hovered: bool,
    },

    /// Game activity (Game activity spec §9.2, §9.3, §7): its settings, the hidden and
    /// added games, the "Add a game" dialog, the one-time notice.
    Games(GamesAction),

    /// "Stream <game>": the button, the tray entry, the shortcut, the own line's menu
    /// (spec §10). Game activity plan Task 14 gives it its behaviour; until then it does
    /// nothing.
    QuickShareGame,

    /// The user settings pages (Settings plan Task 5; spec §5): a change of the account's
    /// settings or synced preferences through the write queue, a machine-local setting.
    /// Later tasks append their pages' actions to [`SettingsAction`].
    Settings(SettingsAction),

    /// "Copy image link" (and its GIF, video, audio rows) of the media context menu
    /// (#1211, `copyMediaLinkToClipboard`): the original's URL on the clipboard, "Link copied
    /// to clipboard".
    CopyMediaLink {
        channel_id: Snowflake,
        message_id: Snowflake,
        media: MediaItem,
    },

    /// The system's reduced-motion setting as the shell read it (`None`: nothing answers),
    /// at start and each time the window takes the focus (#1228): the store's GIFV playback
    /// follows the same motion rule as the views (`settings_pages::motion`).
    SystemReducedMotion(Option<bool>),

    /// The pointer entered (`hovered`) or left a channel's row in the sidebar or the DM
    /// list, a sidebar thread row, or a guild icon (for the channel a click on it would
    /// open, #1323). A rest of 220 ms loads the channel's newest page, once, as the
    /// original's `useChannelHoverPreload` (#1259).
    HoverChannelRow {
        channel_id: Snowflake,
        hovered: bool,
    },

    /// "Show member name styles" (Accessibility → Visual; member cosmetics plan Task 23,
    /// Decision 9): the machine-local `[accessibility] show_member_name_styles`, written to
    /// `settings.toml` at once, as
    /// [`LocalChange::ShowMemberNameStyles`](crate::settings::LocalChange::ShowMemberNameStyles).
    SetShowMemberNameStyles(bool),

    /// "Show community tags" (Accessibility → Visual; #1530): the machine-local
    /// `[accessibility] show_community_tags`, written to `settings.toml` at once, as
    /// [`LocalChange::ShowCommunityTags`](crate::settings::LocalChange::ShowCommunityTags).
    SetShowCommunityTags(bool),

    /// Community tags (#1530): the tag card, the worn tag, a community's tag.
    GuildTags(crate::guild_tags::GuildTagAction),

    /// The banner and font picker opened for a community (Member cosmetics plan, Task 20,
    /// Decision 10): the instance catalogue is fetched again, and the banner list of each of
    /// the account's communities not yet known, in rail order, at most four at a time. Does
    /// nothing while the account's server has no member cosmetics.
    OpenCosmeticsPicker(Snowflake),

    /// Save the picker's choice for one community: `PUT /guilds/{id}/members/@me/cosmetics`
    /// (Member cosmetics plan, Task 21). The outcome is in
    /// [`Cosmetics::picker`](crate::cosmetics::Cosmetics::picker). Does nothing while the
    /// account's server has no member cosmetics, or in a community the account is not in.
    SaveCosmetics {
        guild: Snowflake,
        choice: fluxer_proto::models::SetCosmetics,
    },
    /// "Use in all communities": the same choice in every community the user is in
    /// (`PUT /users/@me/cosmetics/everywhere`, Task 21). The outcome is in
    /// [`Cosmetics::picker`](crate::cosmetics::Cosmetics::picker) and
    /// [`Cosmetics::everywhere`](crate::cosmetics::Cosmetics::everywhere).
    CosmeticsEverywhere(fluxer_proto::models::SetCosmetics),
    /// Upload a banner to a community's Banners tab (Task 21): checked (permission, name,
    /// format, size) before anything is sent; a refusal is in
    /// [`Cosmetics::banners_error`](crate::cosmetics::Cosmetics::banners_error).
    UploadNameplate {
        guild: Snowflake,
        name: String,
        file: FileRef,
    },
    /// Rename one of a community's banners (Task 21), with the creator's
    /// `CREATE_EXPRESSIONS` or `MANAGE_EXPRESSIONS`.
    RenameNameplate {
        guild: Snowflake,
        id: Snowflake,
        name: String,
    },
    /// Delete one of a community's banners (Task 21), as for a rename.
    DeleteNameplate {
        guild: Snowflake,
        id: Snowflake,
    },
    /// "Reset banner and font" on a member (Task 21), with `MANAGE_NICKNAMES`.
    ResetMemberCosmetics {
        guild: Snowflake,
        user: Snowflake,
    },
    /// "Block this banner here" (Task 21), with `MANAGE_GUILD`: the banner is added to the
    /// community's blocklist, which is then saved whole (fetched first when not known).
    BlockNameplateHere {
        guild: Snowflake,
        nameplate: Snowflake,
    },
    /// Save a community's whole blocklist, "Banners from other communities" (Task 21),
    /// with `MANAGE_GUILD`.
    SetNameplateBlocklist {
        guild: Snowflake,
        ids: Vec<Snowflake>,
    },
    /// Forget the refusals shown for `guild`, its Banners tab's
    /// ([`Cosmetics::banners_error`](crate::cosmetics::Cosmetics::banners_error)) and its
    /// moderation's ([`Cosmetics::moderation_error`](crate::cosmetics::Cosmetics::moderation_error)):
    /// the Banners tab's upload or rename form was cancelled. Sends nothing. Opening the
    /// community's settings or selecting one of their tabs does the same by itself.
    DismissCosmeticsErrors {
        guild: Snowflake,
    },

    /// The "Your banner" card showed (personal name banners client plan, Task 4): the user's
    /// own banners and limits are fetched (`GET /users/@me/nameplates`) unless they are known
    /// or on their way, and the card's last refusal is forgotten. Does nothing unless
    /// [`App::personal_nameplates_live`](crate::App::personal_nameplates_live).
    LoadPersonalNameplates,
    /// The "Edit community profile" sheet opened for `guild`: the user's own choices there
    /// (`GET /guilds/{id}/members/@me/cosmetics`) are fetched unless known or on their way.
    /// Forgotten at `READY` and after a save there. Does nothing unless live, or outside the
    /// account's communities.
    LoadMyGuildCosmetics {
        guild: Snowflake,
    },
    /// "Upload banner…": the picked file, checked (type and size) before anything is sent; a
    /// refusal is in [`Cosmetics::personal_error`](crate::cosmetics::Cosmetics::personal_error).
    UploadPersonalNameplate {
        file: FileRef,
    },
    /// "Replace…", confirmed: a new picture for the banner in the user's `slot`, checked as
    /// for an upload.
    ReplacePersonalNameplate {
        slot: u8,
        file: FileRef,
    },
    /// "Delete", confirmed: the banner in the user's `slot`.
    DeletePersonalNameplate {
        slot: u8,
    },
    /// Read aloud: "Speak message", "Stop speaking", the sample (machine scope).
    ReadAloud(crate::read_aloud::machine::ReadAloudAction),
    /// Appended (voice messages, sub-project 15): the voice message modal and its keybind.
    VoiceNote(crate::chat::voice_note::VoiceNoteAction),
    /// Appended (Community profiles, #1092; spec §5.9): "Edit community profile" of the guild
    /// menu and the cosmetics sheet. Opens Settings → Profile on this community's profile;
    /// until Community profiles plan Task 6 it only opens the Profile tab.
    OpenCommunityProfile(Snowflake),
    /// Appended (member list ranges, #195): the rows the member list of `channel_id` shows,
    /// the first and the last in its viewport, and how many rows either side it wants loaded
    /// too. The core clamps it (`buffer` at most 256 rows, at most 700 rows shown) and ignores
    /// one for a channel whose list is not shown. The subscription's ranges follow it
    /// (`member_list`, "Ranges that follow the viewport").
    MemberListViewport {
        guild_id: Snowflake,
        channel_id: Snowflake,
        first: u64,
        last: u64,
        buffer: u16,
    },
}

/// The tabs of the settings screen, in the web app's display order
/// (`fork:fluxer_app/src/features/user/components/settings_utils/SettingsConstants.tsx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    // Your account
    MyProfile,
    AccountSecurity,
    PrivacySafety,
    LinkedAccounts,
    AuthorizedApps,
    BlockedUsers,
    Devices,
    // Billing
    Plutonium,
    GiftInventory,
    // App settings
    Appearance,
    Themes,
    Notifications,
    ChatSettings,
    VoiceVideo,
    Accessibility,
    Language,
    Keybinds,
    DesktopSettings,
    AdvancedSettings,
    // Developer
    Applications,
    EmbedDebugger,
    ComponentGallery,
    // Appended (multi-instance plan, Task 17): "Accounts", listed in Your account after
    // "Account" (plan Task 22).
    Accounts,
}

// Daily use (Daily use plan, Task 11a): what the new actions and events carry.

/// What the runtime measured for [`CoreEvent::Idle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdleState {
    /// Time since the last keyboard or pointer input.
    pub idle_for: Duration,
}

/// Whose notification settings: a guild's, or direct messages' (`@me`, where
/// `UserGuildSettings::guild_id` is `None`). The same as `fluxer_api::GuildKey`, which this
/// crate cannot depend on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GuildKey {
    Guild(Snowflake),
    Me,
}

impl From<Option<Snowflake>> for GuildKey {
    fn from(guild_id: Option<Snowflake>) -> Self {
        guild_id.map_or(Self::Me, Self::Guild)
    }
}

/// What a mute applies to (spec §3.2 mute submenu): a DM's mute is an override in `@me`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MuteTarget {
    Guild(Snowflake),
    Category(Snowflake),
    Channel(Snowflake),
    /// A DM or group DM, by channel id.
    Dm(Snowflake),
}

/// How long a mute lasts (`TimeWindowPresets.ts:82-139`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MuteDuration {
    Minutes(u32),
    Hours(u32),
    Days(u32),
    /// "Until I turn it back on": `mute_config: null`.
    Forever,
}

impl MuteDuration {
    /// The mute submenu's durations, in its order.
    pub const ALL: [Self; 9] = [
        Self::Minutes(15),
        Self::Minutes(30),
        Self::Hours(1),
        Self::Hours(3),
        Self::Hours(4),
        Self::Hours(8),
        Self::Hours(24),
        Self::Days(3),
        Self::Forever,
    ];

    /// The length of the mute; `None` for [`MuteDuration::Forever`].
    #[must_use]
    pub fn as_duration(self) -> Option<Duration> {
        match self {
            Self::Minutes(n) => Some(Duration::from_secs(u64::from(n) * 60)),
            Self::Hours(n) => Some(Duration::from_secs(u64::from(n) * 3600)),
            Self::Days(n) => Some(Duration::from_secs(u64::from(n) * 86_400)),
            Self::Forever => None,
        }
    }
}

/// One change in a guild's "Notification settings" modal (spec §3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuildNotifChange {
    /// "Community notification settings": all messages, only mentions, nothing.
    Level(MessageNotifications),
    SuppressEveryone(bool),
    SuppressRoles(bool),
    MobilePush(bool),
    /// The "Mute {guildName}" switch: sends `{muted}` only.
    Mute(bool),
    /// A row of "Notification overrides".
    Override {
        channel_id: Snowflake,
        change: OverrideChange,
    },
    /// "Remove override".
    RemoveOverride {
        channel_id: Snowflake,
    },
}

/// A change to one channel or category override.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverrideChange {
    /// Picked in "Select a channel or category": a new `{INHERIT, muted: false}` override.
    Add,
    /// The "All" / "Mentions" / "Nothing" columns.
    Level(MessageNotifications),
    /// The "Mute" column.
    Mute(bool),
}

/// How long a chosen status, or a custom status, lasts (`UserAreaPopout.tsx`,
/// `CustomStatusModal.tsx`): "Until I change it" / "Don't clear" is `None` beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StatusDuration {
    Minutes(u32),
    Hours(u32),
    Days(u32),
}

impl StatusDuration {
    /// The expiry submenu's (and "Clear after"'s) finite durations, in their order.
    pub const ALL: [Self; 8] = [
        Self::Minutes(15),
        Self::Minutes(30),
        Self::Hours(1),
        Self::Hours(3),
        Self::Hours(4),
        Self::Hours(8),
        Self::Hours(24),
        Self::Days(3),
    ];

    #[must_use]
    pub fn as_duration(self) -> Duration {
        match self {
            Self::Minutes(n) => Duration::from_secs(u64::from(n) * 60),
            Self::Hours(n) => Duration::from_secs(u64::from(n) * 3600),
            Self::Days(n) => Duration::from_secs(u64::from(n) * 86_400),
        }
    }
}

/// What the custom status modal submits (spec §3.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomStatusDraft {
    pub text: String,
    /// A Unicode emoji (with its skin tone) or a custom one.
    pub emoji: Option<EmojiRef>,
    /// "Clear after"; `None` is "Don't clear".
    pub clear_after: Option<StatusDuration>,
}

/// A relationship action (spec §3.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FriendAction {
    /// "Send request" in "Add friend", with what was typed (`Username#0000`).
    SendByTag(String),
    Send(Snowflake),
    Accept(Snowflake),
    Ignore(Snowflake),
    Cancel(Snowflake),
    Remove(Snowflake),
    Block(Snowflake),
    Unblock(Snowflake),
    /// "Change friend nickname"; `None` clears it.
    SetNickname(Snowflake, Option<String>),
}

/// Where a relationship action was taken: the confirm rules differ (spec §3.5's table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FriendSurface {
    /// A row of the friends page.
    FriendsRow,
    /// The buttons of a DM's welcome section.
    DmWelcome,
    /// A context menu (user, member, DM).
    Menu,
    /// Settings → Blocked users.
    BlockedList,
}

/// The tabs of the friends page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FriendsTab {
    #[default]
    Online,
    All,
    Pending,
    AddFriend,
}

/// Invites (spec §3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InviteAction {
    /// An invite card came into view: fetch the invite once.
    Resolve(String),
    /// The card's button: join directly.
    Accept(String),
    /// A click on an invite link: the accept modal.
    OpenModal(String),
    /// "Invite people" / "Invite members": the invite modal for this channel.
    Create { channel_id: Snowflake },
    /// "Create new link" in "Invite link settings".
    Configure(InviteSettings),
    /// "Invite" next to a friend: the link goes to their DM.
    SendToFriend { user_id: Snowflake },
    /// "Invite to community ▸" of a user or DM menu (Daily use 18): an invite to `channel_id`
    /// (its guild's default invite channel) is created and its link sent to the user's DM.
    ToCommunity {
        channel_id: Snowflake,
        user_id: Snowflake,
    },
    /// The copy button of the invite link.
    Copy,
    /// Close the invite or accept modal.
    Close,
}

/// "Invite link settings" (`InviteModal.tsx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InviteSettings {
    /// "Expire after", in seconds; 0 never expires.
    pub max_age: u32,
    /// "Max number of uses"; 0 is no limit.
    pub max_uses: u32,
    /// "Temporary membership".
    pub temporary: bool,
}

impl Default for InviteSettings {
    /// What the modal creates when it opens: 7 days, no limit, not temporary.
    fn default() -> Self {
        Self {
            max_age: 604_800,
            max_uses: 0,
            temporary: false,
        }
    }
}

/// "Create or join a community" (spec §3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddGuildAction {
    /// Open the modal on this view (the rail button: landing; its menu: create or join).
    Open(AddGuildStep),
    Back,
    Close,
    /// "Community name".
    SetName(String),
    /// "Upload icon" / "Change icon" (a static image), or "Remove icon".
    SetIcon(Option<FileRef>),
    /// "Create community".
    Create,
    /// "Invite link".
    SetInviteLink(String),
    /// "Join community".
    Join,
    /// "Template link" of "Import Discord template" (#1533).
    SetTemplateLink(String),
    /// "Next" under the template link: checks it and, only then, fetches the template.
    FetchTemplate,
    /// The paste fallback's text: the template document, pasted.
    SetTemplateDocument(String),
    /// "Next" under the pasted document.
    ReadTemplateDocument,
    /// The paste fallback's "Open template document": the template's address in the
    /// browser.
    OpenTemplateDocument,
    /// The partial outcome's "Go to community": the community made, as it is.
    OpenCreated,
    /// "Remove these from @everyone" of the preview's powerful-permissions warning.
    SetStripPowers(bool),
}

/// The create-channel and create-category modals (#663; `ChannelCreateModal.tsx`,
/// `CategoryCreateModal.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChannelCreateAction {
    /// "Create channel" of the guild menu, the channel list's menu (`parent_id: None`) or
    /// the "+" of a category header (its id).
    Open {
        guild_id: Snowflake,
        parent_id: Option<Snowflake>,
    },
    /// "Create category" of the guild menu or the channel list's menu.
    OpenCategory { guild_id: Snowflake },
    /// A "Channel type" choice.
    SetType(fluxer_proto::ChannelType),
    /// "Channel name" / "Name".
    SetName(String),
    /// "URL" of a link channel.
    SetUrl(String),
    /// The "Private channel" switch (#776).
    SetPrivate(bool),
    /// "Go back" from "Add members or roles" to the details.
    Back,
    /// The access step's search field: the whole query.
    SearchAccess(String),
    /// A role's or member's checkbox in the access step.
    ToggleAccess(crate::admin::OverwriteTarget, bool),
    /// "Create channel" / "Create category" / "Next" / "Skip", or Enter in a field.
    Submit,
    /// "Cancel", the X, a click beside the card, Escape.
    Close,
}

/// The views of the add-a-community modal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AddGuildStep {
    #[default]
    Landing,
    Create,
    Join,
    /// "Import Discord template" (#1533).
    Import,
}

/// What a "Copy … ID" item copies (each has its own toast).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IdKind {
    User,
    Channel,
    Category,
    Guild,
    /// "Copy role ID" of the role context menu (Server administration 12).
    Role,
    Emoji,
}

/// The quick switcher (spec §3.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitcherAction {
    Open,
    Close,
    /// Ctrl+K: open, or close when open.
    Toggle,
    /// The query changed.
    Edit(String),
    Up,
    Down,
    /// Enter (`None`: the selected row) or a click on a row.
    Select(Option<usize>),
}

/// A direction for the navigation keybinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir {
    /// Up, back, the previous one.
    Previous,
    /// Down, forward, the next one.
    Next,
}

/// The navigation keybinds (spec §3.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NavAction {
    /// An already resolved, expected channel route in this account. Use the ordinary keynav
    /// selection sequence so crossing guild/DM boundaries never opens an intermediate channel.
    OpenLocation { guild: Option<Snowflake>, channel: Snowflake },
    Guild(Dir),
    Channel(Dir),
    Unread(Dir),
    Mention(Dir),
    /// Alt+←/→: back and forward through the visited channels.
    History(Dir),
    ToggleGuildDms,
    /// Ctrl+1–9: the nth slot of `[DMs, …guilds]`.
    GuildSlot(u8),
    MarkChannelRead,
    MarkGuildRead,
    CopyChannelLink,
    StartGroupDm,
    AddGuild,
    CurrentCall,
    MarkTopInboxRead,
    JumpOldestUnread,
}

/// The report flow (spec §3.12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReportAction {
    /// "Report message".
    Open {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// An option of the current screen, by id.
    Choose(String),
    /// A checklist item, by id.
    ToggleItem(String),
    Next,
    Back,
    Submit,
    /// The link of a `link` outcome.
    OpenLink,
    Close,
    /// "Block {name}" on the thank-you screen.
    BlockAuthor,
}

/// The tabs of the full profile modal (spec §3.10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProfileTab {
    #[default]
    Overview,
    MutualFriends,
    /// "Mutual communities" / "Mutual groups" / "Mutual places".
    MutualPlaces,
}

/// One media item of a message: an attachment, or an embed by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MediaItem {
    Attachment(Snowflake),
    Embed(u32),
}
