//! Announcement channels (Text chat spec §18.2.4, §18.4 "chat::announcements"): Publish
//! (crosspost), the "publish your message" nudge, Follow, and the source card of the
//! crossposted copies in the channels that follow.
//!
//! Publishing is `canCrosspostMessage` of the original (`feat/channel/components/
//! MessageActionUtils.tsx:247-258`); the nudge is `PublishNudge.shouldShow`
//! (`feat/channel/state/PublishNudge.ts`); the source card is `CrosspostSourceCards`
//! (`feat/channel/state/CrosspostSourceCards.ts`), kept per message here.

use std::collections::{HashMap, HashSet};

use fluxer_proto::models::{CrosspostSourceGuild, FollowChannelRequest, MessageFlags};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, Message, MessageType, Permissions, Snowflake,
};

use super::actions::{BarItem, Confirm, MessageAction};
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::effect::ApiRequest;
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::EffectId;
use crate::messages::{MessageRecord, MessageState, Messages};
use crate::selectors::guild_order;

/// The toast after a message was published (`MessageCommands.crosspost`).
pub const MESSAGE_PUBLISHED: &str = "Message published";
/// The toast when the server says the message was published already
/// (`MESSAGE_ALREADY_CROSSPOSTED`).
pub const ALREADY_PUBLISHED: &str = "This message has already been published";
/// The title of the alert when publishing failed otherwise.
pub const PUBLISH_FAILED: &str = "Couldn't publish this message";

/// The announcement state of the client.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Announcements {
    /// "Don't show again" on the nudge (kept in
    /// [`LocalSettings::chat`](crate::LocalSettings::chat) as `hide_crosspost_nudge`).
    pub hide_nudge: bool,
    /// Messages whose nudge was closed in this session (`PublishNudge.dismissedMessageIds`).
    pub dismissed: HashSet<Snowflake>,
    /// Messages published by this client whose `MESSAGE_UPDATE` (with `CROSSPOSTED`) may not
    /// have come yet.
    pub published: HashSet<Snowflake>,
    /// The source card of each crossposted copy seen, by the copy's id.
    pub sources: HashMap<Snowflake, SourceCard>,
    /// The last toast put up after a publish, kept until the next.
    pub toast: Option<String>,
    /// How many toasts were put up: each event that sets the toast counts one, the same
    /// text again included (`App::run`). The screen shows the toast when this changes
    /// (#1552).
    pub toasts: u64,
    /// The `CrosspostSource` requests on their way, with the copy each is for.
    source_requests: HashMap<EffectId, Snowflake>,
    /// The `Crosspost` requests on their way.
    crosspost_requests: HashSet<EffectId>,
}

/// What the source card of a crossposted copy shows (`CrosspostSourceCardState`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceCard {
    Loading,
    Ready(Box<CrosspostSourceGuild>),
    /// The server answered 403 or 404: the community cannot be shown.
    Unavailable,
    Failed,
}

/// The card under a crossposted copy (`CrosspostCommunityCard`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrosspostCardModel {
    /// The community the copy came from, as its `message_reference` names it.
    pub source_guild: Option<Snowflake>,
    pub card: SourceCard,
    /// The user is in that community already: "Go to community" instead of "Join
    /// community".
    pub joined: bool,
    /// The original message was deleted (`SOURCE_MESSAGE_DELETED`).
    pub source_deleted: bool,
}

impl Announcements {
    pub(crate) fn reduce(
        &mut self,
        confirm: &mut Option<Confirm>,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => self.on_user(confirm, action, ctx, effects),
            CoreEvent::Api(result) => self.on_result(result, effects),
            CoreEvent::Gateway(GatewayEvent::MessageCreate(message)) => {
                self.fetch_source(message, effects);
            }
            CoreEvent::EffectFailed { id, error } => self.on_failed(*id, error),
            _ => {}
        }
    }

    fn on_user(
        &mut self,
        confirm: &mut Option<Confirm>,
        action: &UserAction,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::Crosspost {
                channel_id,
                message_id,
                confirmed,
            } => self.crosspost(
                confirm,
                (*channel_id, *message_id),
                *confirmed,
                ctx,
                effects,
            ),
            UserAction::DismissCrosspostNudge { forever } => {
                if *forever {
                    self.hide_nudge = true;
                } else if let Some(message) = ctx.ui.selected_channel.and_then(|channel| {
                    nudge(
                        self,
                        ctx.guilds,
                        ctx.me.id,
                        ctx.channels.by_id.get(&channel),
                        ctx.messages,
                    )
                }) {
                    self.dismissed.insert(message);
                }
            }
            UserAction::FollowChannel {
                channel_id,
                target_channel_id,
            } => follow(*channel_id, *target_channel_id, ctx, effects),
            _ => {}
        }
    }

    /// "Publish": asks first unless `confirmed` (the dialog's button, or Shift on the item).
    fn crosspost(
        &mut self,
        confirm: &mut Option<Confirm>,
        (channel_id, message_id): (Snowflake, Snowflake),
        confirmed: bool,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
            return;
        };
        let Some(record) = record(ctx.messages, channel_id, message_id) else {
            return;
        };
        if !crosspostable(ctx.guilds, ctx.me.id, channel, record) {
            tracing::debug!(%channel_id, %message_id, "not publishing: canCrosspostMessage says no");
            return;
        }
        if self.is_published(&record.message) {
            tracing::debug!(%channel_id, %message_id, "not publishing: published already");
            return;
        }
        if confirmed {
            *confirm = None;
            let id = effects.api(ApiRequest::Crosspost {
                channel_id,
                message_id,
            });
            self.crosspost_requests.insert(id);
        } else {
            *confirm = Some(Confirm::Crosspost {
                channel_id,
                message_id,
            });
        }
    }

    fn on_result(&mut self, result: &ApiResult, effects: &mut Effects<'_>) {
        match result {
            ApiResult::Crossposted(message) => {
                self.published.insert(message.id);
                self.toast = Some(MESSAGE_PUBLISHED.to_owned());
            }
            ApiResult::CrosspostSource {
                message_id, source, ..
            } => {
                self.source_requests.retain(|_, copy| copy != message_id);
                self.sources.insert(
                    *message_id,
                    SourceCard::Ready(Box::new(source.guild.clone())),
                );
            }
            ApiResult::Messages { items, .. } | ApiResult::MessagesAround { items, .. } => {
                for message in items {
                    self.fetch_source(message, effects);
                }
            }
            _ => {}
        }
    }

    fn on_failed(&mut self, id: EffectId, error: &CoreError) {
        if let Some(copy) = self.source_requests.remove(&id) {
            let card = match error {
                CoreError::Http {
                    status: 403 | 404, ..
                } => SourceCard::Unavailable,
                _ => SourceCard::Failed,
            };
            self.sources.insert(copy, card);
        } else if self.crosspost_requests.remove(&id) {
            let already = matches!(
                error,
                CoreError::Http { code: Some(code), .. } if code == "MESSAGE_ALREADY_CROSSPOSTED"
            );
            let text = if already {
                ALREADY_PUBLISHED
            } else {
                PUBLISH_FAILED
            };
            self.toast = Some(text.to_owned());
        }
    }

    /// A crossposted copy's source is fetched once per message.
    fn fetch_source(&mut self, message: &Message, effects: &mut Effects<'_>) {
        if !is_copy(message) || self.sources.contains_key(&message.id) {
            return;
        }
        let id = effects.api(ApiRequest::CrosspostSource {
            channel_id: message.channel_id,
            message_id: message.id,
        });
        self.source_requests.insert(id, message.id);
        self.sources.insert(message.id, SourceCard::Loading);
    }

    fn is_published(&self, message: &Message) -> bool {
        message.flags & MessageFlags::CROSSPOSTED.bits() != 0
            || self.published.contains(&message.id)
    }
}

/// A copy of another channel's announcement (`IS_CROSSPOST`).
const fn is_copy(message: &Message) -> bool {
    message.flags & MessageFlags::IS_CROSSPOST.bits() != 0
}

fn record(
    messages: &Messages,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Option<&MessageRecord> {
    messages
        .by_channel
        .get(&channel_id)
        .and_then(|channel| channel.items.get(&message_id))
}

/// `canCrosspostMessage`, without what this client does not model (blocked interactions,
/// verification levels): an announcement channel, a sent DEFAULT message without snapshots or
/// a poll that is not itself a copy, SEND_MESSAGES, and the author or MANAGE_MESSAGES.
fn crosspostable(
    guilds: &Guilds,
    me: Snowflake,
    channel: &Channel,
    record: &MessageRecord,
) -> bool {
    let message = &record.message;
    if channel.guild_id.is_none()
        || channel.r#type != ChannelType::GuildAnnouncement
        || record.state != MessageState::Sent
        || message.r#type != MessageType::Default
        || !message.message_snapshots.is_empty()
        || message.poll.is_some()
        || is_copy(message)
    {
        return false;
    }
    let permissions = guilds.permissions_in(me, channel);
    permissions.contains(Permissions::SEND_MESSAGES)
        && (message.author.id == me || permissions.contains(Permissions::MANAGE_MESSAGES))
}

/// Whether the user may publish `message_id` of `channel_id`. A published message still may
/// (its item reads "Published"); see [`announcement_actions`].
#[must_use]
pub fn can_crosspost(app: &App, channel_id: Snowflake, message_id: Snowflake) -> bool {
    let (Some(me), Some(channel)) = (app.session.user(), app.channels.by_id.get(&channel_id))
    else {
        return false;
    };
    record(&app.messages, channel_id, message_id)
        .is_some_and(|record| crosspostable(&app.guilds, me.id, channel, record))
}

/// The hover bar's "Publish" (or the disabled "Published") of a message, next to
/// [`message_actions`](super::message_actions)' items; empty when the user may not publish
/// it (`MessageActionBar.tsx:640-652`). The context menu has "Publish" only while the
/// message is unpublished (`MessageActionMenu.tsx:308`).
#[must_use]
pub fn announcement_actions(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Vec<BarItem> {
    if !can_crosspost(app, channel_id, message_id) {
        return Vec::new();
    }
    let published = record(&app.messages, channel_id, message_id)
        .is_some_and(|record| app.chat.announcements.is_published(&record.message));
    vec![BarItem {
        action: if published {
            MessageAction::Published
        } else {
            MessageAction::Publish
        },
        enabled: !published,
        reason: None,
    }]
}

/// The message under which "Not sent to followers yet." shows in `channel_id`: the user's
/// newest sent DEFAULT message there, while the newest messages are loaded, when it may be
/// published and is not, and the nudge was neither closed for it nor turned off.
#[must_use]
pub fn crosspost_nudge(app: &App, channel_id: Snowflake) -> Option<Snowflake> {
    let me = app.session.user()?;
    nudge(
        &app.chat.announcements,
        &app.guilds,
        me.id,
        app.channels.by_id.get(&channel_id),
        &app.messages,
    )
}

fn nudge(
    state: &Announcements,
    guilds: &Guilds,
    me: Snowflake,
    channel: Option<&Channel>,
    messages: &Messages,
) -> Option<Snowflake> {
    let channel = channel?;
    if state.hide_nudge || channel.r#type != ChannelType::GuildAnnouncement {
        return None;
    }
    let loaded = messages.by_channel.get(&channel.id)?;
    if loaded.away_from_present {
        return None;
    }
    let (_, newest) = loaded.items.iter().rev().find(|(_, record)| {
        record.state == MessageState::Sent
            && record.message.author.id == me
            && record.message.r#type == MessageType::Default
            && record.message.poll.is_none()
            && !is_copy(&record.message)
    })?;
    let id = newest.message.id;
    (!state.dismissed.contains(&id)
        && !state.is_published(&newest.message)
        && crosspostable(guilds, me, channel, newest))
    .then_some(id)
}

/// Whether "Follow" shows on announcement channels: the user has MANAGE_WEBHOOKS in some
/// guild (`ChannelHeader.tsx:873-878`).
#[must_use]
pub fn can_follow(app: &App) -> bool {
    let Some(me) = app.session.user() else {
        return false;
    };
    app.guilds.by_id.keys().any(|guild| {
        app.guilds
            .guild_permissions(me.id, *guild)
            .contains(Permissions::MANAGE_WEBHOOKS)
    })
}

/// The "Community" and "Channel" pickers of the follow modal: per guild in sidebar order,
/// its text channels where the user has MANAGE_WEBHOOKS, by position. Guilds without one are
/// left out.
#[must_use]
pub fn follow_targets(app: &App) -> Vec<(Snowflake, Vec<Snowflake>)> {
    let Some(me) = app.session.user() else {
        return Vec::new();
    };
    guild_order(app)
        .into_iter()
        .filter_map(|guild| {
            let mut channels: Vec<&Channel> = app
                .channels
                .by_id
                .values()
                .filter(|channel| {
                    channel.guild_id == Some(guild) && is_target(&app.guilds, me.id, channel)
                })
                .collect();
            channels.sort_by_key(|channel| (channel.position.unwrap_or(0), channel.id));
            (!channels.is_empty())
                .then(|| (guild, channels.iter().map(|channel| channel.id).collect()))
        })
        .collect()
}

/// `FOLLOW_TARGET_CHANNEL_TYPES` (`C/ChannelConstants.ts:38`): a guild text channel the user
/// can see and has MANAGE_WEBHOOKS in.
fn is_target(guilds: &Guilds, me: Snowflake, channel: &Channel) -> bool {
    channel.guild_id.is_some()
        && channel.r#type == ChannelType::GuildText
        && guilds
            .permissions_in(me, channel)
            .contains(Permissions::VIEW_CHANNEL | Permissions::MANAGE_WEBHOOKS)
}

/// "Follow" into `target`: from an announcement channel, into a text channel the user may
/// add a webhook to.
fn follow(channel_id: Snowflake, target: Snowflake, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
    let source = ctx.channels.by_id.get(&channel_id);
    let target_channel = ctx.channels.by_id.get(&target);
    let (Some(source), Some(target_channel)) = (source, target_channel) else {
        return;
    };
    if source.r#type != ChannelType::GuildAnnouncement
        || !is_target(ctx.guilds, ctx.me.id, target_channel)
    {
        tracing::debug!(%channel_id, %target, "not following: wrong source or target");
        return;
    }
    effects.api(ApiRequest::FollowChannel {
        channel_id,
        request: FollowChannelRequest {
            webhook_channel_id: target,
        },
    });
}

/// The source card under `message` when it is a crossposted copy. Its source is fetched once
/// when the copy arrives; until then the card is loading.
#[must_use]
pub fn crosspost_card(app: &App, message: &Message) -> Option<CrosspostCardModel> {
    if !is_copy(message) {
        return None;
    }
    let source_guild = message
        .message_reference
        .as_ref()
        .and_then(|reference| reference.guild_id);
    Some(CrosspostCardModel {
        source_guild,
        card: app
            .chat
            .announcements
            .sources
            .get(&message.id)
            .cloned()
            .unwrap_or(SourceCard::Loading),
        joined: source_guild.is_some_and(|guild| app.guilds.by_id.contains_key(&guild)),
        source_deleted: message.flags & MessageFlags::SOURCE_MESSAGE_DELETED.bits() != 0,
    })
}
