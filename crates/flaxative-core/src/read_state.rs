//! Read state: how far the user has read each channel, and unread mentions.
//!
//! Only the markers are stored. Whether a channel has unread messages is derived by
//! [`has_unread_messages`] from the marker and the channel's `last_message_id`, so a message
//! for a channel the client does not know cannot make anything unread; [`unread`] (the dot
//! and the pill) leaves out muted channels. Mention counts arrive with `READY` and
//! `MESSAGE_ACK`; between two acks, a live message from someone else that mentions the user
//! ([`notif_settings::mentions_me`](crate::notif_settings::mentions_me)), newer than the read
//! marker, adds one locally, muted channel or not (#644, `ReadStates.ts` `recordUnread`).
//!
//! The channel the user is reading is acked by itself (#60): after every event,
//! [`ReadStates::follow_view`] acks the channel [`Navigation`] says is being read (shown,
//! window focused, not covered by the settings screen or the lightbox, list at the bottom of
//! its newest message, not marked unread by hand), and applies a "Mark as unread".
//!
//! `PASSIVE_UPDATES` (guilds the session follows passively, Daily use 24, #196) raise the
//! channels' `last_message_id` ([`apply_passive`]), so they turn unread by the same rules.

use std::collections::{BTreeMap, HashMap};

use fluxer_proto::gateway::PassiveUpdates;
use fluxer_proto::models::{ReadStateAckEntry, ReadStatesAck};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, Message, MessageType, ReadState, Snowflake,
};

use crate::app::App;
use crate::channels::Channels;
use crate::chat::Navigation;
use crate::chat::media::MediaPlayback;
use crate::effect::{ApiRequest, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::messages::{MessageRecord, MessageState, Messages};
use crate::ui::UiState;

/// Read markers and mention counts per channel.
#[derive(Clone, Debug, Default)]
pub struct ReadStates {
    /// By channel id. A channel that was never read has no entry.
    pub by_channel: HashMap<Snowflake, ReadState>,
    /// A "Mark as unread" sent by this event, applied by [`ReadStates::follow_view`].
    pending_manual: Option<ManualAck>,
}

/// A "Mark as unread" (`ReadStateCommands.markAsUnread`, Daily use 22a, #303): the message
/// acknowledged and the mentions left after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManualAck {
    pub channel_id: Snowflake,
    /// The message before the one marked, or the id one millisecond before it when it is
    /// the first loaded (`previousReadableMessageId`).
    pub message_id: Snowflake,
    /// The loaded messages after `message_id` that mention the user
    /// (`computeMentionCountAfterAck`).
    pub mention_count: u32,
}

impl ReadStates {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        me: Snowflake,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::Gateway(event) => match event {
                GatewayEvent::Ready(ready) => {
                    self.by_channel = ready
                        .read_states
                        .iter()
                        .map(|state| (state.id, state.clone()))
                        .collect();
                }
                // Read here or on another device; the server's numbers replace ours.
                GatewayEvent::MessageAck {
                    channel_id,
                    message_id,
                    mention_count,
                } => self.mark(*channel_id, *message_id, *mention_count),
                GatewayEvent::ReadStateUpdate(state) => {
                    self.by_channel.insert(state.id, state.clone());
                }
                // The user's own message is read by definition, wherever it was sent from
                // (the Electron client does the same: `ackCurrentUserMessage`).
                GatewayEvent::MessageCreate(message)
                    if is_own(message, me) && channels.by_id.contains_key(&message.channel_id) =>
                {
                    let read = self.last_read(message.channel_id);
                    if read < Some(message.id) {
                        let mentions = mention_count_of(self, message.channel_id);
                        self.mark(message.channel_id, message.id, mentions);
                    }
                }
                GatewayEvent::ChannelDelete(channel) => {
                    self.by_channel.remove(&channel.id);
                }
                _ => {}
            },
            CoreEvent::User(UserAction::MarkRead(channel_id)) => {
                self.ack_newest(*channel_id, channels, effects);
            }
            CoreEvent::User(UserAction::MarkCategoryRead(category)) => {
                let targets = category_targets(self, channels, *category);
                self.bulk_ack(&targets, channels, effects);
            }
            CoreEvent::User(UserAction::MarkGuildRead(guild)) => {
                let targets = guild_targets(self, channels, *guild);
                self.bulk_ack(&targets, channels, effects);
            }
            _ => {}
        }
    }

    /// Runs after every event, once the selection and the window focus took it in: applies
    /// a "Mark as unread" (the last read message moves back, the mention count stays), then
    /// acks the channel being read, if it is unread.
    pub(crate) fn follow_view(
        &mut self,
        nav: &mut Navigation,
        ui: (&UiState, bool),
        media: &MediaPlayback,
        messages: &Messages,
        channels: &Channels,
        left_pane_visible: bool,
        effects: &mut Effects<'_>,
    ) {
        let pending_unread = nav.take_pending_unread();
        if let Some(ack) = self.pending_manual.take() {
            // The manual ack carries the mentions after it (#303).
            if channels.by_id.contains_key(&ack.channel_id) {
                self.mark(ack.channel_id, ack.message_id, ack.mention_count);
            }
        } else if let Some((channel_id, message_id)) = pending_unread
            && channels.by_id.contains_key(&channel_id)
        {
            let mentions = mention_count_of(self, channel_id);
            self.mark(channel_id, message_id, mentions);
        }
        if left_pane_visible && let Some(channel_id) = nav.being_read(ui, media, messages) {
            self.ack_newest(channel_id, channels, effects);
        }
    }

    /// Acks the newest message of `channel_id` unless it is read already.
    fn ack_newest(
        &mut self,
        channel_id: Snowflake,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        let Some(last) = channels
            .by_id
            .get(&channel_id)
            .and_then(|channel| channel.last_message_id)
        else {
            return;
        };
        if self.last_read(channel_id) >= Some(last) {
            return;
        }
        effects.api(ApiRequest::Ack {
            channel_id,
            message_id: last,
        });
        // Applied at once; if the request fails the next `READY` puts it right.
        self.mark(channel_id, last, 0);
    }

    /// "Mark as read" of a category or a guild (`ReadStateCommands.bulkAckChannels`): one
    /// `POST /read-states/ack` per hundred channels, each acked at its newest message, read
    /// at once with no mention left.
    fn bulk_ack(&mut self, targets: &[Snowflake], channels: &Channels, effects: &mut Effects<'_>) {
        let mut entries = Vec::new();
        for channel_id in targets {
            // `latestBulkAckEntry`: the newest message known, else the marker.
            let Some(message_id) = channels
                .by_id
                .get(channel_id)
                .and_then(|channel| channel.last_message_id)
                .or_else(|| self.last_read(*channel_id))
            else {
                continue;
            };
            self.mark(*channel_id, message_id, 0);
            entries.push(ReadStateAckEntry {
                channel_id: *channel_id,
                message_id,
                mention_count: None,
                manual: false,
            });
        }
        for batch in ReadStatesAck::batches(entries) {
            effects.api(ApiRequest::AckReadStates(batch));
        }
    }

    /// Sends a "Mark as unread" ([`manual_ack`]): `POST /read-states/ack` with one entry
    /// `{channel_id, message_id, mention_count, manual: true}` (the runtime falls back to
    /// the per-message ack on 404/405). The read state takes it after the selection, in
    /// [`ReadStates::follow_view`]. Returns the request's id (the unread count planner waits
    /// for its answer).
    pub(crate) fn start_manual_ack(
        &mut self,
        ack: ManualAck,
        effects: &mut Effects<'_>,
    ) -> EffectId {
        let id = effects.api(ApiRequest::AckReadStates(ReadStatesAck {
            read_states: vec![ReadStateAckEntry {
                channel_id: ack.channel_id,
                message_id: ack.message_id,
                mention_count: Some(ack.mention_count),
                manual: true,
            }],
        }));
        self.pending_manual = Some(ack);
        id
    }

    pub(crate) fn last_read(&self, channel_id: Snowflake) -> Option<Snowflake> {
        self.by_channel
            .get(&channel_id)
            .and_then(|state| state.last_message_id)
    }

    /// One more unread mention in `channel_id` (#644); the read marker stays.
    pub(crate) fn add_mention(&mut self, channel_id: Snowflake) {
        let state = self.by_channel.entry(channel_id).or_insert(ReadState {
            id: channel_id,
            mention_count: 0,
            last_message_id: None,
            last_pin_timestamp: None,
            version: None,
            unread_count: None,
            unread_through: None,
        });
        state.mention_count = state.mention_count.saturating_add(1);
    }

    fn mark(&mut self, channel_id: Snowflake, message_id: Snowflake, mention_count: u32) {
        let state = self.by_channel.entry(channel_id).or_insert(ReadState {
            id: channel_id,
            mention_count: 0,
            last_message_id: None,
            last_pin_timestamp: None,
            version: None,
            unread_count: None,
            unread_through: None,
        });
        state.last_message_id = Some(message_id);
        state.mention_count = mention_count;
    }
}

/// `Channels.handlePassiveLastMessageUpdates` (`feat/guild/events/PassiveUpdates.ts`): each
/// channel a `PASSIVE_UPDATES` names gets its new `last_message_id` when it is a known
/// text-based channel or thread of that guild and the id is newer than the one it has. The
/// read markers stay, so the channel shows unread unless it is muted ([`unread`]).
pub(crate) fn apply_passive(channels: &mut Channels, event: &GatewayEvent) {
    let GatewayEvent::PassiveUpdates(PassiveUpdates {
        guild_id,
        channels: last_messages,
        ..
    }) = event
    else {
        return;
    };
    for (channel_id, last) in last_messages {
        let Some(channel) = channels.by_id.get_mut(channel_id) else {
            continue;
        };
        if channel.guild_id != Some(*guild_id) || !takes_passive_updates(channel.r#type) {
            continue;
        }
        if channel.last_message_id < Some(*last) {
            channel.last_message_id = Some(*last);
        }
    }
}

/// `TEXT_BASED_CHANNEL_TYPES` and `THREAD_CHANNEL_TYPES` (`ChannelConstants.ts:23-33`,
/// `ThreadConstants.ts:6-10`).
fn takes_passive_updates(kind: ChannelType) -> bool {
    matches!(
        kind,
        ChannelType::GuildText
            | ChannelType::GuildVoice
            | ChannelType::GuildAnnouncement
            | ChannelType::Dm
            | ChannelType::DmPersonalNotes
            | ChannelType::GroupDm
            | ChannelType::AnnouncementThread
            | ChannelType::PublicThread
            | ChannelType::PrivateThread
    )
}

/// Whether the user wrote `message`, so it is nothing new to them. The server posts the result
/// of a poll in its author's name, and it is news to them too.
pub(crate) fn is_own(message: &Message, me: Snowflake) -> bool {
    message.author.id == me && message.r#type != MessageType::PollResult
}

fn mention_count_of(states: &ReadStates, channel: Snowflake) -> u32 {
    states
        .by_channel
        .get(&channel)
        .map_or(0, |state| state.mention_count)
}

/// Whether `channel` has a message newer than the marker in `states` (muted or not).
fn unread_in(states: &ReadStates, channel: &Channel) -> bool {
    channel
        .last_message_id
        .is_some_and(|last| states.last_read(channel.id) < Some(last))
}

/// Unread, or with mentions left (`ReadStates.isUnreadOrMentioned`).
fn unread_or_mentioned(states: &ReadStates, channel: &Channel) -> bool {
    unread_in(states, channel) || mention_count_of(states, channel.id) > 0
}

fn is_thread(channel: &Channel) -> bool {
    matches!(
        channel.r#type,
        ChannelType::AnnouncementThread | ChannelType::PublicThread | ChannelType::PrivateThread
    )
}

/// A thread the guild's "Mark as read" counts (`getUnreadThreadIds`): joined and unread, or
/// with mentions.
fn thread_unread(states: &ReadStates, thread: &Channel) -> bool {
    (thread.member.is_some() && unread_in(states, thread))
        || mention_count_of(states, thread.id) > 0
}

/// The channels of `category` (not threads, not categories), sorted by id.
fn category_children(channels: &Channels, category: Snowflake) -> Vec<&Channel> {
    let mut children: Vec<&Channel> = channels
        .by_id
        .values()
        .filter(|channel| {
            channel.parent_id == Some(category)
                && channel.r#type != ChannelType::GuildCategory
                && !is_thread(channel)
        })
        .collect();
    children.sort_by_key(|channel| channel.id);
    children
}

/// What a category's "Mark as read" acks: its channels that are unread or mentioned.
fn category_targets(
    states: &ReadStates,
    channels: &Channels,
    category: Snowflake,
) -> Vec<Snowflake> {
    category_children(channels, category)
        .into_iter()
        .filter(|channel| unread_or_mentioned(states, channel))
        .map(|channel| channel.id)
        .collect()
}

/// What a guild's "Mark as read" acks (`GuildMenuData.tsx` `handleMarkAsRead`): every
/// channel of the guild unread or mentioned, and the unread threads, sorted by id.
fn guild_targets(states: &ReadStates, channels: &Channels, guild: Snowflake) -> Vec<Snowflake> {
    let mut targets: Vec<Snowflake> = channels
        .by_id
        .values()
        .filter(|channel| {
            channel.guild_id == Some(guild) && channel.r#type != ChannelType::GuildCategory
        })
        .filter(|channel| {
            if is_thread(channel) {
                thread_unread(states, channel)
            } else {
                unread_or_mentioned(states, channel)
            }
        })
        .map(|channel| channel.id)
        .collect();
    targets.sort();
    targets
}

/// Whether a channel of `category` has unread messages, muted or not (its "Mark as read"
/// is enabled; `CategoryMenuData.tsx` `hasUnread`).
#[must_use]
pub fn category_has_unread(app: &App, category: Snowflake) -> bool {
    category_children(&app.channels, category)
        .into_iter()
        .any(|channel| unread_in(&app.read_state, channel))
}

/// Whether the guild menu offers "Mark as read" (`GuildMenuData.tsx` `hasGuildUnread`): a
/// channel of the guild has unread messages, muted or not, or a thread counts (joined and
/// unread, or mentioned).
#[must_use]
pub fn guild_has_unread(app: &App, guild: Snowflake) -> bool {
    app.channels.by_id.values().any(|channel| {
        channel.guild_id == Some(guild)
            && channel.r#type != ChannelType::GuildCategory
            && if is_thread(channel) {
                thread_unread(&app.read_state, channel)
            } else {
                unread_in(&app.read_state, channel)
            }
    })
}

/// Whether `channel` shows as unread (its sidebar dot, the guild pill, the DM list): it has
/// a message newer than the user's read marker ([`has_unread_messages`]) and it is not muted
/// at any level ([`notif_settings::is_muted`]; Daily use 13, `ChannelUnreadState.ts`,
/// `GuildReadStateContributionMachine.ts:20-31`). A muted channel's mentions still count
/// ([`mention_count`]).
///
/// [`notif_settings::is_muted`]: crate::notif_settings::is_muted
#[must_use]
pub fn unread(app: &App, channel: Snowflake) -> bool {
    has_unread_messages(app, channel) && !crate::notif_settings::is_muted(app, channel)
}

/// Whether `channel` has a message newer than the user's read marker, muted or not (the
/// new-messages bar, "Mark as read"). A channel the client does not know, or one without
/// messages, has none; a channel that was never read has them as soon as it has a message.
#[must_use]
pub fn has_unread_messages(app: &App, channel: Snowflake) -> bool {
    let Some(last) = app
        .channels
        .by_id
        .get(&channel)
        .and_then(|channel| channel.last_message_id)
    else {
        return false;
    };
    app.read_state.last_read(channel) < Some(last)
}

/// Unread mentions in `channel`, as last reported by the server. Zero for a channel the
/// client does not know.
#[must_use]
pub fn mention_count(app: &App, channel: Snowflake) -> u32 {
    if !app.channels.by_id.contains_key(&channel) {
        return 0;
    }
    mention_count_of(&app.read_state, channel)
}

/// What "Mark as unread" on `message_id` acknowledges (`ReadStateCommands.ts:19-68`): the
/// loaded message before it, or the id one millisecond before it when it is the first
/// loaded, with `mention_count` = the loaded messages after that millisecond for which
/// [`notif_settings::mentions_me`] (`ReadStateEntry.computeMentionCountAfterAck`: a blocked
/// author never counts). `None` when the message is not loaded or nothing precedes it.
///
/// [`notif_settings::mentions_me`]: crate::notif_settings::mentions_me
#[must_use]
pub fn manual_ack(app: &App, channel_id: Snowflake, message_id: Snowflake) -> Option<ManualAck> {
    let items = &app.messages.by_channel.get(&channel_id)?.items;
    if !items.contains_key(&message_id) {
        return None;
    }
    let ack = previous_readable(items, message_id).filter(|id| id.0 != 0)?;
    let ack_millis = ack.0 >> 22;
    let mention_count = items
        .values()
        .filter(|record| {
            record.state == MessageState::Sent && record.message.id.0 >> 22 > ack_millis
        })
        .filter(|record| crate::notif_settings::mentions_me(app, &record.message))
        .count();
    Some(ManualAck {
        channel_id,
        message_id: ack,
        mention_count: u32::try_from(mention_count).unwrap_or(u32::MAX),
    })
}

/// `previousReadableMessageId`: the loaded message before `message_id`, else the id one
/// millisecond before it (`atPreviousMillisecond`).
pub(crate) fn previous_readable(
    items: &BTreeMap<Snowflake, MessageRecord>,
    message_id: Snowflake,
) -> Option<Snowflake> {
    items
        .range(..message_id)
        .rev()
        .find(|(_, record)| record.state == MessageState::Sent)
        .map(|(id, _)| *id)
        .or_else(|| {
            let millis = message_id.0 >> 22;
            (millis > 0).then(|| Snowflake((millis - 1) << 22))
        })
}
