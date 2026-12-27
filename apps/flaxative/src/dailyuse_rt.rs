//! What the runtime carries out for daily use (Daily use 28, spec §9):
//!
//! | Asked for | Carried out with |
//! |---|---|
//! | the `ApiRequest`s of Daily use 4 and 5 (guild settings, relationships, invites, guilds, reports, notes, DM pins) and `CreateGuildChannel` (#663) | [`perform`]: one `fluxer-api` call each, answered with its `ApiResult` |
//! | `AckReadStates` | `POST /read-states/ack`, else (404, 405: an instance without it) the automatic entries in one `POST /read-states/ack-bulk` and one `POST /channels/{c}/messages/{m}/ack` per manual entry, as `ReadStates.ts` `postLegacyAckEntries` |
//! | `UnreadCounts` (unread counts plan, Task 13) | `POST /read-states/unread-counts`, sent once and answered with `ApiResult::UnreadCounts`; a 429 (`RateLimited`, with its wait), a 404 or 405 (no route) and a 503 come back as the error, and the store's planner decides when to ask again (spec §7.4). The log line names how many channels, never which |
//! | `UpdateMemberVoice` (#134) | `PATCH /guilds/{g}/members/{u}` with only the voice fields ([`member_voice_patch`]) |
//! | `EditGroupDmIcon` (#317), `CreateGuild` with an icon | the picked image read through the [`UploadReader`] and sent as `data:<type>;base64,…` ([`image_data_uri`]); the exchange is not recorded |
//! | `CoreEvent::Idle` | [`idle_loop`]: every [`IDLE_POLL`], the system's idle time ([`IdleProbe`], `flaxative_platform::idle::system_idle`), else the time since the last input in the client's windows ([`InputClock`], `flaxative_ui::app::last_input`) |
//! | `CoreEvent::SystemUtcOffset` | [`utc_offset_loop`]: on the same tick, the system's UTC offset ([`UtcOffsetSource`], `flaxative_platform::settings::local_utc_offset_minutes`), sent when it changes (#1001) |
//! | `Effect::Notify` | [`notification_icon`]: the author's avatar, fetched through the image cache as a 128 px PNG (#54), handed to the notifier with the notification |
//!
//! Nothing here logs a file's content or path, a signed URL, or an invite's code above debug.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flaxative_core::chat::FileRef;
use flaxative_core::media_urls::AvatarSource;
use flaxative_core::voice::MemberVoiceChange;
use flaxative_core::{ApiRequest, ApiResult, CoreEvent, GuildKey, IdleState};
use flaxative_platform::NotificationIcon;
use flaxative_ui::images::ImageLoader;
use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::models::{
    AckBody, EditChannelRequest, GuildCreateRequest, MemberVoicePatch, ReadStatesAckBulk,
};
use futures_util::StreamExt;
use url::Url;

use crate::upload_rt::UploadReader;

/// How often the runtime tells the store how long the user has been idle (spec §9).
pub const IDLE_POLL: Duration = Duration::from_secs(15);

/// The largest image read for an icon (a group DM's or a new community's). The server
/// refuses far smaller ones; this only keeps a wrong pick from being read whole.
pub const MAX_ICON_BYTES: u64 = 10 * 1024 * 1024;

/// How long a notification waits for its icon before it is shown without one.
pub const ICON_TIMEOUT: Duration = Duration::from_secs(3);

/// The system's idle time: `None` when the OS does not say (no D-Bus idle API and no
/// Wayland `ext-idle-notify-v1` on this session). Blocking; called on the blocking pool.
pub type IdleProbe = Arc<dyn Fn() -> Option<Duration> + Send + Sync>;

/// The time since the last keyboard or pointer input in the client's own windows.
pub type InputClock = Arc<dyn Fn() -> Duration + Send + Sync>;

/// Where the idle time comes from: the system probe, if any, then the windows' input.
#[derive(Clone)]
pub(crate) struct IdleSources {
    pub(crate) probe: Option<IdleProbe>,
    pub(crate) input: InputClock,
    pub(crate) every: Duration,
}

impl IdleSources {
    /// The idle time now: the probe's answer, else the windows' input.
    pub(crate) async fn measure(&self) -> Duration {
        let answer = match self.probe.clone() {
            Some(probe) => tokio::task::spawn_blocking(move || probe())
                .await
                .ok()
                .flatten(),
            None => None,
        };
        answer.unwrap_or_else(|| (self.input)())
    }
}

/// Sends `CoreEvent::Idle` through `send` every `sources.every`, the first at once, until
/// `send` says the runtime is gone.
pub(crate) async fn idle_loop(sources: IdleSources, send: impl Fn(CoreEvent) -> bool) {
    let mut ticks = tokio::time::interval(sources.every);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let idle_for = sources.measure().await;
        if !send(CoreEvent::Idle(IdleState { idle_for })) {
            return;
        }
    }
}

/// The system's offset from UTC now, in minutes east of it, with its daylight saving time.
/// Cheap: `chrono` keeps the zone and checks the system's at most once a second.
pub type UtcOffsetSource = Arc<dyn Fn() -> i32 + Send + Sync>;

/// Sends `CoreEvent::SystemUtcOffset` through `send` every `every` when `source` answers
/// something new (the first answer too), until `send` says the runtime is gone: a change of
/// daylight saving time or of the system's time zone shows without a restart (#1001).
pub(crate) async fn utc_offset_loop(
    source: UtcOffsetSource,
    every: Duration,
    send: impl Fn(CoreEvent) -> bool,
) {
    let mut ticks = tokio::time::interval(every);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last = None;
    loop {
        ticks.tick().await;
        // More than a day either way is no time zone's: UTC, as at load.
        let minutes = i16::try_from(source()).unwrap_or(0);
        if last == Some(minutes) {
            continue;
        }
        if !send(CoreEvent::SystemUtcOffset { minutes }) {
            return;
        }
        last = Some(minutes);
    }
}

/// The voice fields of the member PATCH for `change` (`GuildMemberCommands.update`, #134).
#[must_use]
pub fn member_voice_patch(change: MemberVoiceChange) -> MemberVoicePatch {
    match change {
        MemberVoiceChange::Mute(mute) => MemberVoicePatch::mute(mute),
        MemberVoiceChange::Deaf(deaf) => MemberVoicePatch::deaf(deaf),
        MemberVoiceChange::Channel {
            channel_id: Some(channel),
            connection_id,
        } => MemberVoicePatch::move_to(channel, connection_id),
        MemberVoiceChange::Channel {
            channel_id: None,
            connection_id,
        } => MemberVoicePatch::disconnect(connection_id),
    }
}

/// The core's [`GuildKey`] as `fluxer-api` names it.
fn api_guild_key(guild: GuildKey) -> fluxer_api::GuildKey {
    match guild {
        GuildKey::Guild(id) => fluxer_api::GuildKey::Guild(id),
        GuildKey::Me => fluxer_api::GuildKey::Me,
    }
}

/// A local failure to read a picked image, reported like a refusal (the store shows its
/// usual error and keeps the modal open).
fn unreadable(message: &str) -> ApiError {
    ApiError::Http {
        status: 400,
        code: None,
        message: message.to_owned(),
    }
}

/// `file` as `data:<content type>;base64,…`, read through `files`; at most
/// [`MAX_ICON_BYTES`]. Neither the path nor the content is logged.
///
/// # Errors
///
/// The file cannot be read, or it is larger than [`MAX_ICON_BYTES`].
pub async fn image_data_uri(files: &dyn UploadReader, file: &FileRef) -> Result<String, ApiError> {
    let opened = files.open(file).map_err(|error| {
        tracing::debug!(%error, "the picked image cannot be opened");
        unreadable("the image cannot be read")
    })?;
    if opened.size > MAX_ICON_BYTES {
        return Err(unreadable("the image is too large"));
    }
    let content_type = opened
        .content_type
        .clone()
        .unwrap_or_else(|| file.content_type.clone());
    let mut bytes = Vec::with_capacity(usize::try_from(opened.size).unwrap_or(0));
    let mut body = opened.body;
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|error| {
            tracing::debug!(%error, "the picked image cannot be read");
            unreadable("the image cannot be read")
        })?;
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > MAX_ICON_BYTES {
            return Err(unreadable("the image is too large"));
        }
    }
    Ok(format!(
        "data:{content_type};base64,{}",
        STANDARD.encode(&bytes)
    ))
}

/// Makes the REST call for one of the daily-use requests. Idempotent GETs are left to
/// `fluxer-api`'s own retry; everything else is sent once. Any other request fails without
/// calling the server.
///
/// # Errors
///
/// The server's refusal or the transport's failure, as `fluxer-api` reports it; a picked
/// image that cannot be read (see [`image_data_uri`]).
#[allow(clippy::too_many_lines, reason = "one short arm per request")]
pub async fn perform(
    client: &ApiClient,
    files: &dyn UploadReader,
    req: ApiRequest,
) -> Result<ApiResult, ApiError> {
    Ok(match req {
        ApiRequest::UpdateMemberVoice {
            guild_id,
            user_id,
            change,
        } => {
            client
                .update_member_voice(guild_id, user_id, &member_voice_patch(change))
                .await?;
            ApiResult::MemberVoiceUpdated
        }
        ApiRequest::EditGroupDmIcon {
            channel_id,
            name,
            icon,
        } => {
            let request = EditChannelRequest {
                name,
                icon: Some(Some(image_data_uri(files, &icon).await?)),
            };
            // `edit_channel` keeps the exchange out of `--record`: the icon is file content.
            ApiResult::ChannelEdited(Box::new(client.edit_channel(channel_id, &request).await?))
        }
        ApiRequest::PatchUserGuildSettings { guild, patch } => {
            ApiResult::GuildSettingsPatched(Box::new(
                client
                    .patch_user_guild_settings(api_guild_key(guild), &patch)
                    .await?,
            ))
        }
        ApiRequest::AckReadStates(acks) => {
            match client.ack_read_states(&acks).await {
                Ok(_) => {}
                // An instance without the route: the automatic entries in one
                // `POST /read-states/ack-bulk`, each manual one alone, as the original falls
                // back (`ReadStates.ts` `postLegacyAckEntries`). Everything is tried; the first
                // failure is reported.
                Err(error) if error.is_missing_endpoint() => {
                    let mut failed = None;
                    let automatic = ReadStatesAckBulk::automatic(&acks);
                    if !automatic.read_states.is_empty()
                        && let Err(error) = client.ack_bulk(&automatic).await
                    {
                        failed = Some(error);
                    }
                    for entry in acks.read_states.iter().filter(|entry| entry.manual) {
                        let body = AckBody {
                            manual: true,
                            mention_count: Some(entry.mention_count.unwrap_or(0)),
                        };
                        if let Err(error) =
                            client.ack(entry.channel_id, entry.message_id, &body).await
                        {
                            failed.get_or_insert(error);
                        }
                    }
                    if let Some(error) = failed {
                        return Err(error);
                    }
                }
                Err(error) => return Err(error),
            }
            ApiResult::ReadStatesAcked(acks.read_states)
        }
        // Sent once: the route is rate-limited, and the store's planner owns the retries and
        // the waits (spec §7.4), so every failure goes back to it as it came.
        ApiRequest::UnreadCounts(request) => {
            let response = client.unread_counts(&request).await?;
            tracing::debug!(
                asked = request.channel_ids.len(),
                answered = response.unread_counts.len(),
                "unread counts"
            );
            ApiResult::UnreadCounts(response)
        }
        ApiRequest::SendFriendRequestByTag(request) => {
            client.send_friend_request_by_tag(&request).await?;
            ApiResult::FriendRequestSentByTag {
                username: request.username,
                discriminator: request.discriminator,
            }
        }
        ApiRequest::SendFriendRequest { user_id } => {
            client.send_friend_request(user_id).await?;
            ApiResult::FriendRequestSent { user_id }
        }
        ApiRequest::AcceptFriendRequest { user_id } => {
            client.accept_friend_request(user_id).await?;
            ApiResult::FriendRequestAccepted { user_id }
        }
        ApiRequest::BlockUser { user_id } => {
            client.block_user(user_id).await?;
            ApiResult::UserBlocked { user_id }
        }
        ApiRequest::RemoveRelationship { user_id } => {
            client.remove_relationship(user_id).await?;
            ApiResult::RelationshipRemoved { user_id }
        }
        ApiRequest::SetFriendNickname { user_id, nickname } => {
            client
                .set_friend_nickname(user_id, nickname.clone())
                .await?;
            ApiResult::FriendNicknameSet { user_id, nickname }
        }
        ApiRequest::FetchInvite { code } => {
            let invite = client.invite(&code).await?;
            ApiResult::Invite {
                code,
                invite: Box::new(invite),
            }
        }
        ApiRequest::AcceptInvite { code } => {
            let invite = client.accept_invite(&code).await?;
            ApiResult::InviteAccepted {
                code,
                invite: Box::new(invite),
            }
        }
        ApiRequest::CreateChannelInvite {
            channel_id,
            request,
        } => ApiResult::InviteCreated {
            channel_id,
            invite: Box::new(client.create_channel_invite(channel_id, &request).await?),
        },
        ApiRequest::FetchChannelInvites { channel_id } => ApiResult::ChannelInvites {
            channel_id,
            invites: client.channel_invites(channel_id).await?,
        },
        ApiRequest::CreateGuild {
            name,
            icon,
            template,
        } => {
            let icon = match icon {
                Some(file) => Some(image_data_uri(files, &file).await?),
                None => None,
            };
            let request = GuildCreateRequest {
                name,
                icon,
                template,
            };
            ApiResult::GuildCreated(Box::new(client.create_guild(&request).await?))
        }
        ApiRequest::CreateGuildChannel { guild_id, request } => ApiResult::GuildChannelCreated(
            Box::new(client.create_guild_channel(guild_id, &request).await?),
        ),
        ApiRequest::LeaveGuild {
            guild_id,
            delete_messages,
        } => {
            client.leave_guild(guild_id, delete_messages).await?;
            ApiResult::GuildLeft { guild_id }
        }
        ApiRequest::LeaveGroupDm {
            channel_id,
            silent,
            delete_messages,
        } => {
            client
                .leave_group_dm(channel_id, silent, delete_messages)
                .await?;
            ApiResult::ChannelClosed { channel_id }
        }
        ApiRequest::FetchReportFlow { target, locale } => ApiResult::ReportFlow(Box::new(
            client.report_flow(&target, locale.as_deref()).await?,
        )),
        ApiRequest::SubmitMessageReport(submission) => {
            ApiResult::ReportSubmitted(client.submit_message_report(&submission).await?)
        }
        ApiRequest::ReportMessageLegacy(report) => {
            ApiResult::ReportSubmitted(client.report_message_legacy(&report).await?)
        }
        ApiRequest::FetchUserNote { user_id } => ApiResult::UserNote {
            user_id,
            note: client.user_note(user_id).await?,
        },
        ApiRequest::FetchUserNotes => ApiResult::UserNotes(client.user_notes().await?),
        ApiRequest::PutUserNote { user_id, note } => {
            client.put_note(user_id, &note).await?;
            ApiResult::NoteSaved { user_id }
        }
        ApiRequest::PinDm { channel_id, pin } => {
            if pin {
                client.pin_dm(channel_id).await?;
            } else {
                client.unpin_dm(channel_id).await?;
            }
            ApiResult::DmPinned {
                channel_id,
                pinned: pin,
            }
        }
        _ => {
            return Err(ApiError::Http {
                status: 501,
                code: Some("CLIENT_NOT_WIRED".to_owned()),
                message: "not a daily-use request".to_owned(),
            });
        }
    })
}

/// The PNG of a bundled default avatar, as `flaxative-ui` draws it.
fn default_avatar_png(index: u8) -> &'static [u8] {
    let avatars = &flaxative_ui::widgets::avatar::DEFAULT_AVATARS;
    avatars[usize::from(index) % avatars.len()]
}

/// The icon of a notification: the author's avatar (`NotificationIconURL.ts`, #54) through
/// `images` (the window's image cache: memory, disk, then the media proxy at 128 px PNG), or
/// a bundled default avatar. `None` when there is none, it cannot be loaded within
/// [`ICON_TIMEOUT`], or no loader was given; the notification is shown without it.
pub async fn notification_icon(
    images: Option<&Arc<dyn ImageLoader>>,
    source: Option<&AvatarSource>,
) -> Option<NotificationIcon> {
    match source? {
        AvatarSource::Default(index) => {
            Some(NotificationIcon::from_png(default_avatar_png(*index)))
        }
        AvatarSource::Url(url) => {
            let loader = images?;
            load_icon(loader.as_ref(), url.clone()).await
        }
    }
}

async fn load_icon(loader: &dyn ImageLoader, url: Url) -> Option<NotificationIcon> {
    let loaded = match tokio::time::timeout(ICON_TIMEOUT, loader.load_shared(url)).await {
        Ok(Ok(loaded)) => loaded,
        Ok(Err(error)) => {
            tracing::debug!(?error, "the notification's icon could not be loaded");
            return None;
        }
        Err(_) => {
            tracing::debug!("the notification's icon took too long");
            return None;
        }
    };
    // `format=png` asks for a still; an animation's first frame otherwise.
    let still = loaded.first()?;
    let (width, height) = still.dimensions();
    NotificationIcon::from_rgba(width, height, still.as_raw().clone())
}
