//! The messages domain: loaded history per channel, live updates, and messages being sent.
//!
//! History is loaded newest-first in pages of [`PAGE_SIZE`]. A channel's `items` always hold
//! one contiguous run of its history. Normally the run ends at the newest message, which is
//! why a live message is only stored once the channel's first page is loaded or on its way:
//! a lone message would otherwise pass for the whole channel. After a jump to an old message
//! (`UserAction::JumpToMessage`, loaded with `around`) or a trim of the newest messages, the
//! run ends earlier ([`ChannelMessages::away_from_present`]): live messages are then not
//! stored, and `UserAction::JumpToPresent` loads the newest page again.
//!
//! At most [`MAX_LOADED_MESSAGES`] messages are kept per channel. Past that the run is cut
//! to [`TRUNCATED_VIEW_SIZE`] on the side away from the view, as the original's
//! `ChannelMessages.trimToWindow`: loading older history drops the newest, a live message
//! drops the oldest.
//!
//! The newest message of a channel whose history is not loaded can be known on its own
//! ([`Messages::newest`]): from `POST /users/@me/preload-messages` or a live message in a DM
//! (#1259). It is kept apart from the history, so it never passes for a loaded run. A channel
//! row rested on for 220 ms loads the channel's newest page ([`preload`]).
//!
//! A message being sent is shown at once, as a record with a provisional id (its nonce) and
//! [`MessageState::Pending`]. The gateway echo or the REST answer, whichever comes first,
//! replaces it with the real message. A send that fails stays in place as
//! [`MessageState::Failed`] until the user retries it; nothing is resent silently.

use std::collections::{BTreeMap, HashMap};

use fluxer_proto::gateway::PollVote;
use fluxer_proto::gateway::events::MessageUpdate;
use fluxer_proto::models::{MessageReference, Poll, SendMessageRequest, StickerItem};
use fluxer_proto::{
    Attachment, GatewayEvent, Message, MessageType, Reaction, ReactionEmoji, Snowflake, Timestamp,
    UserPrivate,
};

use crate::channels::Channels;
use crate::chat::UploadEvent;
use crate::chat::reactions::same_emoji;
use crate::effect::{ApiRequest, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::ui::UiState;

pub(crate) mod polls;
pub mod preload;

/// How many messages one history request asks for. A shorter answer means the channel has
/// nothing older.
pub const PAGE_SIZE: u8 = 50;

/// How many messages older than the target an "around" page of [`PAGE_SIZE`] holds when
/// the history goes on: `limit - 1 - limit / 2`.
const AROUND_OLDER: usize = PAGE_SIZE as usize - 1 - PAGE_SIZE as usize / 2;

/// The most messages kept of one channel (Text chat spec §6.2 "Navigation and read").
pub const MAX_LOADED_MESSAGES: usize = 200;

/// How many messages a trim keeps, next to the view.
pub const TRUNCATED_VIEW_SIZE: usize = 100;

/// Loaded messages per channel.
#[derive(Clone, Debug, Default)]
pub struct Messages {
    /// Channels that were opened or sent to in this session.
    pub by_channel: HashMap<Snowflake, ChannelMessages>,
    /// Send requests on their way: where the message is and its nonce.
    sending: HashMap<EffectId, (Snowflake, String)>,
    /// Messages sent with files (Text chat 12): the upload job's nonce and its channel. Their
    /// records are pending until the job is done, failed while it has failed; the job itself
    /// lives in [`Uploads`](crate::chat::Uploads).
    uploading: HashMap<String, Snowflake>,
    /// The highest message id seen anywhere, real or provisional. Provisional ids are
    /// allocated above it, so they are unique and sort after everything known.
    newest_seen: u64,
    /// The newest message known of a channel whose loaded run does not reach the present
    /// (or that has none): what a preload or a live DM message brought (#1259). At most one
    /// per channel; dropped once the channel's history reaches the present.
    latest: HashMap<Snowflake, Message>,
    /// The hover preload and the preview preload (#1259).
    preload: preload::Preload,
    /// Which poll votes the records already count.
    votes: polls::VoteLog,
}

/// What is loaded of one channel.
#[derive(Clone, Debug, Default)]
pub struct ChannelMessages {
    /// Messages by id, oldest first; messages being sent sit at the end under their
    /// provisional id.
    pub items: BTreeMap<Snowflake, MessageRecord>,
    /// The oldest message history requests have returned: the cursor for the next page.
    pub oldest_loaded: Option<Snowflake>,
    /// There is nothing older than `oldest_loaded` on the server.
    pub reached_start: bool,
    /// The history request on its way, if any.
    pub loading: Option<EffectId>,
    /// The message the request on its way loads the history around (a jump), if it does.
    pub loading_around: Option<Snowflake>,
    /// The loaded run does not reach the channel's newest message: after a jump to an old
    /// message, or after scrolling up trimmed the newest ones. Live messages are not stored
    /// meanwhile; "Jump to present" loads the newest page again.
    pub away_from_present: bool,
    /// Messages sent from here that the server has not confirmed (being sent, or failed), in
    /// the order they were sent.
    pub pending: Vec<PendingMessage>,
}

impl ChannelMessages {
    /// Whether the first page of history has arrived (it may have been empty).
    #[must_use]
    pub fn is_loaded(&self) -> bool {
        self.oldest_loaded.is_some() || self.reached_start
    }

    /// Forgets the unconfirmed message sent with `nonce`.
    fn drop_pending(&mut self, nonce: &str) {
        self.pending.retain(|pending| pending.nonce != nonce);
        if let Ok(provisional) = nonce.parse::<Snowflake>()
            && self
                .items
                .get(&provisional)
                .is_some_and(|record| record.state != MessageState::Sent)
        {
            self.items.remove(&provisional);
        }
    }

    /// Inserts a message the server has.
    fn insert_sent(&mut self, message: &Message) {
        self.items.insert(
            message.id,
            MessageRecord {
                message: message.clone(),
                state: MessageState::Sent,
            },
        );
    }

    /// Forgets the server's messages, keeping unconfirmed sends, to load a new run.
    fn clear_history(&mut self) {
        self.items
            .retain(|_, record| record.state != MessageState::Sent);
        self.oldest_loaded = None;
        self.reached_start = false;
        self.away_from_present = false;
    }

    /// Past [`MAX_LOADED_MESSAGES`], cuts the run to [`TRUNCATED_VIEW_SIZE`]: the newest
    /// are dropped when the view is at the top (`keep_oldest`), the oldest otherwise.
    fn trim(&mut self, keep_oldest: bool) {
        let sent: Vec<Snowflake> = self
            .items
            .iter()
            .filter(|(_, record)| record.state == MessageState::Sent)
            .map(|(id, _)| *id)
            .collect();
        if sent.len() <= MAX_LOADED_MESSAGES {
            return;
        }
        if keep_oldest {
            for id in &sent[TRUNCATED_VIEW_SIZE..] {
                self.items.remove(id);
            }
            self.away_from_present = true;
        } else {
            let first_kept = sent.len() - TRUNCATED_VIEW_SIZE;
            for id in &sent[..first_kept] {
                self.items.remove(id);
            }
            self.oldest_loaded = Some(sent[first_kept]);
            self.reached_start = false;
        }
    }

    fn remove(&mut self, ids: &[Snowflake]) {
        for id in ids {
            // Only the server's messages: a provisional id means nothing to it.
            if self
                .items
                .get(id)
                .is_some_and(|record| record.state == MessageState::Sent)
            {
                self.items.remove(id);
            }
        }
    }
}

/// One message in a channel's timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageRecord {
    pub message: Message,
    pub state: MessageState,
}

/// Whether the server has the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MessageState {
    /// It exists on the server.
    Sent,
    /// It is being sent.
    Pending,
    /// Sending failed; `UserAction::RetrySend` with its nonce tries again.
    Failed,
}

/// A message sent from this client that the server has not confirmed. Its record in
/// [`ChannelMessages::items`] is keyed by the nonce read as a snowflake.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingMessage {
    /// Identifies the send to the server and in `UserAction::RetrySend`: a `u64` in decimal.
    pub nonce: String,
    pub content: String,
    /// The whole request of a send from the composer (Text chat 11), sent again as is on
    /// retry; `None` for the Foundation path's plain `SendMessage`.
    pub request: Option<Box<SendMessageRequest>>,
    /// The store has no clock, so this is the time of the newest message it knew when the
    /// draft was sent: a lower bound that keeps the message last in the timeline, on the
    /// same day as the message before it.
    pub created_at: Timestamp,
}

/// What the pending row of a send shows besides its text, as the original's optimistic
/// message carries the picked sticker, the saved media's file (`sendOptimisticMessage`,
/// #374) and the poll.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PendingPreview {
    pub sticker_items: Vec<StickerItem>,
    pub attachments: Vec<Attachment>,
    pub poll: Option<Box<Poll>>,
}

impl Messages {
    /// The newest message known of `channel_id`: the last of its loaded run when that run
    /// reaches the present, else the one known on its own (a preload, a live DM message),
    /// else the last loaded. What the DM list previews (`DMListItem.tsx:149`,
    /// `Messages.getCachedMessages(channel.id)?.newest()`).
    #[must_use]
    pub fn newest(&self, channel_id: Snowflake) -> Option<&Message> {
        let loaded = self.by_channel.get(&channel_id);
        let run = loaded
            .and_then(|channel| channel.items.values().next_back())
            .map(|record| &record.message);
        if loaded.is_some_and(|channel| channel.is_loaded() && !channel.away_from_present) {
            return run;
        }
        self.latest.get(&channel_id).or(run)
    }

    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        me: &UserPrivate,
        channels: &mut Channels,
        ui: &mut UiState,
        effects: &mut Effects<'_>,
    ) {
        self.preload.note_opened(event);
        match event {
            CoreEvent::User(action) => match action {
                // Forum, media and link channels and categories have no messages to load
                // (Text chat 38).
                UserAction::SelectChannel(channel_id)
                    if channels
                        .by_id
                        .get(channel_id)
                        .is_none_or(crate::chat::channel_kinds::has_messages) =>
                {
                    self.open(*channel_id, effects);
                }
                // The thread side panel shows a channel of its own (Text chat 18).
                UserAction::OpenThread(thread_id) if channels.by_id.contains_key(thread_id) => {
                    self.open(*thread_id, effects);
                }
                UserAction::ScrolledToOldest(channel_id) => self.load_older(*channel_id, effects),
                UserAction::SendDraft(channel_id) => {
                    self.send_draft(*channel_id, me, channels, ui, effects);
                }
                UserAction::RetrySend { nonce } => {
                    if self.uploading.contains_key(nonce) {
                        self.set_upload_state(nonce, MessageState::Failed, MessageState::Pending);
                    } else {
                        self.retry(nonce, effects);
                    }
                }
                UserAction::CancelUpload { nonce } => {
                    if let Some(channel_id) = self.uploading.remove(nonce)
                        && let Some(channel) = self.by_channel.get_mut(&channel_id)
                    {
                        channel.drop_pending(nonce);
                    }
                }
                // "Delete" on a failed message forgets it here; the server never had it.
                UserAction::DeleteMessage {
                    channel_id,
                    message_id,
                    ..
                } => self.delete_failed(*channel_id, *message_id),
                UserAction::JumpToMessage {
                    channel_id,
                    message_id,
                } => self.jump(*channel_id, *message_id, effects),
                UserAction::JumpToPresent(channel_id) => {
                    self.jump_to_present(*channel_id, effects);
                }
                _ => {}
            },
            CoreEvent::Api(result) => match result {
                ApiResult::Messages {
                    channel_id,
                    before,
                    items,
                } => self.on_page(*channel_id, *before, items),
                ApiResult::MessagesAround {
                    channel_id,
                    around,
                    items,
                } => self.on_around(*channel_id, *around, items, channels),
                ApiResult::Sent { nonce, message } => {
                    self.sending.retain(|_, (_, sent)| sent != nonce);
                    if self.echoed_then_removed(message, nonce) {
                        // The gateway's echo settled this send before its REST answer, and
                        // the message was deleted since (#1559: a purge of the notes): the
                        // late answer must not bring it back.
                        self.uploading.remove(nonce.as_str());
                    } else {
                        self.confirm(message, Some(nonce));
                    }
                }
                ApiResult::Edited(message) => {
                    if let Some(record) = self.record_mut(message.channel_id, message.id) {
                        let held = std::mem::replace(&mut record.message, (**message).clone());
                        if let (Some(mut held), Some(new)) = (held.poll, &mut record.message.poll) {
                            polls::merge(&mut held, new);
                            *new = held;
                        }
                    }
                }
                ApiResult::PollVoted {
                    channel_id,
                    message_id,
                    answers,
                } => {
                    if let Some(poll) = self.poll_mut(*channel_id, *message_id) {
                        polls::voted(poll, answers);
                    }
                }
                ApiResult::Deleted {
                    channel_id,
                    message_id,
                } => self.remove(*channel_id, &[*message_id]),
                // The server sends a full `MESSAGE_UPDATE` too; this shows it at once.
                ApiResult::Pinned {
                    channel_id,
                    message_id,
                    pinned,
                } => {
                    if let Some(record) = self.record_mut(*channel_id, *message_id)
                        && record.state == MessageState::Sent
                    {
                        record.message.pinned = *pinned;
                    }
                }
                // The new thread opens in the side panel.
                ApiResult::ThreadCreated(thread) => self.open(thread.id, effects),
                _ => {}
            },
            CoreEvent::Gateway(event) => match event {
                GatewayEvent::Ready(_) => {
                    self.votes.clear();
                    self.reload(ui.selected_channel, effects);
                }
                GatewayEvent::MessageCreate(message) => self.on_create(message, me, channels),
                GatewayEvent::MessageUpdate(update) => self.on_update(update),
                GatewayEvent::MessageDelete { id, channel_id, .. } => {
                    self.remove(*channel_id, &[*id]);
                }
                GatewayEvent::MessageDeleteBulk {
                    ids, channel_id, ..
                } => {
                    self.remove(*channel_id, ids);
                }
                GatewayEvent::ReactionAdd(reaction) => self.on_reaction(
                    reaction.channel_id,
                    reaction.message_id,
                    &reaction.emoji,
                    reaction.user_id == me.id,
                    true,
                ),
                GatewayEvent::ReactionAddMany(many) => {
                    for entry in &many.reactions {
                        self.on_reaction(
                            many.channel_id,
                            many.message_id,
                            &entry.emoji,
                            entry.user_id == me.id,
                            true,
                        );
                    }
                }
                GatewayEvent::ReactionRemove(reaction) => self.on_reaction(
                    reaction.channel_id,
                    reaction.message_id,
                    &reaction.emoji,
                    reaction.user_id == me.id,
                    false,
                ),
                GatewayEvent::ReactionRemoveEmoji {
                    channel_id,
                    message_id,
                    emoji,
                    ..
                } => {
                    if let Some(record) = self.sent_mut(*channel_id, *message_id) {
                        record
                            .message
                            .reactions
                            .retain(|reaction| !same_emoji(&reaction.emoji, emoji));
                    }
                }
                GatewayEvent::ReactionRemoveAll {
                    channel_id,
                    message_id,
                    ..
                } => {
                    if let Some(record) = self.sent_mut(*channel_id, *message_id) {
                        record.message.reactions.clear();
                    }
                }
                GatewayEvent::PollVoteAdd(event) => {
                    let votes = std::slice::from_ref(&event.vote);
                    self.on_poll_votes(event.channel_id, event.message_id, votes, me.id, true);
                }
                GatewayEvent::PollVoteAddMany(event) => self.on_poll_votes(
                    event.channel_id,
                    event.message_id,
                    &event.votes,
                    me.id,
                    true,
                ),
                GatewayEvent::PollVoteRemove(event) => {
                    let votes = std::slice::from_ref(&event.vote);
                    self.on_poll_votes(event.channel_id, event.message_id, votes, me.id, false);
                }
                GatewayEvent::PollVoteRemoveMany(event) => self.on_poll_votes(
                    event.channel_id,
                    event.message_id,
                    &event.votes,
                    me.id,
                    false,
                ),
                GatewayEvent::PollOwnVotesUpdate(own) => {
                    if let Some(poll) = self.poll_mut(own.channel_id, own.message_id) {
                        polls::set_own(poll, &own.answer_ids);
                    }
                }
                GatewayEvent::ChannelDelete(channel) => self.forget(channel.id),
                GatewayEvent::ThreadDelete { id, .. } => self.forget(*id),
                _ => {}
            },
            CoreEvent::EffectFailed { id, .. } => self.on_failed(*id),
            CoreEvent::Upload(UploadEvent::Done { nonce, message }) => {
                self.confirm(message, Some(nonce));
            }
            CoreEvent::Upload(UploadEvent::Failed { nonce, .. }) => {
                self.set_upload_state(nonce, MessageState::Pending, MessageState::Failed);
            }
            CoreEvent::GatewayState(_)
            | CoreEvent::Timer(_)
            | CoreEvent::Persisted(_)
            | CoreEvent::GatewayError(_)
            | CoreEvent::Voice(_)
            | CoreEvent::Audio(_)
            | CoreEvent::Capture(_)
            | CoreEvent::Upload(UploadEvent::Progress { .. } | UploadEvent::ForumPostDone { .. })
            | CoreEvent::Files(_)
            | CoreEvent::Media(_)
            | CoreEvent::Update(_)
            | CoreEvent::Idle(_)
            | CoreEvent::SudoToken { .. }
            | CoreEvent::Shell(_)
            | CoreEvent::Camera(_)
            | CoreEvent::SystemUtcOffset { .. }
            | CoreEvent::Overlay(_)
            | CoreEvent::Games(_)
            | CoreEvent::Streamer(_)
            | CoreEvent::Speech(_)
            | CoreEvent::MediaSave(_)
            | CoreEvent::RequestProgress { .. }
            | CoreEvent::VoiceNote(_) => {}
        }
    }

    /// The provisional id and time a message sent now to `channel_id` gets, as
    /// `send_draft` allocates them: above everything known, so it is unique and last. `None`
    /// for a channel the client does not know.
    pub(crate) fn provisional(
        &self,
        channel_id: Snowflake,
        channels: &Channels,
    ) -> Option<(Snowflake, Timestamp)> {
        let channel = channels.by_id.get(&channel_id)?;
        let loaded = self.by_channel.get(&channel_id);
        let newest_here = loaded
            .and_then(|messages| messages.items.keys().next_back())
            .map_or(0, |id| id.0);
        let newest_on_server = channel.last_message_id.map_or(0, |id| id.0);
        let provisional = Snowflake(
            self.newest_seen
                .max(newest_here)
                .max(newest_on_server)
                .saturating_add(1),
        );
        let newest_shown = loaded.and_then(|messages| messages.items.values().next_back());
        let created_at = newest_shown.map_or(provisional.timestamp(), |record| {
            record.message.timestamp.max(provisional.timestamp())
        });
        Some((provisional, created_at))
    }

    /// Shows the message of an upload job that was just started (Text chat 12) as pending,
    /// under its provisional id (its nonce). Its outcome comes as
    /// [`UploadEvent`]s, the gateway echo or a cancel.
    pub(crate) fn show_upload(&mut self, message: Message) {
        let Some(nonce) = message.nonce.clone() else {
            return;
        };
        self.newest_seen = self.newest_seen.max(message.id.0);
        self.uploading.insert(nonce, message.channel_id);
        self.by_channel
            .entry(message.channel_id)
            .or_default()
            .items
            .insert(
                message.id,
                MessageRecord {
                    message,
                    state: MessageState::Pending,
                },
            );
    }

    /// Moves the record of the upload job `nonce` from `from` to `to`.
    fn set_upload_state(&mut self, nonce: &str, from: MessageState, to: MessageState) {
        let Some(&channel_id) = self.uploading.get(nonce) else {
            return;
        };
        let Ok(provisional) = nonce.parse::<Snowflake>() else {
            return;
        };
        if let Some(record) = self.record_mut(channel_id, provisional)
            && record.state == from
        {
            record.state = to;
        }
    }

    /// The channel (or thread) is gone: so is everything loaded of it.
    fn forget(&mut self, channel_id: Snowflake) {
        if let Some(channel) = self.by_channel.remove(&channel_id) {
            for id in channel.items.keys() {
                self.votes.forget(*id);
            }
        }
        self.latest.remove(&channel_id);
        self.sending
            .retain(|_, (sending_to, _)| *sending_to != channel_id);
        self.uploading
            .retain(|_, uploading_to| *uploading_to != channel_id);
    }

    /// The channel was selected: fetch its first page unless it is there or on its way.
    fn open(&mut self, channel_id: Snowflake, effects: &mut Effects<'_>) {
        let channel = self.by_channel.entry(channel_id).or_default();
        if channel.is_loaded() || channel.loading.is_some() {
            return;
        }
        channel.loading = Some(effects.api(ApiRequest::FetchMessages {
            channel_id,
            before: None,
            around: None,
            limit: PAGE_SIZE,
        }));
    }

    /// A jump to a message (search, a reply, a link): its history is loaded around it unless
    /// it is loaded already. What is loaded stays until the answer replaces it.
    fn jump(&mut self, channel_id: Snowflake, message_id: Snowflake, effects: &mut Effects<'_>) {
        let channel = self.by_channel.entry(channel_id).or_default();
        if channel
            .items
            .get(&message_id)
            .is_some_and(|record| record.state == MessageState::Sent)
        {
            return;
        }
        channel.loading_around = Some(message_id);
        channel.loading = Some(effects.api(ApiRequest::FetchMessages {
            channel_id,
            before: None,
            around: Some(message_id),
            limit: PAGE_SIZE,
        }));
    }

    /// "Jump to present": when the newest message is not loaded (or a jump is on its way),
    /// the history is dropped and the newest page fetched again.
    fn jump_to_present(&mut self, channel_id: Snowflake, effects: &mut Effects<'_>) {
        let Some(channel) = self.by_channel.get_mut(&channel_id) else {
            return;
        };
        if !channel.away_from_present && channel.loading_around.is_none() {
            return;
        }
        channel.clear_history();
        channel.loading_around = None;
        channel.loading = Some(effects.api(ApiRequest::FetchMessages {
            channel_id,
            before: None,
            around: None,
            limit: PAGE_SIZE,
        }));
    }

    /// The history around a message jumped to: it replaces what was loaded. Only the answer
    /// to the jump on its way is taken.
    fn on_around(
        &mut self,
        channel_id: Snowflake,
        around: Snowflake,
        items: &[Message],
        channels: &Channels,
    ) {
        let Some(channel) = self.by_channel.get_mut(&channel_id) else {
            tracing::debug!(%channel_id, "dropping a jump page for a channel that is not open");
            return;
        };
        if channel.loading_around != Some(around) {
            tracing::debug!(%channel_id, "dropping a jump page nobody is waiting for");
            return;
        }
        channel.loading = None;
        channel.loading_around = None;
        channel.clear_history();
        for message in items {
            if message.channel_id != channel_id {
                tracing::debug!(%channel_id, "skipping a message of another channel in a page");
                continue;
            }
            self.newest_seen = self.newest_seen.max(message.id.0);
            channel.oldest_loaded = Some(
                channel
                    .oldest_loaded
                    .map_or(message.id, |oldest| oldest.min(message.id)),
            );
            channel.insert_sent(message);
        }
        // The start is reached when the older side is short, counted on its own as the
        // original's `calculateAroundPaginationState` (`MessagePaginationUtils.ts`): the
        // server answers `limit / 2` newer and `limit - 1 - limit / 2` older messages, so a
        // short answer usually means only the newer side ran out.
        let older = channel
            .items
            .range(..around)
            .filter(|(_, record)| record.state == MessageState::Sent)
            .count();
        channel.reached_start = older < AROUND_OLDER;
        let newest_loaded = channel
            .items
            .iter()
            .rev()
            .find(|(_, record)| record.state == MessageState::Sent)
            .map(|(id, _)| *id);
        let newest = channels
            .by_id
            .get(&channel_id)
            .and_then(|channel| channel.last_message_id);
        channel.away_from_present = match (newest_loaded, newest) {
            (Some(loaded), Some(newest)) => loaded < newest,
            _ => false,
        };
        channel.trim(true);
        self.settle_latest(channel_id);
    }

    /// Forgets the message known on its own of a channel whose run now reaches the present.
    fn settle_latest(&mut self, channel_id: Snowflake) {
        if self
            .by_channel
            .get(&channel_id)
            .is_some_and(|channel| channel.is_loaded() && !channel.away_from_present)
        {
            self.latest.remove(&channel_id);
        }
    }

    /// Keeps `message` as the newest known of its channel unless a newer one is.
    fn keep_latest(&mut self, message: &Message) {
        self.newest_seen = self.newest_seen.max(message.id.0);
        let newer = self
            .latest
            .get(&message.channel_id)
            .is_none_or(|known| known.id < message.id);
        if newer {
            self.latest.insert(message.channel_id, message.clone());
        }
    }

    /// The list was scrolled to its oldest message: fetch the page before it, one at a time.
    fn load_older(&mut self, channel_id: Snowflake, effects: &mut Effects<'_>) {
        let Some(channel) = self.by_channel.get_mut(&channel_id) else {
            return;
        };
        if channel.reached_start || channel.loading.is_some() {
            return;
        }
        let Some(oldest) = channel.oldest_loaded else {
            return;
        };
        channel.loading = Some(effects.api(ApiRequest::FetchMessages {
            channel_id,
            before: Some(oldest),
            around: None,
            limit: PAGE_SIZE,
        }));
    }

    /// A page of history arrived. REST answers carry no request id, so the page is matched
    /// by its cursor: anything but the page this channel is waiting for is dropped.
    fn on_page(&mut self, channel_id: Snowflake, before: Option<Snowflake>, items: &[Message]) {
        let Some(channel) = self.by_channel.get_mut(&channel_id) else {
            tracing::debug!(%channel_id, "dropping a history page for a channel that is not open");
            return;
        };
        let expected = if channel.is_loaded() {
            channel.oldest_loaded
        } else {
            None
        };
        if channel.loading.is_none() || channel.loading_around.is_some() || before != expected {
            tracing::debug!(%channel_id, "dropping a history page nobody is waiting for");
            return;
        }
        channel.loading = None;
        if items.len() < usize::from(PAGE_SIZE) {
            channel.reached_start = true;
        }
        for message in items {
            if message.channel_id != channel_id {
                tracing::debug!(%channel_id, "skipping a message of another channel in a page");
                continue;
            }
            self.newest_seen = self.newest_seen.max(message.id.0);
            channel.oldest_loaded = Some(
                channel
                    .oldest_loaded
                    .map_or(message.id, |oldest| oldest.min(message.id)),
            );
            channel.insert_sent(message);
        }
        // Scrolling up: past the cap the newest messages go.
        channel.trim(true);
        self.settle_latest(channel_id);
    }

    fn on_create(&mut self, message: &Message, me: &UserPrivate, channels: &mut Channels) {
        let Some(channel) = channels.by_id.get_mut(&message.channel_id) else {
            // Review Focus 2: no storage and no unread state for a channel nobody knows.
            tracing::debug!(
                channel_id = %message.channel_id,
                "ignoring a message for an unknown channel"
            );
            return;
        };
        // The unread marker is derived from this (see `read_state::unread`).
        if channel.last_message_id < Some(message.id) {
            channel.last_message_id = Some(message.id);
        }
        let dm = channel.r#type == fluxer_proto::ChannelType::Dm;
        // Only my own echo can settle one of my sends; somebody else's nonce means nothing.
        let nonce = message
            .nonce
            .as_deref()
            .filter(|_| message.author.id == me.id);
        self.confirm(message, nonce);
        // Not stored with the history (none is loaded, or it does not reach the present):
        // in a DM, or where one is known already, it is the newest message on its own, the
        // DM list's preview (#1259).
        let stored = self
            .by_channel
            .get(&message.channel_id)
            .is_some_and(|channel| channel.items.contains_key(&message.id));
        if stored {
            self.settle_latest(message.channel_id);
            // Stored in a run still loading: the message known on its own stays the preview
            // until the run reaches the present, so it must not be older than this one.
            if self.latest.contains_key(&message.channel_id) {
                self.keep_latest(message);
            }
        } else if dm || self.latest.contains_key(&message.channel_id) {
            self.keep_latest(message);
        }
    }

    /// Whether the send of `nonce` was settled already, by the gateway's echo (nothing is
    /// pending under it any more), and `message` is no longer stored: a `MESSAGE_DELETE` or
    /// `MESSAGE_DELETE_BULK` came between the echo and the REST answer, which the server
    /// sends in that order but which reach the client on two connections.
    fn echoed_then_removed(&self, message: &Message, nonce: &str) -> bool {
        self.by_channel
            .get(&message.channel_id)
            .is_some_and(|channel| {
                !channel.pending.iter().any(|pending| pending.nonce == nonce)
                    && !channel.items.contains_key(&message.id)
            })
    }

    /// Stores a message the server has, replacing the pending one sent with `nonce`.
    fn confirm(&mut self, message: &Message, nonce: Option<&str>) {
        self.newest_seen = self.newest_seen.max(message.id.0);
        let Some(channel) = self.by_channel.get_mut(&message.channel_id) else {
            return;
        };
        if let Some(nonce) = nonce {
            channel.drop_pending(nonce);
            self.uploading.remove(nonce);
        }
        // While the first page is on its way the message is kept too: the page may have
        // been put together before the message existed. Away from the present it is not:
        // the run does not reach it.
        let reaches_present = channel.is_loaded() || channel.loading.is_some();
        if reaches_present && !channel.away_from_present && channel.loading_around.is_none() {
            channel.insert_sent(message);
            // At the bottom: past the cap the oldest messages go.
            channel.trim(false);
        }
    }

    /// An edit, applied to the loaded record and to the message known on its own.
    fn on_update(&mut self, update: &MessageUpdate) {
        if let Some(known) = self
            .latest
            .get_mut(&update.channel_id)
            .filter(|known| known.id == update.id)
        {
            apply_update(known, update);
        }
        let Some(record) = self.record_mut(update.channel_id, update.id) else {
            return;
        };
        if record.state != MessageState::Sent {
            return;
        }
        apply_update(&mut record.message, update);
    }

    fn delete_failed(&mut self, channel_id: Snowflake, message_id: Snowflake) {
        let Some(channel) = self.by_channel.get_mut(&channel_id) else {
            return;
        };
        if channel
            .items
            .get(&message_id)
            .is_some_and(|record| record.state == MessageState::Failed)
        {
            let nonce = message_id.to_string();
            channel.drop_pending(&nonce);
            self.uploading.remove(&nonce);
        }
    }

    fn remove(&mut self, channel_id: Snowflake, ids: &[Snowflake]) {
        if let Some(channel) = self.by_channel.get_mut(&channel_id) {
            channel.remove(ids);
        }
        for id in ids {
            self.votes.forget(*id);
        }
        if self
            .latest
            .get(&channel_id)
            .is_some_and(|known| ids.contains(&known.id))
        {
            self.latest.remove(&channel_id);
        }
    }

    /// A message the server has (not one being sent).
    fn sent_mut(&mut self, channel_id: Snowflake, id: Snowflake) -> Option<&mut MessageRecord> {
        self.record_mut(channel_id, id)
            .filter(|record| record.state == MessageState::Sent)
    }

    /// The poll of a message the server has.
    fn poll_mut(&mut self, channel_id: Snowflake, id: Snowflake) -> Option<&mut Poll> {
        self.sent_mut(channel_id, id)?.message.poll.as_deref_mut()
    }

    fn on_poll_votes(
        &mut self,
        channel_id: Snowflake,
        message_id: Snowflake,
        votes: &[PollVote],
        me: Snowflake,
        add: bool,
    ) {
        let poll = self
            .by_channel
            .get_mut(&channel_id)
            .and_then(|channel| channel.items.get_mut(&message_id))
            .and_then(|record| record.message.poll.as_deref_mut());
        let Some(poll) = poll else {
            // What was noted of its votes is out of date once one is missed.
            self.votes.forget(message_id);
            return;
        };
        for vote in votes {
            self.votes.apply(poll, message_id, me, vote, add);
        }
    }

    /// One reaction added or removed on the server. Counts are all the client has of other
    /// users, so their events count up and down; this user's own reaction is the `me` flag,
    /// so its events are idempotent (an echo of a change the record already shows, or a
    /// `DELETE` the server echoes although there was nothing to remove, changes nothing).
    /// What the user is changing is laid over the record by `chat::reactions`, never
    /// written into it.
    fn on_reaction(
        &mut self,
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: &ReactionEmoji,
        mine: bool,
        add: bool,
    ) {
        let Some(record) = self.sent_mut(channel_id, message_id) else {
            return;
        };
        let reactions = &mut record.message.reactions;
        let index = reactions
            .iter()
            .position(|reaction| same_emoji(&reaction.emoji, emoji));
        match (index, add) {
            (None, true) => reactions.push(Reaction {
                emoji: emoji.clone(),
                count: 1,
                me: mine,
            }),
            (None, false) => {}
            (Some(index), true) => {
                let reaction = &mut reactions[index];
                if !(mine && reaction.me) {
                    reaction.count = reaction.count.saturating_add(1);
                    reaction.me |= mine;
                }
            }
            (Some(index), false) => {
                let reaction = &mut reactions[index];
                if mine {
                    if reaction.me {
                        reaction.me = false;
                        reaction.count = reaction.count.saturating_sub(1);
                    }
                } else if reaction.count > u32::from(reaction.me) {
                    // Never below this user's own reaction.
                    reaction.count -= 1;
                }
                if reaction.count == 0 {
                    reactions.remove(index);
                }
            }
        }
    }

    fn record_mut(&mut self, channel_id: Snowflake, id: Snowflake) -> Option<&mut MessageRecord> {
        self.by_channel.get_mut(&channel_id)?.items.get_mut(&id)
    }

    fn send_draft(
        &mut self,
        channel_id: Snowflake,
        me: &UserPrivate,
        channels: &Channels,
        ui: &mut UiState,
        effects: &mut Effects<'_>,
    ) {
        if !channels.by_id.contains_key(&channel_id) {
            tracing::debug!(%channel_id, "not sending to an unknown channel");
            return;
        }
        let content = match ui.drafts.get(&channel_id) {
            Some(draft) if !draft.trim().is_empty() => draft.trim().to_owned(),
            _ => return,
        };
        ui.drafts.remove(&channel_id);
        let request = SendMessageRequest {
            content,
            ..SendMessageRequest::default()
        };
        self.send(
            channel_id,
            request,
            false,
            PendingPreview::default(),
            me,
            channels,
            effects,
        );
    }

    /// Sends a message the composer prepared (Text chat 11): shown at once as pending, sent
    /// as [`ApiRequest::SendRichMessage`] with a nonce allocated here. `preview` is what the
    /// pending row shows besides the text (a sticker, saved media; #374).
    pub(crate) fn send_request(
        &mut self,
        channel_id: Snowflake,
        request: SendMessageRequest,
        preview: PendingPreview,
        me: &UserPrivate,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        if !channels.by_id.contains_key(&channel_id) {
            tracing::debug!(%channel_id, "not sending to an unknown channel");
            return;
        }
        self.send(channel_id, request, true, preview, me, channels, effects);
    }

    #[allow(clippy::too_many_arguments)]
    fn send(
        &mut self,
        channel_id: Snowflake,
        mut request: SendMessageRequest,
        rich: bool,
        preview: PendingPreview,
        me: &UserPrivate,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        let Some(channel) = channels.by_id.get(&channel_id) else {
            return;
        };
        let messages = self.by_channel.entry(channel_id).or_default();
        let newest_here = messages.items.keys().next_back().map_or(0, |id| id.0);
        let newest_on_server = channel.last_message_id.map_or(0, |id| id.0);
        let provisional = Snowflake(
            self.newest_seen
                .max(newest_here)
                .max(newest_on_server)
                .saturating_add(1),
        );
        self.newest_seen = provisional.0;
        let nonce = provisional.to_string();
        request.nonce.clone_from(&nonce);
        // The newest time the store knows of, by id or by the list it will be shown in.
        let newest_shown = messages.items.values().next_back();
        let created_at = newest_shown.map_or(provisional.timestamp(), |record| {
            record.message.timestamp.max(provisional.timestamp())
        });
        let reference = request
            .message_reference
            .as_ref()
            .map(|reference| MessageReference {
                channel_id: reference.channel_id,
                message_id: Some(reference.message_id),
                guild_id: reference.guild_id,
                r#type: reference.r#type,
            });
        let content = request.content.clone();

        messages.items.insert(
            provisional,
            MessageRecord {
                message: Message {
                    id: provisional,
                    channel_id,
                    author: me.partial(),
                    webhook_id: None,
                    r#type: if reference.is_some() {
                        MessageType::Reply
                    } else {
                        MessageType::Default
                    },
                    flags: 0,
                    content: content.clone(),
                    timestamp: created_at,
                    edited_timestamp: None,
                    pinned: false,
                    mention_everyone: false,
                    // A `/tts` send shows as one until the echo (read aloud Task 14).
                    tts: request.tts,
                    mentions: Vec::new(),
                    mention_roles: Vec::new(),
                    attachments: preview.attachments,
                    embeds: Vec::new(),
                    reactions: Vec::new(),
                    sticker_items: preview.sticker_items,
                    message_snapshots: Vec::new(),
                    thread: None,
                    mention_channels: Vec::new(),
                    message_reference: reference,
                    referenced_message: None,
                    nonce: Some(nonce.clone()),
                    call: None,
                    poll: preview.poll,
                },
                state: MessageState::Pending,
            },
        );
        let rich = rich.then(|| Box::new(request));
        messages.pending.push(PendingMessage {
            nonce: nonce.clone(),
            content: content.clone(),
            request: rich.clone(),
            created_at,
        });
        let id = effects.api(send_request_for(channel_id, &content, &nonce, rich));
        self.sending.insert(id, (channel_id, nonce));
    }

    /// Sends a failed message again, with the same nonce so the server can deduplicate.
    fn retry(&mut self, nonce: &str, effects: &mut Effects<'_>) {
        let Ok(provisional) = nonce.parse::<Snowflake>() else {
            return;
        };
        for (channel_id, channel) in &mut self.by_channel {
            let Some(pending) = channel
                .pending
                .iter()
                .find(|pending| pending.nonce == nonce)
            else {
                continue;
            };
            let Some(record) = channel.items.get_mut(&provisional) else {
                return;
            };
            if record.state != MessageState::Failed {
                tracing::debug!("ignoring a retry for a message that has not failed");
                return;
            }
            record.state = MessageState::Pending;
            let id = effects.api(send_request_for(
                *channel_id,
                &pending.content,
                nonce,
                pending.request.clone(),
            ));
            self.sending.insert(id, (*channel_id, nonce.to_owned()));
            return;
        }
    }

    fn on_failed(&mut self, id: EffectId) {
        if let Some((channel_id, nonce)) = self.sending.remove(&id) {
            let record = nonce
                .parse::<Snowflake>()
                .ok()
                .and_then(|provisional| self.record_mut(channel_id, provisional));
            // Not there any more if the gateway echo confirmed the message meanwhile.
            if let Some(record) = record
                && record.state == MessageState::Pending
            {
                record.state = MessageState::Failed;
            }
            return;
        }
        for channel in self.by_channel.values_mut() {
            if channel.loading == Some(id) {
                // The next select, scroll or jump asks again.
                channel.loading = None;
                channel.loading_around = None;
                return;
            }
        }
    }

    /// `READY` starts a new gateway session (a resume does not send it), so messages may
    /// have been missed: the history of every open channel is dropped and its first page
    /// fetched again. Unconfirmed sends stay.
    ///
    /// A channel only rested on (never opened, not the selected one) is not loaded again:
    /// its history is dropped, its newest message kept on its own for the DM list's preview,
    /// and the next rest on its row loads it again (#1259).
    fn reload(&mut self, selected: Option<Snowflake>, effects: &mut Effects<'_>) {
        for channel_id in self.preload.take_rested() {
            if Some(channel_id) == selected {
                continue;
            }
            let Some(channel) = self.by_channel.remove(&channel_id) else {
                continue;
            };
            if let Some(newest) = channel
                .items
                .values()
                .rev()
                .find(|record| record.state == MessageState::Sent)
            {
                let newest = newest.message.clone();
                self.keep_latest(&newest);
            }
        }
        let mut open: Vec<Snowflake> = self
            .by_channel
            .iter()
            .filter(|(_, channel)| channel.is_loaded() || channel.loading.is_some())
            .map(|(channel_id, _)| *channel_id)
            .collect();
        open.sort_unstable();
        for channel_id in open {
            let Some(channel) = self.by_channel.get_mut(&channel_id) else {
                continue;
            };
            channel.clear_history();
            channel.loading_around = None;
            channel.loading = Some(effects.api(ApiRequest::FetchMessages {
                channel_id,
                before: None,
                around: None,
                limit: PAGE_SIZE,
            }));
        }
    }
}

/// Applies an update to `message`. `None` in an update means "not part of this update",
/// never "cleared".
fn apply_update(message: &mut Message, update: &MessageUpdate) {
    if let Some(content) = &update.content {
        message.content.clone_from(content);
    }
    if let Some(edited) = update.edited_timestamp {
        message.edited_timestamp = Some(edited);
    }
    if let Some(embeds) = &update.embeds {
        message.embeds.clone_from(embeds);
    }
    if let Some(attachments) = &update.attachments {
        message.attachments.clone_from(attachments);
    }
    if let Some(pinned) = update.pinned {
        message.pinned = pinned;
    }
    if let Some(flags) = update.flags {
        message.flags = flags;
    }
    if let Some(mentions) = &update.mentions {
        message.mentions.clone_from(mentions);
    }
    match (&mut message.poll, &update.poll) {
        (Some(held), Some(new)) => polls::merge(held, new),
        (held @ None, Some(new)) => *held = Some(new.clone()),
        (_, None) => {}
    }
}

/// The request of a send: the composer's whole request, or the Foundation path's plain one.
fn send_request_for(
    channel_id: Snowflake,
    content: &str,
    nonce: &str,
    rich: Option<Box<SendMessageRequest>>,
) -> ApiRequest {
    match rich {
        Some(request) => ApiRequest::SendRichMessage {
            channel_id,
            request,
        },
        None => ApiRequest::SendMessage {
            channel_id,
            content: content.to_owned(),
            nonce: nonce.to_owned(),
        },
    }
}
