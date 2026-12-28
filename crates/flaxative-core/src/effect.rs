//! [`Effect`]: what the store asks the runtime to do.

use std::time::Duration;

use fluxer_proto::models::{
    BanCreateRequest, ChannelInviteCreate, ChannelPosition, ChannelUpdateRequest,
    CreateGroupDmRequest, EditChannelRequest, EditMessageRequest, EditThreadRequest,
    FollowChannelRequest, FriendRequestByTag, GuildChannelCreate, GuildUpdateRequest,
    MemberProfilePatch, MemberSearchRequest, MemberUpdateRequest, MentionsQuery, MessageFilter,
    MessageReport, NameplateFlags, PinsQuery, ReadStatesAck, ReportSubmission, ResetCosmetics,
    RoleCreateRequest, RolePosition, RoleUpdateRequest, SearchRequest, SendMessageRequest,
    SelfAssignableRoleSectionsUpdateRequest,
    SetCosmetics, StartForumPost, ThreadCreate, ThreadCreateFromMessage, ThreadMemberSettingsPatch,
    ThreadSearchQuery, UserGuildSettingsPatch, UserNote, UserPatch, UserSettingsPatch,
};
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{Envelope, ReactionEmoji, Snowflake, UpdateSoundboardSoundRequest};
use secrecy::SecretString;
use url::Url;

use crate::admin::SudoAnswer;
use crate::chat::port::{
    ArchivedBefore, ArchivedKind, ClipboardWrite, FileDialog, FileRef, UploadCommand,
};
use crate::chat::video::MediaCommand;
use crate::error::CoreError;
use crate::event::{CoreEvent, GuildKey};
use crate::games::GamesCommand;
use crate::ids::{EffectId, TimerId};
use crate::media_urls::AvatarSource;
use crate::overlay::OverlayCommand;
pub use crate::persist::PersistOp;
use crate::settings::{PrefsBase, Private, SettingsCommand};
use crate::shell::ShellCommand;
use crate::shell::ports::ActivationToken;
use crate::update::UpdateCommand;
use crate::voice::camera::CameraCommand;
use crate::voice::moderation::MemberVoiceChange;
use crate::voice::port::{AudioCommand, CaptureCommand, VoiceCommand};
use crate::voice::soundboard::{MediaPurpose, SoundBytes};

/// One instruction for the runtime, returned by [`App::apply`](crate::App::apply). The
/// runtime executes effects in the order they were returned.
#[derive(Clone, Debug)]
pub enum Effect {
    /// Make a REST call. Success comes back as [`CoreEvent::Api`](crate::CoreEvent::Api),
    /// failure as [`CoreEvent::EffectFailed`](crate::CoreEvent::EffectFailed) with this `id`.
    Api { id: EffectId, req: ApiRequest },
    /// Open the gateway connection and identify with `token`, replacing the one that is
    /// open, if any. `e2ee_capable` is what `IDENTIFY` says about end-to-end encrypted voice:
    /// the experimental voice setting ([`VoiceSettings::experimental_e2ee`]), and a change
    /// of it while logged in connects again.
    ///
    /// [`VoiceSettings::experimental_e2ee`]: crate::voice::VoiceSettings::experimental_e2ee
    ConnectGateway {
        url: Url,
        token: SecretString,
        e2ee_capable: bool,
    },
    /// Close the gateway connection and stop reconnecting.
    DisconnectGateway,
    /// Send a frame on the gateway connection.
    SendGateway(Envelope),
    /// Write to (or delete from) local storage.
    Persist(PersistOp),
    /// Show a desktop notification.
    Notify(Notification),
    /// Send [`CoreEvent::Timer`](crate::CoreEvent::Timer) with `id` once `after` has passed.
    Schedule { id: TimerId, after: Duration },
    /// Open a link in the system browser.
    OpenUrl(Url),
    /// Tell the LiveKit session something. Its answers come back as
    /// [`CoreEvent::Voice`](crate::CoreEvent::Voice).
    Voice(VoiceCommand),
    /// Tell the audio engine something. Its answers come back as
    /// [`CoreEvent::Audio`](crate::CoreEvent::Audio).
    Audio(AudioCommand),
    /// Tell the screen capture backend something. Its answers come back as
    /// [`CoreEvent::Capture`](crate::CoreEvent::Capture).
    Capture(CaptureCommand),
    /// Start or cancel a message send with files. Progress and the outcome come back as
    /// [`CoreEvent::Upload`](crate::CoreEvent::Upload). The runtime keeps the upload URLs
    /// and the files' paths out of its logs and of `--record` output.
    Upload(UploadCommand),
    /// Put text or an image on the system clipboard.
    Clipboard(ClipboardWrite),
    /// Open a file dialog. Files picked come back as
    /// [`CoreEvent::Files`](crate::CoreEvent::Files); a save dialog is carried out by the
    /// runtime to the end.
    OpenFileDialog(FileDialog),
    /// Tell the video playback runtime something. Its answers come back as
    /// [`CoreEvent::Media`](crate::CoreEvent::Media). The URLs it carries are signed: the
    /// runtime keeps them out of its logs and of `--record` output.
    Media(MediaCommand),
    /// Tell the updater runtime something (Text chat 71). Its answers come back as
    /// [`CoreEvent::Update`](crate::CoreEvent::Update). It sends no auth header and keeps
    /// URL queries out of its logs.
    Update(UpdateCommand),
    /// Do something to the app's window (Daily use 24; Daily use 28 carries it out).
    Window(WindowCommand),
    /// Tell the desktop shell runtime something: the tray, autostart, the badge, the
    /// shortcut back ends, restart and quit (Desktop shell plan, Task 6; Task 33 carries it
    /// out).
    Shell(ShellCommand),
    /// Tell the camera capture backend something (Camera spec §5.3). Its answers come back
    /// as [`CoreEvent::Camera`](crate::CoreEvent::Camera).
    Camera(CameraCommand),
    /// Tell the overlay runtime something (Overlay spec §5.1, §5.4). Its answers come back
    /// as [`CoreEvent::Overlay`](crate::CoreEvent::Overlay).
    Overlay(OverlayCommand),
    /// Tell the games runtime something (Game activity spec §13). Its answers come back as
    /// [`CoreEvent::Games`](crate::CoreEvent::Games).
    Games(GamesCommand),
    /// Something of the user settings only the runtime can do: prepare the authenticator
    /// secret, drop the sudo token (Settings spec §8.1, §8.5).
    Settings(SettingsCommand),
    /// Start or stop streaming privacy's capture-program detector (Settings spec §11). Its
    /// answers come back as [`CoreEvent::Streamer`](crate::CoreEvent::Streamer).
    Streamer(crate::settings::streamer::StreamerCommand),
    /// Drop these pictures from the image caches, in memory and on disk (personal name
    /// banners spec §8.4): a member's own banner that was replaced or removed. Its `Debug`
    /// is `ForgetMedia(2 urls)`. Nothing answers it.
    ForgetMedia(MediaUrls),
    /// Read aloud's speech runtime (read aloud spec §9.3): synthesise, play, stop, fetch the
    /// natural voice. Its answers come back as [`CoreEvent::Speech`](crate::CoreEvent::Speech).
    /// Its `Debug` carries no text.
    Speech(crate::read_aloud::machine::SpeechCommand),
    /// Appended (voice messages, sub-project 15): tell the voice message runtime something:
    /// record, stop, outline, encode, preview, discard, delete an encoded file. Its answers
    /// come back as [`CoreEvent::VoiceNote`](crate::CoreEvent::VoiceNote). Its `Debug`
    /// names no path and no file.
    VoiceNote(crate::chat::voice_note::VoiceNoteCommand),
}

/// What [`Effect::Window`] asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowCommand {
    /// Un-minimise, show and focus the main window (a notification was clicked,
    /// `desk/main/NotificationsIpc.ts:175-183`).
    Raise,
    // Desktop shell (Task 6; Task 32 carries them out).
    /// Show the window: un-hide it, or open it again where closing hid it (Wayland).
    Show,
    /// Hide the window (close to tray, minimise to tray).
    Hide,
    /// Close the window; the client keeps running.
    Close,
    /// Ask for the user's attention (a notification while unfocused or hidden).
    Attention,
    /// Stop asking for attention.
    StopAttention,
    /// Quit the client: the existing shutdown.
    Quit,
    /// Raise the window with a Wayland activation token.
    Activate(ActivationToken),
    /// Take the user's CSS theme off, as Settings → Themes does.
    TurnOffTheme,
}

/// A REST call. Each variant has its answer in [`ApiResult`](crate::ApiResult).
#[derive(Clone, Debug)]
pub enum ApiRequest {
    /// Fetch the discovery document of [`Session::instance`](crate::Session::instance).
    Discover,
    Login {
        login: String,
        password: SecretString,
    },
    LoginTotp {
        ticket: String,
        code: String,
    },
    /// `POST /auth/register` (#1349), sent without a token.
    Register(crate::registration::RegistrationForm),
    /// `POST /auth/recover` (#1350), sent without a token.
    RecoverAccount(Box<crate::recovery::KitForm>),
    /// `GET {origin}/api/.well-known/fluxer` of a reset link's origin that only this
    /// instance's discovery names as its web app (#1350, review of #1468 M2): sent without a
    /// token or the installation's id, by a client of its own (same-origin redirects only);
    /// answered [`ApiResult::WebAppConfirmed`](crate::ApiResult::WebAppConfirmed).
    ConfirmWebApp {
        origin: Url,
    },
    /// The summary of the instance's status page (upstream #4965): sent without a token or the
    /// installation's id, by a client of its own that reaches the public internet only; always
    /// answered [`ApiResult::StatusPageRead`](crate::ApiResult::StatusPageRead).
    FetchStatusPage {
        page: fluxer_proto::models::StatusPage,
    },
    /// `GET /auth/reset/{token}`, sent without a token.
    CheckResetToken(crate::recovery::ResetToken),
    /// `GET /users/check-tag` (#1093): whether `username#discriminator` is taken, before a
    /// username change on an instance with tags. Answered
    /// [`ApiResult::UsernameTagChecked`](crate::ApiResult::UsernameTagChecked).
    CheckUsernameTag {
        username: String,
        discriminator: String,
    },
    /// `POST /auth/username-suggestions` (#1351), sent without a token: answered
    /// [`ApiResult::UsernameSuggestions`](crate::ApiResult::UsernameSuggestions).
    UsernameSuggestions {
        global_name: String,
    },
    /// `GET /auth/username-availability` (#1351), sent without a token: answered
    /// [`ApiResult::UsernameAvailability`](crate::ApiResult::UsernameAvailability).
    UsernameAvailability {
        username: String,
    },
    /// `POST /auth/forgot` (#1461), sent without a token: email a reset link to this address.
    /// Answered [`ApiResult::ResetEmailSent`](crate::ApiResult::ResetEmailSent), or
    /// [`ApiResult::RecoveryRefused`](crate::ApiResult::RecoveryRefused) naming `email`.
    ForgotPassword(fluxer_proto::ForgotPasswordRequest),
    /// `POST /auth/handoff/initiate` (#1534), sent without a token: a browser sign-in.
    /// Answered [`ApiResult::BrowserSignInStarted`](crate::ApiResult::BrowserSignInStarted)
    /// with the same `serial`, which ties the answer to this request.
    StartBrowserSignIn {
        serial: u64,
    },
    /// `POST /auth/handoff/{code}/status` with the poll secret, sent without a token. Answered
    /// [`ApiResult::BrowserSignInStatus`](crate::ApiResult::BrowserSignInStatus) with the
    /// same `code`.
    PollBrowserSignIn {
        code: String,
        poll_secret: SecretString,
    },
    /// `DELETE /auth/handoff/{code}` with the poll secret, sent without a token. Answered
    /// [`ApiResult::BrowserSignInCancelled`](crate::ApiResult::BrowserSignInCancelled).
    CancelBrowserSignIn {
        code: String,
        poll_secret: SecretString,
    },
    /// `POST /auth/identify` (official fluxer #4950), sent without a token: how this login
    /// signs in. Answered [`ApiResult::Identified`](crate::ApiResult::Identified) with the
    /// same `serial`, as the two below.
    Identify {
        serial: u64,
        /// The instance selected by the UI, checked again by the runtime before sending.
        expected_instance: Url,
        request: fluxer_proto::IdentifyRequest,
    },
    /// `POST /auth/email-code/send`, sent without a token: email a code for the ticket.
    /// Answered [`ApiResult::SignInCodeSent`](crate::ApiResult::SignInCodeSent).
    SendSignInCode {
        serial: u64,
        ticket: SecretString,
    },
    /// `POST /auth/email-code/verify`, sent without a token. Answered
    /// [`ApiResult::SignInCodeVerified`](crate::ApiResult::SignInCodeVerified).
    VerifySignInCode {
        serial: u64,
        ticket: SecretString,
        code: SecretString,
        /// A sign-up's acceptance of the terms; `None` for a sign-in.
        consent: Option<bool>,
        /// A sign-up's display name.
        global_name: Option<String>,
    },
    /// `POST /auth/reset`, sent without a token.
    ResetPassword {
        token: crate::recovery::ResetToken,
        password: SecretString,
    },
    /// End the session on the server. Emitted before the effects that drop the token, so the
    /// runtime must send it with the token it has been using.
    Logout,
    /// `POST /auth/logout` with `token`, a session a login issued that the client discards
    /// and never stored: its user is signed in already in another account (#1366), or could
    /// not be told apart from a listed one (#29). The runtime sends it with this token, never
    /// the account's. Answered [`ApiResult::LoggedOut`](crate::ApiResult::LoggedOut).
    RevokeLogin {
        /// The instance that issued `token`, checked again by the runtime before sending.
        instance: Url,
        token: SecretString,
    },
    /// `GET /experiments`, tagged with the authenticated user so late answers cannot cross
    /// account sessions. Answered [`ApiResult::ExperimentAssignments`].
    FetchExperimentAssignments { owner_id: Snowflake },
    Me,
    /// `GET /channels/{id}/messages`: the page `before` a message, the newest page (both
    /// cursors `None`), or the page `around` a message jumped to (answered with
    /// [`ApiResult::MessagesAround`](crate::ApiResult::MessagesAround)). At most one
    /// cursor is set.
    FetchMessages {
        channel_id: Snowflake,
        before: Option<Snowflake>,
        around: Option<Snowflake>,
        limit: u8,
    },
    SendMessage {
        channel_id: Snowflake,
        content: String,
        nonce: String,
    },
    EditMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
        content: String,
    },
    DeleteMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    Typing {
        channel_id: Snowflake,
    },
    Ack {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// `GET /channels/{id}/call`: may the recipients of this DM be rung?
    CallEligibility {
        channel_id: Snowflake,
    },
    /// `POST /channels/{id}/call/ring`: ring `recipients`, or every recipient of the DM when
    /// `None`. Sent once this client is in the call's room.
    Ring {
        channel_id: Snowflake,
        recipients: Option<Vec<Snowflake>>,
    },
    /// `POST /channels/{id}/call/stop-ringing`: stop ringing `recipients`, or everyone when
    /// `None`.
    StopRinging {
        channel_id: Snowflake,
        recipients: Option<Vec<Snowflake>>,
    },
    /// `POST /channels/{id}/call/end`. The store does not emit it: the fork's server answers
    /// it without doing anything and its client never sends it; a call ends when its last
    /// participant has left. It is here for the runtime to map, should that change.
    EndCall {
        channel_id: Snowflake,
    },
    /// `GET /guilds/{id}/soundboard-sounds`.
    FetchGuildSounds {
        guild_id: Snowflake,
    },
    /// `GET /soundboard/default-sounds`.
    FetchDefaultSounds,
    /// `GET /soundboard-default-sounds` sent to learn whether the instance has the
    /// soundboard (#1407); answered by [`ApiResult::SoundboardProbe`](crate::ApiResult::SoundboardProbe)
    /// with the same `probe`.
    ProbeSoundboard {
        probe: u64,
    },
    /// `POST /channels/{id}/send-soundboard-sound`: play a sound in the voice channel this
    /// client is in. `source_guild_id` is `None` for a default sound. A 429 fails with
    /// [`CoreError::RateLimited`](crate::CoreError::RateLimited).
    SendSound {
        channel_id: Snowflake,
        sound_id: Snowflake,
        source_guild_id: Option<Snowflake>,
    },
    /// `POST /guilds/{id}/soundboard-sounds`: upload a sound, already validated.
    CreateSound {
        guild_id: Snowflake,
        name: String,
        /// The media type the file goes out as (`data:<content_type>;base64,…`).
        content_type: String,
        bytes: SoundBytes,
        /// 0 to 1.
        volume: Option<f64>,
        emoji_id: Option<Snowflake>,
        emoji_name: Option<String>,
    },
    /// `PATCH /guilds/{gid}/soundboard-sounds/{sid}`.
    UpdateSound {
        guild_id: Snowflake,
        sound_id: Snowflake,
        changes: UpdateSoundboardSoundRequest,
    },
    /// `DELETE /guilds/{gid}/soundboard-sounds/{sid}`.
    DeleteSound {
        guild_id: Snowflake,
        sound_id: Snowflake,
    },
    /// `GET /users/@me/entrance-sounds`.
    FetchEntranceSounds,
    /// `POST /voice/channels/{id}/entrance-sound`: announce this client's entrance there.
    PostEntranceSound {
        channel_id: Snowflake,
        sound_id: Snowflake,
    },
    /// `POST /users/@me/entrance-sounds`: add a sound to the library, already validated.
    /// Answered with [`ApiResult::EntranceSoundUploaded`](crate::ApiResult::EntranceSoundUploaded).
    UploadEntranceSound {
        name: String,
        bytes: SoundBytes,
    },
    /// `PATCH /users/@me/entrance-sounds/{id}`. Answered with
    /// [`ApiResult::EntranceSoundRenamed`](crate::ApiResult::EntranceSoundRenamed).
    RenameEntranceSound {
        sound_id: Snowflake,
        name: String,
    },
    /// `DELETE /users/@me/entrance-sounds/{id}`. Answered with
    /// [`ApiResult::EntranceSoundDeleted`](crate::ApiResult::EntranceSoundDeleted).
    DeleteEntranceSound {
        sound_id: Snowflake,
    },
    /// `PUT /users/@me/entrance-sound-selections` with `{scope_id, sound_id}`; `None` is
    /// sent as `null` and clears the scope. Answered with
    /// [`ApiResult::EntranceSelectionSet`](crate::ApiResult::EntranceSelectionSet).
    PutEntranceSoundSelection {
        scope_id: String,
        sound_id: Option<Snowflake>,
    },
    /// Download a sound file. See [`MediaPurpose`] for what the runtime does with it.
    FetchMedia {
        url: String,
        purpose: MediaPurpose,
    },
    /// `GET /users/{id}/profile` with `guild_id` (when `Some`), `with_mutual_friends=true`
    /// and `with_mutual_guilds=true`, as the web app asks. Answered with
    /// [`ApiResult::Profile`](crate::ApiResult::Profile).
    FetchProfile {
        user_id: Snowflake,
        guild_id: Option<Snowflake>,
    },
    /// The same GET for the profile cache. The effect id travels back on success so a
    /// reply to a retired cache request can be rejected before any reducer sees it.
    FetchCachedProfile {
        user_id: Snowflake,
        guild_id: Option<Snowflake>,
    },
    /// `POST /users/@me/channels` with `{recipient_id}`: the DM with that user, created if
    /// need be. Answered with [`ApiResult::DmOpened`](crate::ApiResult::DmOpened).
    OpenDm {
        recipient_id: Snowflake,
    },
    /// `PATCH /guilds/{gid}/members/{uid}` with only the voice fields of `change` (the
    /// original's `GuildMemberCommands.update`): community mute or deafen, or disconnect or
    /// move a participant. Answered with
    /// [`ApiResult::MemberVoiceUpdated`](crate::ApiResult::MemberVoiceUpdated).
    UpdateMemberVoice {
        guild_id: Snowflake,
        user_id: Snowflake,
        change: MemberVoiceChange,
    },
    /// Upload a preview of this client's own share `key`, in voice channel `channel_id`: a
    /// JPEG of the latest captured frame, through the upload URL of
    /// `POST /streams/{key}/preview/upload-url` (kept until 60 s before it expires, never
    /// logged) and a `PUT` without auth. Answered with
    /// [`ApiResult::StreamPreviewUploaded`](crate::ApiResult::StreamPreviewUploaded); a
    /// failure (no frame yet included) is reported as usual and the schedule goes on.
    UploadStreamPreview {
        key: StreamKey,
        channel_id: Snowflake,
    },
    /// `GET /streams/{key}/preview`: the runtime puts the image into the `FrameBus` under
    /// `Preview { key }` and answers with
    /// [`ApiResult::StreamPreview`](crate::ApiResult::StreamPreview), `found: false` for
    /// the server's 404 (no preview yet).
    FetchStreamPreview {
        key: StreamKey,
    },

    // Text chat (Text chat plan, Tasks 5 and 6). Sends with files are not REST calls of
    // their own: they are `Effect::Upload` jobs.
    /// `POST /channels/{id}/messages` with the whole request (reply, stickers, a saved
    /// media item, a forward, `allowed_mentions`). Answered with
    /// [`ApiResult::Sent`](crate::ApiResult::Sent) under the request's nonce.
    SendRichMessage {
        channel_id: Snowflake,
        request: Box<SendMessageRequest>,
    },
    /// `PATCH /channels/{cid}/messages/{mid}` with only what changes (content, flags such as
    /// `SUPPRESS_EMBEDS`, the attachments kept). Answered with
    /// [`ApiResult::Edited`](crate::ApiResult::Edited).
    PatchMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
        request: EditMessageRequest,
    },
    /// `POST /channels/{cid}/messages/{mid}/ack` with `{manual: true}`: "Mark as unread"
    /// acknowledges the message before the one marked. Answered with
    /// [`ApiResult::AckOk`](crate::ApiResult::AckOk).
    AckManual {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// `DELETE /channels/{cid}/messages/{mid}/attachments/{aid}`.
    DeleteAttachment {
        channel_id: Snowflake,
        message_id: Snowflake,
        attachment_id: Snowflake,
    },
    /// `POST /attachments/refresh-urls`: new signed URLs for expired attachment URLs.
    RefreshAttachmentUrls {
        urls: Vec<String>,
    },
    /// `PUT /channels/{cid}/messages/{mid}/reactions/{emoji}/@me`.
    AddReaction {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
    },
    /// `DELETE …/reactions/{emoji}/@me`.
    RemoveOwnReaction {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
    },
    /// `DELETE …/reactions/{emoji}/{user}` (moderators).
    RemoveUserReaction {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
        user_id: Snowflake,
    },
    /// `DELETE …/reactions/{emoji}`: every reaction with this emoji.
    RemoveEmojiReactions {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
    },
    /// `DELETE …/reactions`: every reaction.
    RemoveAllReactions {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// The users who reacted with `emoji`, a page after `after` (`reaction_users` of
    /// `fluxer-api`).
    FetchReactionUsers {
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: ReactionEmoji,
        after: Option<Snowflake>,
        limit: u8,
    },
    /// `GET /channels/{cid}/messages/{mid}`: one message again, for what the events of its
    /// poll leave out. Answered with [`ApiResult::Edited`](crate::ApiResult::Edited).
    FetchMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// `PUT /channels/{cid}/polls/{mid}/answers/@me`: the user votes for exactly `answers`;
    /// none takes the vote back.
    VotePoll {
        channel_id: Snowflake,
        message_id: Snowflake,
        answers: Vec<u32>,
    },
    /// The users who voted for `answer`, a page after `after` (`poll_voters` of `fluxer-api`).
    FetchPollVoters {
        channel_id: Snowflake,
        message_id: Snowflake,
        answer: u32,
        after: Option<Snowflake>,
        limit: u8,
    },
    /// `POST /channels/{cid}/polls/{mid}/expire`: end the user's own poll. Answered with
    /// [`ApiResult::Edited`](crate::ApiResult::Edited).
    EndPoll {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// `GET /channels/{id}/messages/pins`.
    FetchPins {
        channel_id: Snowflake,
        query: PinsQuery,
    },
    /// `PUT /channels/{cid}/pins/{mid}`.
    Pin {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// `DELETE /channels/{cid}/pins/{mid}`.
    Unpin {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// `POST /channels/{id}/pins/ack`.
    AckPins {
        channel_id: Snowflake,
    },
    /// `POST /search/messages`.
    SearchMessages(Box<SearchRequest>),
    Favorites(Box<crate::chat::favorites::Request>),
    /// `GET /users/@me/saved-messages`.
    FetchSavedMessages {
        limit: u8,
        before: Option<Snowflake>,
    },
    /// `GET /channels/{id}/messages/{mid}?with_saved=true`: whether it is bookmarked.
    FetchSavedState {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// `POST /users/@me/favorites`, or `POST /users/@me/saved-messages` where Favorites is not
    /// ready.
    SaveMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// `DELETE /users/@me/saved-messages/{mid}`.
    UnsaveMessage {
        message_id: Snowflake,
    },
    /// `GET /users/@me/mentions`.
    FetchRecentMentions(MentionsQuery),
    /// `DELETE /users/@me/mentions/{mid}`.
    DeleteRecentMention {
        message_id: Snowflake,
    },
    /// `POST /users/@me/channels` with `{recipients}`: a group DM. Answered with
    /// [`ApiResult::DmOpened`](crate::ApiResult::DmOpened).
    CreateGroupDm(CreateGroupDmRequest),
    /// `PUT /channels/{cid}/recipients/{uid}`.
    AddRecipient {
        channel_id: Snowflake,
        user_id: Snowflake,
    },
    /// `DELETE /channels/{cid}/recipients/{uid}`.
    RemoveRecipient {
        channel_id: Snowflake,
        user_id: Snowflake,
    },
    /// `PATCH /channels/{id}` (group DM name and icon).
    EditChannel {
        channel_id: Snowflake,
        request: EditChannelRequest,
    },
    /// `PATCH /channels/{id}` with a new group DM icon: `name` (`None` sends `null`) and
    /// `icon` as `data:<content_type>;base64,…` of the file, which the runtime reads (the
    /// store holds no file content). Only static images reach it. Answered with
    /// [`ApiResult::ChannelEdited`](crate::ApiResult::ChannelEdited).
    EditGroupDmIcon {
        channel_id: Snowflake,
        name: Option<String>,
        icon: FileRef,
    },
    /// `DELETE /channels/{id}`: close a DM, leave a group DM.
    CloseChannel {
        channel_id: Snowflake,
    },
    /// `GET /users/@me/relationships`.
    FetchRelationships,
    /// `PATCH /users/@me/settings` with only the fields that are set.
    PatchUserSettings(Box<UserSettingsPatch>),
    /// The featured GIFs and categories (`gifs_featured` of `fluxer-api`).
    FetchGifsFeatured {
        locale: String,
    },
    /// Trending GIFs (`gifs_trending`).
    FetchGifsTrending {
        locale: String,
    },
    /// GIF search (`gifs_search`).
    SearchGifs {
        query: String,
        locale: String,
    },
    /// Search suggestions (`gifs_suggest`).
    SuggestGifs {
        query: String,
        locale: String,
    },
    /// Tells the GIF provider a GIF was shared (`gif_register_share`).
    RegisterGifShare {
        id: String,
        query: String,
        locale: String,
    },
    /// `GET /users/@me/memes`.
    FetchMemes,
    /// `POST /channels/{cid}/messages/{mid}/memes`: save an attachment or embed as media.
    SaveMemeFromMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
        attachment_id: Option<Snowflake>,
        embed_index: Option<u32>,
        name: String,
        alt_text: Option<String>,
        tags: Vec<String>,
    },
    /// `DELETE /users/@me/memes/{id}`.
    DeleteMeme {
        meme_id: Snowflake,
    },
    /// `GET /guilds/{id}/emojis`.
    FetchGuildEmojis {
        guild_id: Snowflake,
    },
    /// `GET /guilds/{id}/stickers`.
    FetchGuildStickers {
        guild_id: Snowflake,
    },
    /// `POST /channels/{cid}/messages/{mid}/threads`.
    CreateThreadFromMessage {
        channel_id: Snowflake,
        message_id: Snowflake,
        request: ThreadCreateFromMessage,
    },
    /// `POST /channels/{id}/threads`.
    CreateThread {
        channel_id: Snowflake,
        request: ThreadCreate,
    },
    /// `GET /guilds/{id}/threads/active`.
    FetchActiveThreads {
        guild_id: Snowflake,
    },
    /// `PUT /channels/{id}/thread-members/@me`.
    JoinThread {
        thread_id: Snowflake,
    },
    /// `DELETE /channels/{id}/thread-members/@me`.
    LeaveThread {
        thread_id: Snowflake,
    },

    // Channel types (Text chat plan, Tasks 37 and 38; spec §18.3). Text chat 42 carries
    // them out.
    /// `GET /channels/{id}`: a thread or post the store does not know. Answered with
    /// [`ApiResult::Channel`](crate::ApiResult::Channel).
    FetchChannel {
        id: Snowflake,
    },
    /// `POST /channels/{forum}/threads` without files. Answered with
    /// [`ApiResult::ForumPostCreated`](crate::ApiResult::ForumPostCreated).
    CreateForumPost {
        forum_id: Snowflake,
        request: Box<StartForumPost>,
    },
    /// `GET /channels/{id}/threads/search`. Answered with
    /// [`ApiResult::ThreadSearch`](crate::ApiResult::ThreadSearch) (HTTP 202 is
    /// `ThreadSearchResponse::NotReady`).
    SearchThreads {
        channel_id: Snowflake,
        query: ThreadSearchQuery,
    },
    /// `POST /channels/{forum}/post-data` for these posts (the runtime splits more than 100).
    PostData {
        forum_id: Snowflake,
        ids: Vec<Snowflake>,
    },
    /// One page of an archived-thread list, from its start when `before` is `None`, of at
    /// most `limit` threads (#454): the thread browser asks for
    /// [`ARCHIVED_PAGE`](crate::chat::ARCHIVED_PAGE), the forum fallback for
    /// [`FORUM_ARCHIVED_PAGE`](crate::chat::FORUM_ARCHIVED_PAGE).
    ArchivedThreads {
        channel_id: Snowflake,
        kind: ArchivedKind,
        before: Option<ArchivedBefore>,
        limit: u8,
    },
    /// `PATCH /channels/{thread}` with only the fields that are set. Answered with
    /// [`ApiResult::ThreadEdited`](crate::ApiResult::ThreadEdited).
    EditThread {
        thread_id: Snowflake,
        request: EditThreadRequest,
    },
    /// `DELETE /channels/{id}` of a thread or post.
    DeleteChannel {
        id: Snowflake,
    },
    /// `PUT /channels/{thread}/thread-members/{user}`.
    AddThreadMember {
        thread_id: Snowflake,
        user_id: Snowflake,
    },
    /// `DELETE /channels/{thread}/thread-members/{user}`.
    RemoveThreadMember {
        thread_id: Snowflake,
        user_id: Snowflake,
    },
    /// `PATCH /channels/{thread}/thread-members/@me/settings`.
    PatchThreadMemberSettings {
        thread_id: Snowflake,
        patch: ThreadMemberSettingsPatch,
    },
    /// `POST /channels/{cid}/messages/{mid}/crosspost`.
    Crosspost {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// `GET /channels/{cid}/messages/{mid}/crosspost-source`.
    CrosspostSource {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// `POST /channels/{id}/followers`.
    FollowChannel {
        channel_id: Snowflake,
        request: FollowChannelRequest,
    },
    /// `POST /channels/{notes}/messages/purge`.
    PurgeNotes {
        channel_id: Snowflake,
    },

    // Daily use (Daily use plan, Task 11a): the endpoints of Daily use 4 and 5. Daily use
    // 28 carries them out; until then they fail without calling the server.
    /// `PATCH /users/@me/guilds/{guild_id|@me}/settings`. `patch.channel_overrides`, when
    /// set, is the whole map (the server replaces it). Answered with
    /// [`ApiResult::GuildSettingsPatched`](crate::ApiResult::GuildSettingsPatched).
    PatchUserGuildSettings {
        guild: GuildKey,
        patch: Box<UserGuildSettingsPatch>,
    },
    /// `POST /read-states/ack` (1–100 entries), falling back on 404/405 to one
    /// `POST /read-states/ack-bulk` for the automatic entries and one
    /// `POST /channels/{c}/messages/{m}/ack {manual, mention_count}` per manual one. Answered with
    /// [`ApiResult::ReadStatesAcked`](crate::ApiResult::ReadStatesAcked).
    AckReadStates(ReadStatesAck),
    /// `POST /users/@me/relationships` `{username, discriminator}`. Answered with
    /// [`ApiResult::FriendRequestSentByTag`](crate::ApiResult::FriendRequestSentByTag).
    SendFriendRequestByTag(FriendRequestByTag),
    /// `POST /users/@me/relationships/{id}` `{}`.
    SendFriendRequest {
        user_id: Snowflake,
    },
    /// `PUT /users/@me/relationships/{id}` without a body.
    AcceptFriendRequest {
        user_id: Snowflake,
    },
    /// `PUT /users/@me/relationships/{id}` `{type: 2}`.
    BlockUser {
        user_id: Snowflake,
    },
    /// `DELETE /users/@me/relationships/{id}`: remove a friend, ignore or cancel a request,
    /// unblock.
    RemoveRelationship {
        user_id: Snowflake,
    },
    /// `PATCH /users/@me/relationships/{id}` `{nickname}`; `None` sends `null`.
    SetFriendNickname {
        user_id: Snowflake,
        nickname: Option<String>,
    },
    /// `GET /invites/{code}`, without the auth header. Answered with
    /// [`ApiResult::Invite`](crate::ApiResult::Invite).
    FetchInvite {
        code: String,
    },
    /// `POST /invites/{code}` `{}`. Answered with
    /// [`ApiResult::InviteAccepted`](crate::ApiResult::InviteAccepted).
    AcceptInvite {
        code: String,
    },
    /// `POST /channels/{id}/invites`. Answered with
    /// [`ApiResult::InviteCreated`](crate::ApiResult::InviteCreated).
    CreateChannelInvite {
        channel_id: Snowflake,
        request: ChannelInviteCreate,
    },
    /// `GET /channels/{id}/invites`.
    FetchChannelInvites {
        channel_id: Snowflake,
    },
    /// `POST /guilds` `{name, icon?}`; `icon`, when set, is a static image the runtime reads
    /// and sends as `data:<content_type>;base64,…` (the store holds no file content).
    /// Answered with [`ApiResult::GuildCreated`](crate::ApiResult::GuildCreated).
    ///
    /// With `template` (#1533), the server builds the community's roles, channels and
    /// overwrites from it in this same request: one call, nothing else follows.
    CreateGuild {
        name: String,
        icon: Option<FileRef>,
        template: Option<Box<fluxer_proto::models::TemplateSerializedGuild>>,
    },
    /// `GET https://discord.com/api/v10/guilds/templates/{code}` (#1533): the public template
    /// document, fetched only because the user asked, without any account data, cookie or
    /// this client's user agent, and from that one address only (the code is a
    /// [`TemplateCode`](fluxer_proto::models::TemplateCode)); `--devserver` answers it from
    /// fixtures instead. Always answered with
    /// [`ApiResult::TemplateFetched`](crate::ApiResult::TemplateFetched), a failure included.
    FetchTemplate {
        code: fluxer_proto::models::TemplateCode,
    },
    /// `POST /guilds/{id}/channels`: a channel or category of the create modals (#663).
    /// Answered with
    /// [`ApiResult::GuildChannelCreated`](crate::ApiResult::GuildChannelCreated); a
    /// `CHANNEL_CREATE` puts it in the store.
    CreateGuildChannel {
        guild_id: Snowflake,
        request: GuildChannelCreate,
    },
    /// `DELETE /users/@me/guilds/{id}` (`?delete_messages=true` only when set). Answered
    /// with [`ApiResult::GuildLeft`](crate::ApiResult::GuildLeft).
    LeaveGuild {
        guild_id: Snowflake,
        delete_messages: bool,
    },
    /// `DELETE /channels/{id}?silent=true&delete_messages=true` (each flag only when set).
    /// Answered with [`ApiResult::ChannelClosed`](crate::ApiResult::ChannelClosed).
    LeaveGroupDm {
        channel_id: Snowflake,
        silent: bool,
        delete_messages: bool,
    },
    /// `GET /reports/flows/{target}?surface=in_app[&locale=]`. Answered with
    /// [`ApiResult::ReportFlow`](crate::ApiResult::ReportFlow).
    FetchReportFlow {
        target: String,
        locale: Option<String>,
    },
    /// `POST /reports/flows/message/submissions`. Answered with
    /// [`ApiResult::ReportSubmitted`](crate::ApiResult::ReportSubmitted).
    SubmitMessageReport(Box<ReportSubmission>),
    /// `POST /reports/message {channel_id, message_id, category}`: the fallback when the
    /// flow cannot be walked. Answered with
    /// [`ApiResult::ReportSubmitted`](crate::ApiResult::ReportSubmitted).
    ReportMessageLegacy(MessageReport),
    /// `GET /users/@me/notes/{id}`. Answered with
    /// [`ApiResult::UserNote`](crate::ApiResult::UserNote).
    FetchUserNote {
        user_id: Snowflake,
    },
    /// `GET /users/@me/notes`. Answered with
    /// [`ApiResult::UserNotes`](crate::ApiResult::UserNotes).
    FetchUserNotes,
    /// `PUT /users/@me/notes/{id}`. Answered with
    /// [`ApiResult::NoteSaved`](crate::ApiResult::NoteSaved).
    PutUserNote {
        user_id: Snowflake,
        note: UserNote,
    },
    /// `PUT` (`pin`) or `DELETE /users/@me/channels/{id}/pin`. Answered with
    /// [`ApiResult::DmPinned`](crate::ApiResult::DmPinned).
    PinDm {
        channel_id: Snowflake,
        pin: bool,
    },

    // Server administration (Server administration plan, Task 9a): the endpoints of Tasks 4
    // and 5. Task 22 carries them out; until then the runtime fails them with 501
    // `CLIENT_NOT_WIRED` without calling the server. The guild-channel deletion is
    // `DeleteChannel`, a duplicate is #663's `CreateGuildChannel`, the channel invites are
    // `FetchChannelInvites`. The three marked "identity check" carry the user's answer to it
    // (`sudo`), which the runtime merges into the body and drops; see
    // [`ApiRequest::is_sudo_capable`].
    /// `PATCH /guilds/{id}` with only the changed fields (identity check, for `mfa_level`).
    /// `icon` and `banner`, when set, are files the runtime reads and sends as
    /// `data:<content_type>;base64,…` in `request.icon` / `request.banner`; removing one is
    /// `request.icon = Some(None)`. Answered with
    /// [`ApiResult::GuildUpdated`](crate::ApiResult::GuildUpdated).
    UpdateGuild {
        guild_id: Snowflake,
        request: Box<GuildUpdateRequest>,
        icon: Option<FileRef>,
        banner: Option<FileRef>,
        sudo: Option<SudoAnswer>,
    },
    /// `POST /guilds/{id}/delete` (identity check). Answered with
    /// [`ApiResult::GuildDeleted`](crate::ApiResult::GuildDeleted).
    DeleteGuild {
        guild_id: Snowflake,
        sudo: Option<SudoAnswer>,
    },
    /// `POST /guilds/{id}/transfer-ownership` (identity check). Answered with
    /// [`ApiResult::OwnershipTransferred`](crate::ApiResult::OwnershipTransferred).
    TransferOwnership {
        guild_id: Snowflake,
        new_owner_id: Snowflake,
        sudo: Option<SudoAnswer>,
    },
    /// `POST /guilds/{id}/roles`. Answered with
    /// [`ApiResult::RoleCreated`](crate::ApiResult::RoleCreated).
    CreateRole {
        guild_id: Snowflake,
        request: RoleCreateRequest,
    },
    /// `PATCH /guilds/{gid}/roles/{rid}` with only the changed fields. Answered with
    /// [`ApiResult::RoleUpdated`](crate::ApiResult::RoleUpdated).
    UpdateRole {
        guild_id: Snowflake,
        role_id: Snowflake,
        request: RoleUpdateRequest,
    },
    /// `DELETE /guilds/{gid}/roles/{rid}`. Answered with
    /// [`ApiResult::RoleDeleted`](crate::ApiResult::RoleDeleted).
    DeleteRole {
        guild_id: Snowflake,
        role_id: Snowflake,
    },
    /// `PATCH /guilds/{id}/roles` with the order, without @everyone and locked roles.
    /// Answered with
    /// [`ApiResult::RolePositionsUpdated`](crate::ApiResult::RolePositionsUpdated).
    UpdateRolePositions {
        guild_id: Snowflake,
        positions: Vec<RolePosition>,
    },
    /// `PATCH /channels/{id}` of a guild channel with only the changed fields (the group DM
    /// body stays `EditChannel`'s). Answered with
    /// [`ApiResult::ChannelUpdated`](crate::ApiResult::ChannelUpdated).
    UpdateChannel {
        channel_id: Snowflake,
        request: Box<ChannelUpdateRequest>,
    },
    /// `PATCH /guilds/{id}/channels` (the original sends one element per drop). Answered
    /// with [`ApiResult::ChannelPositionsUpdated`](crate::ApiResult::ChannelPositionsUpdated).
    UpdateChannelPositions {
        guild_id: Snowflake,
        positions: Vec<ChannelPosition>,
    },
    /// `GET /channels/{id}/follower-stats`. Answered with
    /// [`ApiResult::FollowerStats`](crate::ApiResult::FollowerStats).
    FetchFollowerStats {
        channel_id: Snowflake,
    },
    /// `PATCH /guilds/{gid}/members/{uid}` with nickname, roles or timeout (the voice fields
    /// stay `UpdateMemberVoice`'s). Answered with
    /// [`ApiResult::MemberUpdated`](crate::ApiResult::MemberUpdated).
    UpdateMember {
        guild_id: Snowflake,
        user_id: Snowflake,
        request: Box<MemberUpdateRequest>,
    },
    /// `PATCH /guilds/{id}/members/@me` (the user's own nickname). Answered with
    /// [`ApiResult::OwnMemberUpdated`](crate::ApiResult::OwnMemberUpdated).
    UpdateOwnMember {
        guild_id: Snowflake,
        request: Box<MemberUpdateRequest>,
    },
    /// `PATCH /guilds/{id}/members/@me` with the community profile's members (Community
    /// profiles, #1092; spec §5.6, §6.1). `avatar` and `banner`, when set, are files the
    /// runtime reads and sends as `data:<content_type>;base64,…` in `patch.avatar` /
    /// `patch.banner`. Answered with
    /// [`ApiResult::OwnMemberProfileSaved`](crate::ApiResult::OwnMemberProfileSaved), never
    /// `OwnMemberUpdated`, which the nickname modal takes as its own (plan Decision 3).
    UpdateOwnMemberProfile {
        guild_id: Snowflake,
        patch: Box<MemberProfilePatch>,
        avatar: Option<FileRef>,
        banner: Option<FileRef>,
    },
    /// `PUT /guilds/{gid}/members/{uid}/roles/{rid}`. Answered with
    /// [`ApiResult::MemberRoleAdded`](crate::ApiResult::MemberRoleAdded).
    AddMemberRole {
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
    },
    /// `DELETE /guilds/{gid}/members/{uid}/roles/{rid}`. Answered with
    /// [`ApiResult::MemberRoleRemoved`](crate::ApiResult::MemberRoleRemoved).
    RemoveMemberRole {
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
    },
    /// `PUT /guilds/{gid}/members/@me/roles/{rid}`; answer uses the session user's ID.
    AddOwnMemberRole {
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
    },
    /// `DELETE /guilds/{gid}/members/@me/roles/{rid}`; answer uses the session user's ID.
    RemoveOwnMemberRole {
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
    },
    /// `PUT /guilds/{gid}/self-assignable-roles`: replaces all configured sections.
    UpdateSelfAssignableRoleSections {
        guild_id: Snowflake,
        request: SelfAssignableRoleSectionsUpdateRequest,
    },
    /// `DELETE /guilds/{gid}/members/{uid}`. Answered with
    /// [`ApiResult::MemberKicked`](crate::ApiResult::MemberKicked).
    KickMember {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// `PUT /guilds/{gid}/bans/{uid}`. Answered with
    /// [`ApiResult::MemberBanned`](crate::ApiResult::MemberBanned).
    BanMember {
        guild_id: Snowflake,
        user_id: Snowflake,
        request: BanCreateRequest,
    },
    /// `GET /guilds/{id}/bans`. Answered with [`ApiResult::Bans`](crate::ApiResult::Bans).
    FetchBans {
        guild_id: Snowflake,
    },
    /// `DELETE /guilds/{gid}/bans/{uid}`. Answered with
    /// [`ApiResult::MemberUnbanned`](crate::ApiResult::MemberUnbanned).
    UnbanMember {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// `POST /guilds/{id}/members-search`; `seq` comes back with the answer so a late one
    /// can be dropped. Answered with
    /// [`ApiResult::MembersFound`](crate::ApiResult::MembersFound).
    SearchMembers {
        guild_id: Snowflake,
        seq: u64,
        request: Box<MemberSearchRequest>,
    },
    /// `GET /guilds/{id}/invites`. Answered with
    /// [`ApiResult::GuildInvites`](crate::ApiResult::GuildInvites).
    FetchGuildInvites {
        guild_id: Snowflake,
    },
    /// `DELETE /invites/{code}`. Answered with
    /// [`ApiResult::InviteDeleted`](crate::ApiResult::InviteDeleted).
    DeleteInvite {
        code: String,
    },
    /// `GET /channels/{id}/rtc-regions` (`fluxer_api::voice::rtc_regions`). Answered with
    /// [`ApiResult::RtcRegions`](crate::ApiResult::RtcRegions).
    FetchRtcRegions {
        channel_id: Snowflake,
    },
    /// `PATCH /users/@me` with only the fields that are set (the reply mention preference,
    /// Desktop shell 14). Answered with [`ApiResult::Me`](crate::ApiResult::Me): the user as
    /// changed.
    PatchMe(Box<UserPatch>),
    /// `PATCH /users/@me` from Settings → Profile (Profile plan, Task 3; spec §5.1, §6.1):
    /// only the changed members of `patch`, an emptied text or a removed picture as `null`.
    /// `avatar` and `banner`, when set, are files the runtime reads and sends as
    /// `data:<content_type>;base64,…` in `patch.avatar` / `patch.banner`. A username change
    /// goes through the identity check, whose answer (`sudo`) the runtime merges into the
    /// body and drops. Answered with
    /// [`ApiResult::ProfileSaved`](crate::ApiResult::ProfileSaved), never `Me`. Until Profile
    /// plan Task 8 the runtime fails it with 501 `CLIENT_NOT_WIRED`.
    UpdateProfile {
        patch: Box<UserPatch>,
        avatar: Option<FileRef>,
        banner: Option<FileRef>,
        sudo: Option<SudoAnswer>,
    },
    /// `POST /users/@me/profile-badges/preview` (#1095): the badges the user holds with
    /// whether these settings hide them. Answered with
    /// [`ApiResult::ProfileBadgePreview`](crate::ApiResult::ProfileBadgePreview).
    PreviewProfileBadges(fluxer_proto::models::ProfileBadgePreviewRequest),

    // User settings (Settings plan Task 5; spec §5.3, §8, §9), carried out by the runtime's
    // `account_rt.rs` and `settings_rt.rs` (Settings plan Task 14). The identity check's
    // answer (`sudo`), where there is one, is merged into the body by the runtime and
    // dropped.
    /// `PATCH /users/@me/settings` from the settings write queue
    /// ([`settings::queue`](crate::settings::queue)). With `prefs_base` the runtime adds
    /// `synced_preferences_base_hash`: the lowercase hex SHA-256 of those bytes. Answered
    /// with [`ApiResult::UserSettingsWritten`](crate::ApiResult::UserSettingsWritten) with the
    /// same `seq`.
    WriteUserSettings {
        seq: u64,
        patch: Box<UserSettingsPatch>,
        prefs_base: Option<PrefsBase>,
    },
    /// `GET /users/@me/settings` (after a `SYNCED_PREFERENCES_CONFLICT`). Answered with
    /// [`ApiResult::UserSettingsFetched`](crate::ApiResult::UserSettingsFetched).
    FetchUserSettings,
    /// `POST /users/@me/password` (identity check). The runtime swaps the token (spec §8.2)
    /// and answers [`ApiResult::PasswordChanged`](crate::ApiResult::PasswordChanged).
    ChangePassword {
        new_password: SecretString,
        sudo: Option<SudoAnswer>,
    },
    /// `GET /users/@me/recovery-kit`. Answered with
    /// [`ApiResult::RecoveryKitStatus`](crate::ApiResult::RecoveryKitStatus).
    FetchRecoveryKitStatus,
    /// `POST /users/@me/recovery-kit` (identity check). Answered with
    /// [`ApiResult::RecoveryKitCreated`](crate::ApiResult::RecoveryKitCreated).
    CreateRecoveryKit {
        sudo: Option<SudoAnswer>,
    },
    /// `GET /auth/sessions`. Answered with [`ApiResult::Sessions`](crate::ApiResult::Sessions).
    FetchSessions,
    /// `POST /auth/sessions/logout` with `session_id_hashes` (at most 100; identity check).
    /// Answered with [`ApiResult::SessionsLoggedOut`](crate::ApiResult::SessionsLoggedOut).
    LogoutSessions {
        session_id_hashes: Private<Vec<String>>,
        sudo: Option<SudoAnswer>,
    },
    /// `POST /users/@me/mfa/totp/enable` with the secret the runtime prepared and `code`
    /// (identity check). Answered with
    /// [`ApiResult::TotpEnabled`](crate::ApiResult::TotpEnabled).
    EnableTotp {
        code: SecretString,
        sudo: Option<SudoAnswer>,
    },
    /// `POST /users/@me/mfa/totp/disable` with `code`, an authenticator or backup code,
    /// which is also the identity proof. Answered with
    /// [`ApiResult::TotpDisabled`](crate::ApiResult::TotpDisabled).
    DisableTotp {
        code: SecretString,
        sudo: Option<SudoAnswer>,
    },
    /// `POST /users/@me/mfa/backup-codes` (identity check). Answered with
    /// [`ApiResult::BackupCodes`](crate::ApiResult::BackupCodes).
    FetchBackupCodes {
        regenerate: bool,
        sudo: Option<SudoAnswer>,
    },
    /// `GET /users/@me/mfa/webauthn/credentials`. Answered with
    /// [`ApiResult::Passkeys`](crate::ApiResult::Passkeys).
    FetchPasskeys,
    /// `PATCH /users/@me/mfa/webauthn/credentials/{id}` (identity check). Answered with
    /// [`ApiResult::PasskeyRenamed`](crate::ApiResult::PasskeyRenamed).
    RenamePasskey {
        id: Private<String>,
        name: Private<String>,
        sudo: Option<SudoAnswer>,
    },
    /// `DELETE /users/@me/mfa/webauthn/credentials/{id}` (identity check). Answered with
    /// [`ApiResult::PasskeyDeleted`](crate::ApiResult::PasskeyDeleted).
    DeletePasskey {
        id: Private<String>,
        sudo: Option<SudoAnswer>,
    },
    /// `GET /oauth2/@me/authorizations`. Answered with
    /// [`ApiResult::Authorizations`](crate::ApiResult::Authorizations).
    FetchAuthorizations,
    /// `POST /oauth2/@me/authorizations/revoke` (1 to 100 ids). Answered with
    /// [`ApiResult::AuthorizationsRevoked`](crate::ApiResult::AuthorizationsRevoked).
    RevokeAuthorizations {
        application_ids: Vec<Snowflake>,
    },
    /// `POST /users/@me/disable` (identity check). Answered with
    /// [`ApiResult::AccountDisabled`](crate::ApiResult::AccountDisabled).
    DisableAccount {
        sudo: Option<SudoAnswer>,
    },
    /// `POST /users/@me/delete` (identity check). Answered with
    /// [`ApiResult::AccountDeleted`](crate::ApiResult::AccountDeleted).
    DeleteAccount {
        sudo: Option<SudoAnswer>,
    },
    /// `PUT /users/@me/settings/voice-activity-sharing`. Answered with
    /// [`ApiResult::VoiceActivitySharingSet`](crate::ApiResult::VoiceActivitySharingSet).
    SetVoiceActivitySharing {
        share_voice_activity: bool,
    },
    /// `POST /users/@me/harvest`, or `…/harvest/filtered` with `filter`. Answered with
    /// [`ApiResult::HarvestRequested`](crate::ApiResult::HarvestRequested).
    RequestHarvest {
        filter: Option<Box<MessageFilter>>,
    },
    /// `GET /users/@me/harvest/latest`. Answered with
    /// [`ApiResult::LatestHarvest`](crate::ApiResult::LatestHarvest).
    FetchLatestHarvest,
    /// `GET /users/@me/harvest/{id}/download`. Answered with
    /// [`ApiResult::HarvestDownload`](crate::ApiResult::HarvestDownload).
    FetchHarvestDownload {
        harvest_id: Snowflake,
    },
    /// `POST /users/@me/messages/bulk-delete-mine` (identity check). Answered with
    /// [`ApiResult::MessagesDeletionRequested`](crate::ApiResult::MessagesDeletionRequested).
    BulkDeleteMyMessages {
        filter: Box<MessageFilter>,
        sudo: Option<SudoAnswer>,
    },
    /// `POST /users/@me/preload-messages` with at most
    /// [`PreloadMessagesRequest::MAX_CHANNELS`](fluxer_proto::models::PreloadMessagesRequest::MAX_CHANNELS)
    /// DMs: the newest message of each, for the DM list's previews (#1259). Answered with
    /// [`ApiResult::PreloadedMessages`](crate::ApiResult::PreloadedMessages), which carries
    /// `serial` back.
    PreloadMessages {
        /// Which request of this store it is: a REST answer carries no request id, and the
        /// same DMs are asked again after a reconnect.
        serial: u64,
        channels: Vec<Snowflake>,
    },
    /// `GET /cosmetics/catalogue`: the instance banners and fonts (Member cosmetics plan,
    /// Task 20). Sent only while the account's server has member cosmetics. Answered with
    /// [`ApiResult::CosmeticsCatalogue`](crate::ApiResult::CosmeticsCatalogue).
    CosmeticsCatalogue,
    /// `GET /guilds/{id}/nameplates`: a community's own banners, for the picker (Member
    /// cosmetics plan, Task 20, Decision 10). Sent only while the account's server has
    /// member cosmetics. Answered with
    /// [`ApiResult::GuildNameplates`](crate::ApiResult::GuildNameplates).
    GuildNameplates(Snowflake),
    /// `PUT /guilds/{id}/members/@me/cosmetics`: the banner and font the user wears in that
    /// community (Member cosmetics plan, Task 21). Answered with
    /// [`ApiResult::MemberCosmeticsSaved`](crate::ApiResult::MemberCosmeticsSaved).
    SetMemberCosmetics {
        guild_id: Snowflake,
        choice: SetCosmetics,
    },
    /// `PUT /users/@me/cosmetics/everywhere` (202): the same choice in every community the
    /// user is in (Task 21). Answered with
    /// [`ApiResult::CosmeticsEverywhere`](crate::ApiResult::CosmeticsEverywhere).
    SetCosmeticsEverywhere(SetCosmetics),
    /// `POST /guilds/{id}/nameplates`: upload a banner, already checked (Task 21). The
    /// runtime reads `image` and sends it as `data:<type>;base64,…`. Answered with
    /// [`ApiResult::NameplateCreated`](crate::ApiResult::NameplateCreated).
    CreateNameplate {
        guild_id: Snowflake,
        name: String,
        image: FileRef,
    },
    /// `PATCH /guilds/{gid}/nameplates/{id}` (Task 21). Answered with
    /// [`ApiResult::NameplateRenamed`](crate::ApiResult::NameplateRenamed).
    RenameNameplate {
        guild_id: Snowflake,
        nameplate_id: Snowflake,
        name: String,
    },
    /// `DELETE /guilds/{gid}/nameplates/{id}` (Task 21). Answered with
    /// [`ApiResult::NameplateDeleted`](crate::ApiResult::NameplateDeleted).
    DeleteNameplate {
        guild_id: Snowflake,
        nameplate_id: Snowflake,
    },
    /// `DELETE /guilds/{gid}/members/{uid}/cosmetics`: a moderator takes a member's banner
    /// and font off in that community (Task 21). Answered with
    /// [`ApiResult::MemberCosmeticsReset`](crate::ApiResult::MemberCosmeticsReset).
    ResetMemberCosmetics {
        guild_id: Snowflake,
        user_id: Snowflake,
        reset: ResetCosmetics,
    },
    /// `GET /guilds/{id}/nameplate-blocklist`: the banners from other communities this one
    /// refuses (Task 21). Answered with
    /// [`ApiResult::NameplateBlocklist`](crate::ApiResult::NameplateBlocklist).
    NameplateBlocklist(Snowflake),
    /// `PUT /guilds/{id}/nameplate-blocklist`: replaces the community's blocklist, at most
    /// [`NameplateBlocklist::MAX_IDS`](fluxer_proto::models::NameplateBlocklist::MAX_IDS)
    /// ids (Task 21). Answered with
    /// [`ApiResult::NameplateBlocklistSaved`](crate::ApiResult::NameplateBlocklistSaved).
    SetNameplateBlocklist {
        guild_id: Snowflake,
        nameplate_ids: Vec<Snowflake>,
    },
    /// `POST /game-icons/steam/lookup` `{app_id}` (the id is never in a URL): the icon the
    /// instance stored for the Steam game the own presence shows (game icons spec §6.7), asked by
    /// [`games::icons`](crate::games::icons) only while
    /// [`Session::game_icons`](crate::Session::game_icons) holds. Answered with
    /// [`ApiResult::OwnGameIcon`](crate::ApiResult::OwnGameIcon); a failure is the usual
    /// [`CoreEvent::EffectFailed`](crate::CoreEvent::EffectFailed). Its `Debug` names no id.
    OwnGameIcon {
        app_id: crate::games::icons::SteamAppId,
    },
    /// `GET /users/@me/nameplates`: the user's own name banners and limits (personal name
    /// banners client plan, Task 3). Sent only while
    /// [`App::personal_nameplates_live`](crate::App::personal_nameplates_live). Answered with
    /// [`ApiResult::PersonalNameplates`](crate::ApiResult::PersonalNameplates).
    PersonalNameplates,
    /// `POST /users/@me/nameplates` `{image}`: upload the user's own banner, already checked.
    /// The runtime reads `file` and sends it as `data:<type>;base64,…`. Answered with
    /// [`ApiResult::PersonalNameplateUploaded`](crate::ApiResult::PersonalNameplateUploaded).
    UploadPersonalNameplate {
        file: FileRef,
    },
    /// `PUT /users/@me/nameplates/{slot}` `{image}`: a new picture for the banner in the
    /// user's `slot` (the path names the slot, never the banner id). Answered with
    /// [`ApiResult::PersonalNameplateReplaced`](crate::ApiResult::PersonalNameplateReplaced).
    ReplacePersonalNameplate {
        slot: u8,
        file: FileRef,
    },
    /// `DELETE /users/@me/nameplates/{slot}` (204). Answered with
    /// [`ApiResult::PersonalNameplateDeleted`](crate::ApiResult::PersonalNameplateDeleted).
    DeletePersonalNameplate {
        slot: u8,
    },
    /// `GET /guilds/{id}/members/@me/cosmetics`: the user's own choices in that community.
    /// Answered with [`ApiResult::MyGuildCosmetics`](crate::ApiResult::MyGuildCosmetics).
    MyGuildCosmetics {
        guild_id: Snowflake,
    },
    /// `GET /guild-tags/{guild_id}` (community tags, #1530): the tag card. Answered with
    /// [`ApiResult::GuildTagCard`](crate::ApiResult::GuildTagCard); a 404 means the community
    /// has no tag (any more).
    GuildTagCard {
        guild_id: Snowflake,
    },
    /// `PUT /guilds/{guild_id}/tag`: sets the community's tag. Answered with
    /// [`ApiResult::GuildTagSaved`](crate::ApiResult::GuildTagSaved).
    SetGuildTag {
        guild_id: Snowflake,
        request: Box<fluxer_proto::models::GuildTagRequest>,
    },
    /// `DELETE /guilds/{guild_id}/tag`: removes it. Answered with
    /// [`ApiResult::GuildTagSaved`](crate::ApiResult::GuildTagSaved) (`removed`).
    RemoveGuildTag {
        guild_id: Snowflake,
    },
    /// `PUT /users/@me/guild-tag`: the tag the user wears, or none. Answered with
    /// [`ApiResult::GuildTagWorn`](crate::ApiResult::GuildTagWorn).
    WearGuildTag(fluxer_proto::models::WearGuildTagRequest),
    /// `GET /users/@me/guild-tag`: the tag the user chose (the Profile selector's answer, true
    /// while READY and `USER_UPDATE` say `null` for a hidden profile). Answered with
    /// [`ApiResult::OwnGuildTag`](crate::ApiResult::OwnGuildTag).
    OwnGuildTag,
    /// `POST /read-states/unread-counts` (unread counts spec §5.4, the fork only): how many
    /// messages are unread in 1 to 100 community channels. Sent only while
    /// [`App::unread_counts_supported`](crate::App::unread_counts_supported) holds; there is
    /// no probe ([`is_unread_counts`](Self::is_unread_counts)). Answered with
    /// [`ApiResult::UnreadCounts`](crate::ApiResult::UnreadCounts).
    UnreadCounts(fluxer_proto::models::UnreadCountsRequest),
}

impl ApiRequest {
    /// Whether this is an unread counts request (unread counts spec §5.1): the route the
    /// server advertises with `unread_counts` in a live READY. The store sends none while
    /// [`App::unread_counts_supported`](crate::App::unread_counts_supported) is `false`
    /// (`tests/unread_counts_capability.rs`, `no_unread_count_request_without_capability`).
    #[must_use]
    pub fn is_unread_counts(&self) -> bool {
        matches!(self, Self::UnreadCounts(_))
    }

    /// Whether this is a community tag request (#1530): one of the routes the server
    /// advertises with `guild_tags` in a live READY. None leaves the store unless
    /// [`App::guild_tags_live`](crate::App::guild_tags_live) ([`gate_tags`]).
    #[must_use]
    pub fn needs_guild_tags(&self) -> bool {
        matches!(
            self,
            Self::GuildTagCard { .. }
                | Self::SetGuildTag { .. }
                | Self::RemoveGuildTag { .. }
                | Self::WearGuildTag(_)
                | Self::OwnGuildTag
        )
    }

    /// Whether the server may refuse this request with `SUDO_MODE_REQUIRED` and accept it
    /// again with the identity check's answer: `UpdateGuild`, `DeleteGuild` and
    /// `TransferOwnership` (Server administration spec §3.9), `UpdateProfile` (a username
    /// change, Profile spec §6.4), and the account's and privacy's requests marked so
    /// (Settings spec §8, §9.4).
    #[must_use]
    pub fn is_sudo_capable(&self) -> bool {
        matches!(
            self,
            Self::UpdateGuild { .. }
                | Self::DeleteGuild { .. }
                | Self::TransferOwnership { .. }
                | Self::UpdateProfile { .. }
                | Self::ChangePassword { .. }
                | Self::CreateRecoveryKit { .. }
                | Self::LogoutSessions { .. }
                | Self::EnableTotp { .. }
                | Self::DisableTotp { .. }
                | Self::FetchBackupCodes { .. }
                | Self::RenamePasskey { .. }
                | Self::DeletePasskey { .. }
                | Self::DisableAccount { .. }
                | Self::DeleteAccount { .. }
                | Self::BulkDeleteMyMessages { .. }
        )
    }

    /// Whether this is a member cosmetics request (Member cosmetics plan, Task 19): one of
    /// the routes the server advertises with `features.member_cosmetics` and READY's
    /// `member_cosmetics`. An account sends none while
    /// [`App::cosmetics_supported`](crate::App::cosmetics_supported) is `false` (there is no
    /// probe; `tests/cosmetics_capability.rs`, `no_cosmetics_request_without_capability`).
    /// Every variant is sorted here, with no catch-all arm: a new request does not compile
    /// until it is placed (plan Tasks 20–21; `tests/cosmetics_capability.rs`,
    /// `every_cosmetics_request_is_marked`, checks the cosmetics ones).
    #[must_use]
    pub fn is_cosmetics(&self) -> bool {
        match self {
            Self::CosmeticsCatalogue
            | Self::GuildNameplates(_)
            | Self::SetMemberCosmetics { .. }
            | Self::SetCosmeticsEverywhere(_)
            | Self::CreateNameplate { .. }
            | Self::RenameNameplate { .. }
            | Self::DeleteNameplate { .. }
            | Self::ResetMemberCosmetics { .. }
            | Self::NameplateBlocklist(_)
            | Self::SetNameplateBlocklist { .. } => true,
            // Personal name banners: cosmetics requests too, so they also wait for member
            // cosmetics; their own capability is `needs_personal_nameplates`.
            Self::PersonalNameplates
            | Self::UploadPersonalNameplate { .. }
            | Self::ReplacePersonalNameplate { .. }
            | Self::DeletePersonalNameplate { .. }
            | Self::MyGuildCosmetics { .. } => true,
            // Game icons have their own capability (`Session::game_icons`) and their own
            // test of it (`tests/game_icons_capability.rs`).
            Self::OwnGameIcon { .. } => false,
            // Community tags have their own capability (`Session::guild_tags`, #1530).
            Self::GuildTagCard { .. }
            | Self::SetGuildTag { .. }
            | Self::RemoveGuildTag { .. }
            | Self::WearGuildTag(_)
            | Self::OwnGuildTag => false,
            Self::Discover
            | Self::Login { .. }
            | Self::LoginTotp { .. }
            | Self::StartBrowserSignIn { .. }
            | Self::PollBrowserSignIn { .. }
            | Self::CancelBrowserSignIn { .. }
            | Self::Identify { .. }
            | Self::SendSignInCode { .. }
            | Self::VerifySignInCode { .. }
            | Self::Register(_)
            | Self::Logout
            | Self::RevokeLogin { .. }
            | Self::FetchExperimentAssignments { .. }
            | Self::Me
            | Self::FetchMessages { .. }
            | Self::SendMessage { .. }
            | Self::EditMessage { .. }
            | Self::DeleteMessage { .. }
            | Self::Typing { .. }
            | Self::Ack { .. }
            | Self::CallEligibility { .. }
            | Self::Ring { .. }
            | Self::StopRinging { .. }
            | Self::EndCall { .. }
            | Self::FetchGuildSounds { .. }
            | Self::FetchDefaultSounds
            | Self::ProbeSoundboard { .. }
            | Self::SendSound { .. }
            | Self::CreateSound { .. }
            | Self::UpdateSound { .. }
            | Self::DeleteSound { .. }
            | Self::FetchEntranceSounds
            | Self::PostEntranceSound { .. }
            | Self::UploadEntranceSound { .. }
            | Self::RenameEntranceSound { .. }
            | Self::DeleteEntranceSound { .. }
            | Self::PutEntranceSoundSelection { .. }
            | Self::FetchMedia { .. }
            | Self::FetchProfile { .. }
            | Self::FetchCachedProfile { .. }
            | Self::OpenDm { .. }
            | Self::UpdateMemberVoice { .. }
            | Self::UploadStreamPreview { .. }
            | Self::FetchStreamPreview { .. }
            | Self::SendRichMessage { .. }
            | Self::PatchMessage { .. }
            | Self::AckManual { .. }
            | Self::DeleteAttachment { .. }
            | Self::RefreshAttachmentUrls { .. }
            | Self::AddReaction { .. }
            | Self::RemoveOwnReaction { .. }
            | Self::RemoveUserReaction { .. }
            | Self::RemoveEmojiReactions { .. }
            | Self::RemoveAllReactions { .. }
            | Self::FetchReactionUsers { .. }
            | Self::FetchMessage { .. }
            | Self::VotePoll { .. }
            | Self::FetchPollVoters { .. }
            | Self::EndPoll { .. }
            | Self::FetchPins { .. }
            | Self::Pin { .. }
            | Self::Unpin { .. }
            | Self::AckPins { .. }
            | Self::SearchMessages(..)
            | Self::Favorites(..)
            | Self::FetchSavedMessages { .. }
            | Self::FetchSavedState { .. }
            | Self::SaveMessage { .. }
            | Self::UnsaveMessage { .. }
            | Self::FetchRecentMentions(..)
            | Self::DeleteRecentMention { .. }
            | Self::CreateGroupDm(..)
            | Self::AddRecipient { .. }
            | Self::RemoveRecipient { .. }
            | Self::EditChannel { .. }
            | Self::EditGroupDmIcon { .. }
            | Self::CloseChannel { .. }
            | Self::FetchRelationships
            | Self::PatchUserSettings(..)
            | Self::FetchGifsFeatured { .. }
            | Self::FetchGifsTrending { .. }
            | Self::SearchGifs { .. }
            | Self::SuggestGifs { .. }
            | Self::RegisterGifShare { .. }
            | Self::FetchMemes
            | Self::SaveMemeFromMessage { .. }
            | Self::DeleteMeme { .. }
            | Self::FetchGuildEmojis { .. }
            | Self::FetchGuildStickers { .. }
            | Self::CreateThreadFromMessage { .. }
            | Self::CreateThread { .. }
            | Self::FetchActiveThreads { .. }
            | Self::JoinThread { .. }
            | Self::LeaveThread { .. }
            | Self::FetchChannel { .. }
            | Self::CreateForumPost { .. }
            | Self::SearchThreads { .. }
            | Self::PostData { .. }
            | Self::ArchivedThreads { .. }
            | Self::EditThread { .. }
            | Self::DeleteChannel { .. }
            | Self::AddThreadMember { .. }
            | Self::RemoveThreadMember { .. }
            | Self::PatchThreadMemberSettings { .. }
            | Self::Crosspost { .. }
            | Self::CrosspostSource { .. }
            | Self::FollowChannel { .. }
            | Self::PurgeNotes { .. }
            | Self::PatchUserGuildSettings { .. }
            | Self::AckReadStates(..)
            | Self::UnreadCounts(..)
            | Self::SendFriendRequestByTag(..)
            | Self::SendFriendRequest { .. }
            | Self::AcceptFriendRequest { .. }
            | Self::BlockUser { .. }
            | Self::RemoveRelationship { .. }
            | Self::SetFriendNickname { .. }
            | Self::FetchInvite { .. }
            | Self::AcceptInvite { .. }
            | Self::CreateChannelInvite { .. }
            | Self::FetchChannelInvites { .. }
            | Self::CreateGuild { .. }
            | Self::FetchTemplate { .. }
            | Self::CreateGuildChannel { .. }
            | Self::LeaveGuild { .. }
            | Self::LeaveGroupDm { .. }
            | Self::FetchReportFlow { .. }
            | Self::SubmitMessageReport(..)
            | Self::ReportMessageLegacy(..)
            | Self::FetchUserNote { .. }
            | Self::FetchUserNotes
            | Self::PutUserNote { .. }
            | Self::PinDm { .. }
            | Self::UpdateGuild { .. }
            | Self::DeleteGuild { .. }
            | Self::TransferOwnership { .. }
            | Self::CreateRole { .. }
            | Self::UpdateRole { .. }
            | Self::DeleteRole { .. }
            | Self::UpdateRolePositions { .. }
            | Self::UpdateChannel { .. }
            | Self::UpdateChannelPositions { .. }
            | Self::FetchFollowerStats { .. }
            | Self::UpdateMember { .. }
            | Self::UpdateOwnMember { .. }
            | Self::UpdateOwnMemberProfile { .. }
            | Self::AddMemberRole { .. }
            | Self::RemoveMemberRole { .. }
            | Self::AddOwnMemberRole { .. }
            | Self::RemoveOwnMemberRole { .. }
            | Self::UpdateSelfAssignableRoleSections { .. }
            | Self::KickMember { .. }
            | Self::BanMember { .. }
            | Self::FetchBans { .. }
            | Self::UnbanMember { .. }
            | Self::SearchMembers { .. }
            | Self::FetchGuildInvites { .. }
            | Self::DeleteInvite { .. }
            | Self::FetchRtcRegions { .. }
            | Self::PatchMe(..)
            | Self::UpdateProfile { .. }
            | Self::PreviewProfileBadges(_)
            | Self::WriteUserSettings { .. }
            | Self::FetchUserSettings
            | Self::ChangePassword { .. }
            | Self::FetchRecoveryKitStatus
            | Self::CreateRecoveryKit { .. }
            | Self::FetchSessions
            | Self::LogoutSessions { .. }
            | Self::EnableTotp { .. }
            | Self::DisableTotp { .. }
            | Self::FetchBackupCodes { .. }
            | Self::FetchPasskeys
            | Self::RenamePasskey { .. }
            | Self::DeletePasskey { .. }
            | Self::FetchAuthorizations
            | Self::RevokeAuthorizations { .. }
            | Self::DisableAccount { .. }
            | Self::DeleteAccount { .. }
            | Self::SetVoiceActivitySharing { .. }
            | Self::RequestHarvest { .. }
            | Self::FetchLatestHarvest
            | Self::FetchHarvestDownload { .. }
            | Self::BulkDeleteMyMessages { .. }
            | Self::PreloadMessages { .. }
            | Self::RecoverAccount(_)
            | Self::ConfirmWebApp { .. }
            | Self::FetchStatusPage { .. }
            | Self::CheckResetToken(_)
            | Self::ForgotPassword(_)
            | Self::UsernameSuggestions { .. }
            | Self::CheckUsernameTag { .. }
            | Self::UsernameAvailability { .. }
            | Self::ResetPassword { .. } => false,
        }
    }

    /// Whether this is a personal name banner request (personal name banners client plan,
    /// Decision 1): one of the routes the server advertises with `personal_nameplates` in a
    /// READY. The store emits none unless
    /// [`App::personal_nameplates_live`](crate::App::personal_nameplates_live) holds; one
    /// made while it does not is dropped before it leaves (`App::run`), and the requests that
    /// only **carry** a personal field (`SetMemberCosmetics`, `SetCosmeticsEverywhere`,
    /// `ResetMemberCosmetics`, `UpdateGuild`) are `false` here and lose that field instead
    /// ([`strip_personal_fields`]). Every variant is sorted, with no catch-all arm, as in
    /// [`is_cosmetics`](Self::is_cosmetics) (`tests/personal_capability.rs`,
    /// `needs_personal_is_exhaustive`).
    #[must_use]
    pub fn needs_personal_nameplates(&self) -> bool {
        match self {
            Self::PersonalNameplates
            | Self::UploadPersonalNameplate { .. }
            | Self::ReplacePersonalNameplate { .. }
            | Self::DeletePersonalNameplate { .. }
            | Self::MyGuildCosmetics { .. } => true,
            Self::CosmeticsCatalogue
            | Self::GuildNameplates(_)
            | Self::SetMemberCosmetics { .. }
            | Self::SetCosmeticsEverywhere(_)
            | Self::CreateNameplate { .. }
            | Self::RenameNameplate { .. }
            | Self::DeleteNameplate { .. }
            | Self::ResetMemberCosmetics { .. }
            | Self::NameplateBlocklist(_)
            | Self::SetNameplateBlocklist { .. }
            | Self::OwnGameIcon { .. }
            | Self::GuildTagCard { .. }
            | Self::SetGuildTag { .. }
            | Self::RemoveGuildTag { .. }
            | Self::WearGuildTag(_)
            | Self::OwnGuildTag
            | Self::Discover
            | Self::Login { .. }
            | Self::LoginTotp { .. }
            | Self::StartBrowserSignIn { .. }
            | Self::PollBrowserSignIn { .. }
            | Self::CancelBrowserSignIn { .. }
            | Self::Identify { .. }
            | Self::SendSignInCode { .. }
            | Self::VerifySignInCode { .. }
            | Self::Register(_)
            | Self::Logout
            | Self::RevokeLogin { .. }
            | Self::FetchExperimentAssignments { .. }
            | Self::Me
            | Self::FetchMessages { .. }
            | Self::SendMessage { .. }
            | Self::EditMessage { .. }
            | Self::DeleteMessage { .. }
            | Self::Typing { .. }
            | Self::Ack { .. }
            | Self::CallEligibility { .. }
            | Self::Ring { .. }
            | Self::StopRinging { .. }
            | Self::EndCall { .. }
            | Self::FetchGuildSounds { .. }
            | Self::FetchDefaultSounds
            | Self::ProbeSoundboard { .. }
            | Self::SendSound { .. }
            | Self::CreateSound { .. }
            | Self::UpdateSound { .. }
            | Self::DeleteSound { .. }
            | Self::FetchEntranceSounds
            | Self::PostEntranceSound { .. }
            | Self::UploadEntranceSound { .. }
            | Self::RenameEntranceSound { .. }
            | Self::DeleteEntranceSound { .. }
            | Self::PutEntranceSoundSelection { .. }
            | Self::FetchMedia { .. }
            | Self::FetchProfile { .. }
            | Self::FetchCachedProfile { .. }
            | Self::OpenDm { .. }
            | Self::UpdateMemberVoice { .. }
            | Self::UploadStreamPreview { .. }
            | Self::FetchStreamPreview { .. }
            | Self::SendRichMessage { .. }
            | Self::PatchMessage { .. }
            | Self::AckManual { .. }
            | Self::DeleteAttachment { .. }
            | Self::RefreshAttachmentUrls { .. }
            | Self::AddReaction { .. }
            | Self::RemoveOwnReaction { .. }
            | Self::RemoveUserReaction { .. }
            | Self::RemoveEmojiReactions { .. }
            | Self::RemoveAllReactions { .. }
            | Self::FetchReactionUsers { .. }
            | Self::FetchMessage { .. }
            | Self::VotePoll { .. }
            | Self::FetchPollVoters { .. }
            | Self::EndPoll { .. }
            | Self::FetchPins { .. }
            | Self::Pin { .. }
            | Self::Unpin { .. }
            | Self::AckPins { .. }
            | Self::SearchMessages(..)
            | Self::Favorites(..)
            | Self::FetchSavedMessages { .. }
            | Self::FetchSavedState { .. }
            | Self::SaveMessage { .. }
            | Self::UnsaveMessage { .. }
            | Self::FetchRecentMentions(..)
            | Self::DeleteRecentMention { .. }
            | Self::CreateGroupDm(..)
            | Self::AddRecipient { .. }
            | Self::RemoveRecipient { .. }
            | Self::EditChannel { .. }
            | Self::EditGroupDmIcon { .. }
            | Self::CloseChannel { .. }
            | Self::FetchRelationships
            | Self::PatchUserSettings(..)
            | Self::FetchGifsFeatured { .. }
            | Self::FetchGifsTrending { .. }
            | Self::SearchGifs { .. }
            | Self::SuggestGifs { .. }
            | Self::RegisterGifShare { .. }
            | Self::FetchMemes
            | Self::SaveMemeFromMessage { .. }
            | Self::DeleteMeme { .. }
            | Self::FetchGuildEmojis { .. }
            | Self::FetchGuildStickers { .. }
            | Self::CreateThreadFromMessage { .. }
            | Self::CreateThread { .. }
            | Self::FetchActiveThreads { .. }
            | Self::JoinThread { .. }
            | Self::LeaveThread { .. }
            | Self::FetchChannel { .. }
            | Self::CreateForumPost { .. }
            | Self::SearchThreads { .. }
            | Self::PostData { .. }
            | Self::ArchivedThreads { .. }
            | Self::EditThread { .. }
            | Self::DeleteChannel { .. }
            | Self::AddThreadMember { .. }
            | Self::RemoveThreadMember { .. }
            | Self::PatchThreadMemberSettings { .. }
            | Self::Crosspost { .. }
            | Self::CrosspostSource { .. }
            | Self::FollowChannel { .. }
            | Self::PurgeNotes { .. }
            | Self::PatchUserGuildSettings { .. }
            | Self::AckReadStates(..)
            | Self::UnreadCounts(..)
            | Self::SendFriendRequestByTag(..)
            | Self::SendFriendRequest { .. }
            | Self::AcceptFriendRequest { .. }
            | Self::BlockUser { .. }
            | Self::RemoveRelationship { .. }
            | Self::SetFriendNickname { .. }
            | Self::FetchInvite { .. }
            | Self::AcceptInvite { .. }
            | Self::CreateChannelInvite { .. }
            | Self::FetchChannelInvites { .. }
            | Self::CreateGuild { .. }
            | Self::FetchTemplate { .. }
            | Self::CreateGuildChannel { .. }
            | Self::LeaveGuild { .. }
            | Self::LeaveGroupDm { .. }
            | Self::FetchReportFlow { .. }
            | Self::SubmitMessageReport(..)
            | Self::ReportMessageLegacy(..)
            | Self::FetchUserNote { .. }
            | Self::FetchUserNotes
            | Self::PutUserNote { .. }
            | Self::PinDm { .. }
            | Self::UpdateGuild { .. }
            | Self::DeleteGuild { .. }
            | Self::TransferOwnership { .. }
            | Self::CreateRole { .. }
            | Self::UpdateRole { .. }
            | Self::DeleteRole { .. }
            | Self::UpdateRolePositions { .. }
            | Self::UpdateChannel { .. }
            | Self::UpdateChannelPositions { .. }
            | Self::FetchFollowerStats { .. }
            | Self::UpdateMember { .. }
            | Self::UpdateOwnMember { .. }
            | Self::UpdateOwnMemberProfile { .. }
            | Self::AddMemberRole { .. }
            | Self::RemoveMemberRole { .. }
            | Self::AddOwnMemberRole { .. }
            | Self::RemoveOwnMemberRole { .. }
            | Self::UpdateSelfAssignableRoleSections { .. }
            | Self::KickMember { .. }
            | Self::BanMember { .. }
            | Self::FetchBans { .. }
            | Self::UnbanMember { .. }
            | Self::SearchMembers { .. }
            | Self::FetchGuildInvites { .. }
            | Self::DeleteInvite { .. }
            | Self::FetchRtcRegions { .. }
            | Self::PatchMe(..)
            | Self::UpdateProfile { .. }
            | Self::PreviewProfileBadges(_)
            | Self::WriteUserSettings { .. }
            | Self::FetchUserSettings
            | Self::ChangePassword { .. }
            | Self::FetchRecoveryKitStatus
            | Self::CreateRecoveryKit { .. }
            | Self::FetchSessions
            | Self::LogoutSessions { .. }
            | Self::EnableTotp { .. }
            | Self::DisableTotp { .. }
            | Self::FetchBackupCodes { .. }
            | Self::FetchPasskeys
            | Self::RenamePasskey { .. }
            | Self::DeletePasskey { .. }
            | Self::FetchAuthorizations
            | Self::RevokeAuthorizations { .. }
            | Self::DisableAccount { .. }
            | Self::DeleteAccount { .. }
            | Self::SetVoiceActivitySharing { .. }
            | Self::RequestHarvest { .. }
            | Self::FetchLatestHarvest
            | Self::FetchHarvestDownload { .. }
            | Self::BulkDeleteMyMessages { .. }
            | Self::PreloadMessages { .. }
            | Self::RecoverAccount(_)
            | Self::ConfirmWebApp { .. }
            | Self::FetchStatusPage { .. }
            | Self::CheckResetToken(_)
            | Self::ForgotPassword(_)
            | Self::UsernameSuggestions { .. }
            | Self::CheckUsernameTag { .. }
            | Self::UsernameAvailability { .. }
            | Self::ResetPassword { .. } => false,
        }
    }
}

/// The text of the failure a personal request dropped by the gate is answered with: the
/// store's own words, naming nothing of the request.
pub const PERSONAL_NOT_AVAILABLE: &str =
    "Personal name banners are not available on this connection right now.";

/// Takes the personal name banner parts out of `req` unless `live` (personal name banners
/// client plan, Decision 1): what the store sends a server whose READY on this connection did
/// not list `personal_nameplates`. `SetCosmetics.personal_nameplate_id`,
/// `ResetCosmetics.personal_nameplate` and `GuildUpdateRequest.nameplate_flags` go; a
/// personal request ([`ApiRequest::needs_personal_nameplates`]) goes as a whole.
///
/// Returns whether anything is left to send: `false` for a personal request, and for a request
/// that carried a personal part and nothing else (it would be an empty write). A request that
/// never had a personal part is left as it is, an empty one included, so a server without the
/// feature sees exactly today's traffic. Only the variants that hold one of those three types
/// can carry a personal part (`tests/personal_capability.rs` checks that each is matched here).
pub fn strip_personal_fields(req: &mut ApiRequest, live: bool) -> bool {
    if live {
        return true;
    }
    if req.needs_personal_nameplates() {
        return false;
    }
    match req {
        ApiRequest::SetMemberCosmetics { choice, .. }
        | ApiRequest::SetCosmeticsEverywhere(choice) => {
            if choice.personal_nameplate_id.is_keep() {
                return true;
            }
            *choice = choice.without_personal();
            // A flag part keeps the request alive (it has its own gate).
            !choice.changes_nothing()
        }
        ApiRequest::ResetMemberCosmetics { reset, .. } => {
            if !reset.personal_nameplate {
                return true;
            }
            reset.personal_nameplate = false;
            !reset.removes_nothing()
        }
        ApiRequest::UpdateGuild {
            request,
            icon,
            banner,
            ..
        } => strip_nameplate_bits(
            request,
            NameplateFlags::HIDE_PERSONAL,
            icon.is_some() || banner.is_some(),
        ),
        _ => true,
    }
}

/// Takes the switch of `bit` out of `request`'s `nameplate_flags`: without a mask (the legacy
/// PATCH, bit 0 alone) the whole field goes when `bit` is bit 0; with one, `bit` leaves the
/// mask and the value, and both go once the mask is empty. Whether anything is left to send
/// (`other`: an image goes with it). A request without the bit is left as it is.
fn strip_nameplate_bits(request: &mut GuildUpdateRequest, bit: u32, other: bool) -> bool {
    let Some(flags) = request.nameplate_flags else {
        return true;
    };
    let mask = request
        .nameplate_flags_mask
        .unwrap_or(NameplateFlags::HIDE_PERSONAL);
    if mask & bit == 0 {
        return true;
    }
    let left = mask & !bit;
    if left == 0 {
        request.nameplate_flags = None;
        request.nameplate_flags_mask = None;
    } else {
        request.nameplate_flags = Some(NameplateFlags::from_bits(flags.bits() & left));
        request.nameplate_flags_mask = Some(left);
    }
    let empty = GuildUpdateRequest {
        sudo: request.sudo.clone(),
        ..GuildUpdateRequest::default()
    };
    *request != empty || other
}

/// The text of the failure a flag request dropped by the gate is answered with.
pub const FLAGS_NOT_AVAILABLE: &str =
    "Flag banners are not available on this connection right now.";

/// Takes the flag banner parts out of `req` unless `live` (#1528, the rule of
/// [`strip_personal_fields`] for `flag_banners`): `SetCosmetics.flag`, `ResetCosmetics.flag`
/// and bit 2 of a `GuildUpdateRequest.nameplate_flags` (with its mask) go. Returns whether anything
/// is left to send; a request that never carried a flag part is left as it is, so a server
/// without the feature sees exactly today's traffic.
pub fn strip_flag_fields(req: &mut ApiRequest, live: bool) -> bool {
    if live {
        return true;
    }
    match req {
        ApiRequest::SetMemberCosmetics { choice, .. }
        | ApiRequest::SetCosmeticsEverywhere(choice) => {
            if choice.flag.is_keep() {
                return true;
            }
            *choice = choice.without_flag();
            !choice.changes_nothing()
        }
        ApiRequest::ResetMemberCosmetics { reset, .. } => {
            if !reset.flag {
                return true;
            }
            reset.flag = false;
            !reset.removes_nothing()
        }
        ApiRequest::UpdateGuild {
            request,
            icon,
            banner,
            ..
        } => strip_nameplate_bits(
            request,
            NameplateFlags::HIDE_FLAGS,
            icon.is_some() || banner.is_some(),
        ),
        _ => true,
    }
}

/// As [`gate_personal`], for flag banners ([`strip_flag_fields`], [`FLAGS_NOT_AVAILABLE`]).
pub(crate) fn gate_flags(effects: &mut Vec<Effect>, live: bool) -> Vec<CoreEvent> {
    if live {
        return Vec::new();
    }
    let mut failed = Vec::new();
    effects.retain_mut(|effect| {
        let Effect::Api { id, req } = effect else {
            return true;
        };
        let keep = strip_flag_fields(req, false);
        if !keep {
            tracing::debug!("a flag banner request was held back: no live capability");
            failed.push(CoreEvent::EffectFailed {
                id: *id,
                error: CoreError::Other(FLAGS_NOT_AVAILABLE.to_owned()),
            });
        }
        keep
    });
    failed
}

/// The text of the failure a community tag request dropped by the gate is answered with.
pub const TAGS_NOT_AVAILABLE: &str =
    "Community tags are not available on this connection right now.";

/// Takes the community tag parts out of `req` unless `live` (#1530, the rule of
/// [`strip_flag_fields`] for `guild_tags`): a tag request
/// ([`ApiRequest::needs_guild_tags`]) goes as a whole, bit 3 of a
/// `GuildUpdateRequest.nameplate_flags` (with its mask) goes. Returns whether anything is left
/// to send; a request that never carried a tag part is left as it is.
pub fn strip_tag_fields(req: &mut ApiRequest, live: bool) -> bool {
    if live {
        return true;
    }
    if req.needs_guild_tags() {
        return false;
    }
    match req {
        ApiRequest::UpdateGuild {
            request,
            icon,
            banner,
            ..
        } => strip_nameplate_bits(
            request,
            NameplateFlags::HIDE_OTHER_TAGS,
            icon.is_some() || banner.is_some(),
        ),
        _ => true,
    }
}

/// As [`gate_flags`], for community tags ([`strip_tag_fields`], [`TAGS_NOT_AVAILABLE`]).
pub(crate) fn gate_tags(effects: &mut Vec<Effect>, live: bool) -> Vec<CoreEvent> {
    if live {
        return Vec::new();
    }
    let mut failed = Vec::new();
    effects.retain_mut(|effect| {
        let Effect::Api { id, req } = effect else {
            return true;
        };
        let keep = strip_tag_fields(req, false);
        if !keep {
            tracing::debug!("a community tag request was held back: no live capability");
            failed.push(CoreEvent::EffectFailed {
                id: *id,
                error: CoreError::Other(TAGS_NOT_AVAILABLE.to_owned()),
            });
        }
        keep
    });
    failed
}

/// The text of the failure a request dropped by the community banner switch gate is answered
/// with (#1541).
pub const SWITCHES_NOT_AVAILABLE: &str =
    "These banner settings are not available on this connection right now.";

/// Takes `nameplate_flags` bits 1 and 4 (with their mask) out of a guild PATCH unless `live`
/// (#1541, the rule of [`strip_tag_fields`] for `nameplate_switches_external`). Returns whether
/// anything is left to send; a request that never carried either bit is left as it is.
pub fn strip_switch_fields(req: &mut ApiRequest, live: bool) -> bool {
    if live {
        return true;
    }
    match req {
        ApiRequest::UpdateGuild {
            request,
            icon,
            banner,
            ..
        } => {
            let other = icon.is_some() || banner.is_some();
            strip_nameplate_bits(request, NameplateFlags::HIDE_EXTERNAL, other)
                && strip_nameplate_bits(request, NameplateFlags::NO_WEAR_ELSEWHERE, other)
        }
        _ => true,
    }
}

/// As [`gate_tags`], for the community banner switches ([`strip_switch_fields`],
/// [`SWITCHES_NOT_AVAILABLE`]).
pub(crate) fn gate_switches(effects: &mut Vec<Effect>, live: bool) -> Vec<CoreEvent> {
    if live {
        return Vec::new();
    }
    let mut failed = Vec::new();
    effects.retain_mut(|effect| {
        let Effect::Api { id, req } = effect else {
            return true;
        };
        let keep = strip_switch_fields(req, false);
        if !keep {
            tracing::debug!("a banner switch request was held back: no live capability");
            failed.push(CoreEvent::EffectFailed {
                id: *id,
                error: CoreError::Other(SWITCHES_NOT_AVAILABLE.to_owned()),
            });
        }
        keep
    });
    failed
}

/// Every effect leaving the store passes here (`App::run`): unless `live`, the personal parts
/// of each request go ([`strip_personal_fields`]) and a request with nothing left is dropped;
/// `GET …/members/@me/cosmetics` is kept while flag banners are live (`flags_live`).
/// A dropped request is answered at once as failed ([`PERSONAL_NOT_AVAILABLE`]), so the
/// reducer that sent it is not left waiting; the returned events are those answers. The log
/// line names nothing of the request.
pub(crate) fn gate_personal(
    effects: &mut Vec<Effect>,
    live: bool,
    flags_live: bool,
) -> Vec<CoreEvent> {
    if live {
        return Vec::new();
    }
    let mut failed = Vec::new();
    effects.retain_mut(|effect| {
        let Effect::Api { id, req } = effect else {
            return true;
        };
        // The user's own choices in a community are flag banners' route too (`flag`,
        // `flag_displayed`): they go with that capability live.
        if flags_live && matches!(req, ApiRequest::MyGuildCosmetics { .. }) {
            return true;
        }
        let keep = strip_personal_fields(req, false);
        if !keep {
            tracing::debug!("a personal name banner request was held back: no live capability");
            failed.push(CoreEvent::EffectFailed {
                id: *id,
                error: CoreError::Other(PERSONAL_NOT_AVAILABLE.to_owned()),
            });
        }
        keep
    });
    failed
}

/// The media URLs of [`Effect::ForgetMedia`]. Its `Debug` gives their count only
/// (`2 urls`): the URLs name a banner.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MediaUrls(pub Vec<Url>);

impl std::fmt::Debug for MediaUrls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} urls", self.0.len())
    }
}

/// The navigation context known when an account emitted a desktop notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationScope {
    DirectMessages,
    Guild(Snowflake),
}

impl NotificationScope {
    pub(crate) const fn guild(self) -> Option<Snowflake> {
        match self {
            Self::DirectMessages => None,
            Self::Guild(guild) => Some(guild),
        }
    }
}

/// A desktop notification, as decided by [`notifications`](crate::notifications).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
    /// Selected when the notification is clicked.
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// Captured before the notification outlives a gateway refresh. `None` for a plain system notice.
    pub scope: Option<NotificationScope>,
    /// The author's avatar, a still PNG at 128 px (`NotificationIconURL.ts`, #54): the
    /// member's avatar for the guild, else the user's, else the default avatar
    /// ([`media_urls::notification_avatar`](crate::media_urls::notification_avatar)). The
    /// store always fills it; `None` only in notifications built elsewhere.
    pub icon: Option<AvatarSource>,
}

/// Collects the effects of one [`App::apply`](crate::App::apply) call and hands out
/// [`EffectId`]s. Every domain reducer receives the same collector.
#[derive(Debug)]
pub(crate) struct Effects<'a> {
    next_id: &'a mut u64,
    out: Vec<Effect>,
}

impl<'a> Effects<'a> {
    pub(crate) fn new(next_id: &'a mut u64) -> Self {
        Self {
            next_id,
            out: Vec::new(),
        }
    }

    /// Queues a REST call and returns the id its failure would be reported with.
    pub(crate) fn api(&mut self, req: ApiRequest) -> EffectId {
        let id = EffectId(self.take_id());
        self.out.push(Effect::Api { id, req });
        id
    }

    /// Starts a timer and returns the id it will fire with. Timer ids come from the same
    /// counter as effect ids (the [`Client`](crate::Client)'s), so no two timers share one and a
    /// reducer can tell its own timers from everyone else's by remembering the id.
    pub(crate) fn schedule(&mut self, after: Duration) -> TimerId {
        let id = TimerId(self.take_id());
        self.out.push(Effect::Schedule { id, after });
        id
    }

    /// The id the next request gets: every request sent so far has a lower one.
    pub(crate) fn next_id(&self) -> EffectId {
        EffectId(*self.next_id)
    }

    fn take_id(&mut self) -> u64 {
        let id = *self.next_id;
        *self.next_id = self.next_id.wrapping_add(1);
        id
    }

    /// Queues any other effect.
    pub(crate) fn push(&mut self, effect: Effect) {
        self.out.push(effect);
    }

    pub(crate) fn finish(self) -> Vec<Effect> {
        self.out
    }
}
