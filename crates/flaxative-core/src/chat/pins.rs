//! The pins popout and the inbox (bookmarks, recent mentions) (Text chat spec §3.7, §6.2
//! "Message actions").
//!
//! Pins are fetched when the popout opens, newest first, in pages of [`PINS_PAGE_SIZE`]; the
//! next page is asked for before the oldest `pinned_at` shown (the cursor is a time). Pins are
//! acked when the popout opens and the channel has pins newer than the read state's. Bookmarks
//! and recent mentions are fetched when their inbox tab first opens; bookmarks change with
//! `SAVED_MESSAGE_CREATE|DELETE` and `FAVORITE_ITEM_*`. Whether one message is bookmarked is
//! kept apart from the list ([`Inbox::is_saved`]), as the list holds only the pages loaded.

use std::collections::HashMap;
use std::time::Duration;

use fluxer_proto::models::{MentionsQuery, PinnedMessage, PinsQuery, SavedMessage};
use fluxer_proto::{GatewayEvent, Message, Snowflake, Timestamp};

use super::favorites::Target;
use super::port::InboxTab;
use super::saved::SavedStates;
use super::state::ChatLimits;
use super::{ChatCtx, Effects};
use crate::effect::ApiRequest;
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;

/// Pins per page (`PIN_PAGE_SIZE` of the original's `ChannelPinsCommands.ts`; the server takes
/// 1–50).
pub const PINS_PAGE_SIZE: u8 = 25;
/// Bookmarks per page (`SAVED_MESSAGES_PAGE_SIZE`, `LimitConstants.ts`).
pub const SAVED_MESSAGES_PAGE_SIZE: u8 = 50;
/// Recent mentions per page (`MAX_MESSAGES_PER_CHANNEL`, as `RecentMentionCommands.ts` asks).
pub const MENTIONS_PAGE_SIZE: u8 = 50;
/// The API error code of a save over the bookmark limit.
const MAX_BOOKMARKS: &str = "MAX_BOOKMARKS";
/// The toasts after a bookmark could not be changed.
const BOOKMARK_NOT_ADDED: &str = "Couldn't add the bookmark";
const BOOKMARK_NOT_REMOVED: &str = "Couldn't remove the bookmark";

/// The pinned messages of the channels whose popout was opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pins {
    /// The channel whose pins popout is open.
    pub open: Option<Snowflake>,
    pub by_channel: HashMap<Snowflake, PinsList>,
    /// The newest pin time acked per channel in this session.
    acked: HashMap<Snowflake, Timestamp>,
}

/// One channel's pins, newest first, as loaded so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PinsList {
    pub items: Vec<PinnedMessage>,
    pub has_more: bool,
    /// The page request on its way.
    pub loading: Option<EffectId>,
    /// The cursor of that request (`None`: the newest page, which replaces the list).
    loading_before: Option<Timestamp>,
}

/// The inbox popout.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inbox {
    pub favorites: super::favorites::Library,
    /// The tab shown, when the popout is open.
    pub open: Option<InboxTab>,
    /// Newest bookmark first.
    pub bookmarks: Vec<SavedMessage>,
    pub mentions: Vec<Message>,
    /// A request for the shown tab on its way.
    pub loading: Option<EffectId>,
    /// Whether each list was fetched in this session.
    pub bookmarks_loaded: bool,
    pub mentions_loaded: bool,
    /// The last page of each list was full: there may be more (`hasMore`, #395).
    pub bookmarks_more: bool,
    pub mentions_more: bool,
    /// The request on its way is a next page, to add to the list (`isLoadingMore`).
    pub loading_more: bool,
    /// Why the last bookmark was not added, until the inbox closes or a bookmark is removed.
    pub refusal: Option<InboxRefusal>,
    states: SavedStates,
    loading_tab: Option<InboxTab>,
    /// The page of bookmarks on its way.
    bookmarks_page: Option<BookmarksPage>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BookmarksPage {
    before: Option<Snowflake>,
    /// The sequence number of the request: a bookmark changed since is newer than the page.
    as_of: u64,
}

/// Why a bookmark was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InboxRefusal {
    /// "Bookmark limit reached": the user has `max` bookmarks.
    BookmarkLimit { max: u32 },
}

impl Pins {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => match action {
                UserAction::OpenPins(channel_id) => self.open(*channel_id, ctx, effects),
                UserAction::ClosePins => self.open = None,
                UserAction::LoadMorePins => self.load_more(effects),
                _ => {}
            },
            CoreEvent::Api(result) => match result {
                ApiResult::Pins {
                    channel_id,
                    before,
                    page,
                } => {
                    let Some(list) = self.by_channel.get_mut(channel_id) else {
                        return;
                    };
                    if list.loading.is_none() || list.loading_before != *before {
                        tracing::debug!(%channel_id, "dropping a pins page nobody is waiting for");
                        return;
                    }
                    list.loading = None;
                    list.loading_before = None;
                    if before.is_none() {
                        list.items.clear();
                    }
                    list.items.extend(page.items.iter().cloned());
                    list.has_more = page.has_more;
                }
                ApiResult::Pinned {
                    channel_id,
                    message_id,
                    pinned,
                } => {
                    if *pinned {
                        self.changed(*channel_id, effects);
                    } else {
                        self.remove(*channel_id, &[*message_id]);
                    }
                }
                ApiResult::PinsAcked { .. } => {}
                _ => {}
            },
            CoreEvent::Gateway(event) => match event {
                GatewayEvent::ChannelPinsUpdate { channel_id, .. } => {
                    self.changed(*channel_id, effects);
                }
                GatewayEvent::MessageDelete { id, channel_id, .. } => {
                    self.remove(*channel_id, &[*id]);
                }
                GatewayEvent::MessageDeleteBulk {
                    ids, channel_id, ..
                } => self.remove(*channel_id, ids),
                GatewayEvent::MessageUpdate(update) => {
                    // Unpinned elsewhere.
                    if update.pinned == Some(false) {
                        self.remove(update.channel_id, &[update.id]);
                    }
                }
                GatewayEvent::ChannelDelete(channel) => {
                    self.by_channel.remove(&channel.id);
                    if self.open == Some(channel.id) {
                        self.open = None;
                    }
                }
                _ => {}
            },
            CoreEvent::EffectFailed { id, .. } => {
                // A first page that failed is asked for again on the next opening.
                self.by_channel.retain(|_, list| {
                    list.loading != Some(*id)
                        || !list.items.is_empty()
                        || list.loading_before.is_some()
                });
                for list in self.by_channel.values_mut() {
                    if list.loading == Some(*id) {
                        list.loading = None;
                        list.loading_before = None;
                    }
                }
            }
            _ => {}
        }
    }

    fn open(&mut self, channel_id: Snowflake, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
            return;
        };
        self.open = Some(channel_id);
        if !self.by_channel.contains_key(&channel_id) {
            self.fetch(channel_id, None, effects);
        }
        // `ReadStates.ackPins`: only when there are pins newer than the ones read.
        if let Some(last_pin) = channel.last_pin_timestamp {
            let read = ctx
                .read_state
                .by_channel
                .get(&channel_id)
                .and_then(|state| state.last_pin_timestamp);
            let acked = self.acked.get(&channel_id).copied();
            if read.max(acked) < Some(last_pin) {
                self.acked.insert(channel_id, last_pin);
                effects.api(ApiRequest::AckPins { channel_id });
            }
        }
    }

    fn load_more(&mut self, effects: &mut Effects<'_>) {
        let Some(channel_id) = self.open else {
            return;
        };
        let Some(list) = self.by_channel.get(&channel_id) else {
            return;
        };
        if !list.has_more || list.loading.is_some() {
            return;
        }
        let Some(before) = list.items.last().map(|pin| pin.pinned_at) else {
            return;
        };
        self.fetch(channel_id, Some(before), effects);
    }

    fn fetch(
        &mut self,
        channel_id: Snowflake,
        before: Option<Timestamp>,
        effects: &mut Effects<'_>,
    ) {
        let id = effects.api(ApiRequest::FetchPins {
            channel_id,
            query: PinsQuery {
                limit: PINS_PAGE_SIZE,
                before,
            },
        });
        let list = self.by_channel.entry(channel_id).or_default();
        list.loading = Some(id);
        list.loading_before = before;
    }

    /// The channel's pins changed: the open popout reloads its newest page, a closed one
    /// forgets what it had.
    fn changed(&mut self, channel_id: Snowflake, effects: &mut Effects<'_>) {
        if self.open == Some(channel_id) {
            let reloading = self
                .by_channel
                .get(&channel_id)
                .is_some_and(|list| list.loading.is_some() && list.loading_before.is_none());
            if !reloading {
                self.fetch(channel_id, None, effects);
            }
        } else {
            self.by_channel.remove(&channel_id);
        }
    }

    fn remove(&mut self, channel_id: Snowflake, ids: &[Snowflake]) {
        if let Some(list) = self.by_channel.get_mut(&channel_id) {
            list.items.retain(|pin| !ids.contains(&pin.message.id));
        }
    }
}

impl Inbox {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        toast: &mut Option<String>,
        effects: &mut Effects<'_>,
    ) {
        self.on_event(event, ctx, toast, effects);
        // `ctx` has the roles, members and channels as this event left them.
        if matches!(event, CoreEvent::Gateway(_) | CoreEvent::Api(_)) {
            self.favorites.recheck(ctx);
        }
    }

    fn on_event(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        toast: &mut Option<String>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => match action {
                UserAction::OpenInbox(tab) => {
                    self.favorites = Default::default();
                    self.open(*tab, effects);
                }
                UserAction::Favorites(action) if self.open.is_some() && !ctx.me.bot => {
                    if let super::favorites::Action::ConfirmArchive(view, ticket) = action.as_ref()
                    {
                        self.favorites.confirm_archive(
                            *view,
                            ticket,
                            ctx.now.as_offset_date_time(),
                            super::state::resolve_limits(
                                ctx.session,
                                ctx.guilds,
                                ctx.channels,
                                None,
                            )
                            .max_attachment_size,
                            effects,
                        );
                    } else {
                        self.favorites.act(action, effects)
                    }
                }
                UserAction::CloseInbox => {
                    self.favorites = Default::default();
                    self.open = None;
                    self.refusal = None;
                }
                UserAction::ToggleBookmark {
                    channel_id,
                    message_id,
                } => self.toggle(*channel_id, *message_id, ctx, effects),
                UserAction::RefreshBookmark {
                    channel_id,
                    message_id,
                } if self.states.needs_refresh(*message_id, ctx.monotonic_now) => {
                    let id = effects.api(ApiRequest::FetchSavedState {
                        channel_id: *channel_id,
                        message_id: *message_id,
                    });
                    self.states.begin_read(*message_id, id);
                }
                UserAction::LoadMoreInbox => self.load_more(effects),
                // "Remove mention": gone at once, the server told (`RecentMentionCommands.remove`).
                UserAction::RemoveRecentMention(message_id)
                    if self
                        .mentions
                        .iter()
                        .any(|message| message.id == *message_id) =>
                {
                    self.mentions.retain(|message| message.id != *message_id);
                    effects.api(ApiRequest::DeleteRecentMention {
                        message_id: *message_id,
                    });
                }
                _ => {}
            },
            CoreEvent::Api(result) => match result {
                ApiResult::Favorites { id, reply } => self.favorites.reply(*id, reply, effects),
                ApiResult::SavedMessages { id, items } => self.on_bookmarks(*id, items, ctx),
                ApiResult::SavedState {
                    id,
                    message_id,
                    saved,
                } => self.on_state(*message_id, *id, *saved, ctx, effects),
                ApiResult::RecentMentions(messages) => {
                    if self.loading_tab != Some(InboxTab::Mentions) {
                        return;
                    }
                    self.loading = None;
                    self.loading_tab = None;
                    self.mentions_loaded = true;
                    self.mentions_more = messages.len() >= usize::from(MENTIONS_PAGE_SIZE);
                    if std::mem::take(&mut self.loading_more) {
                        // A next page: after those known, without one twice.
                        for message in messages {
                            if !self.mentions.iter().any(|known| known.id == message.id) {
                                self.mentions.push(message.clone());
                            }
                        }
                    } else {
                        self.mentions.clone_from(messages);
                    }
                }
                ApiResult::Saved { message_id, saved } => {
                    if !self.states.finish_write(*message_id, *saved, ctx.monotonic_now) {
                        return;
                    }
                    if *saved {
                        // The gateway's `SAVED_MESSAGE_CREATE` usually came first.
                        if !self.is_listed(*message_id)
                            && let Some(message) = find_message(ctx, *message_id)
                        {
                            self.bookmarks
                                .insert(0, SavedMessage::from_message(message.clone()));
                        }
                    } else {
                        self.unlist(*message_id);
                    }
                }
                ApiResult::RecentMentionDeleted { message_id } => {
                    self.mentions.retain(|message| message.id != *message_id);
                }
                _ => {}
            },
            CoreEvent::Gateway(event) => match event {
                GatewayEvent::Ready(_) => self.on_ready(effects),
                GatewayEvent::Resumed => self.states.resumed(),
                GatewayEvent::SavedMessageCreate(entry) => {
                    let as_of = self.states.tick();
                    self.states.learn(entry.message_id, true, as_of, ctx.monotonic_now);
                    if !self.is_listed(entry.message_id) {
                        self.bookmarks.insert(0, (**entry).clone());
                    }
                }
                GatewayEvent::SavedMessageDelete { message_id } => {
                    self.on_unsaved(*message_id, ctx);
                }
                GatewayEvent::FavoriteItemCreate { item } if item.kind == "message" => {
                    if let Some(source) = item.source {
                        let as_of = self.states.tick();
                        self.states
                            .learn(source.message_id, true, as_of, ctx.monotonic_now);
                    }
                    self.favorites.put(item, true);
                }
                GatewayEvent::FavoriteItemUpdate { item } if item.kind == "message" => {
                    self.favorites.put(item, false);
                }
                GatewayEvent::FavoriteItemCreate { item }
                | GatewayEvent::FavoriteItemUpdate { item }
                    if self.favorites.archive_progress().is_some() =>
                {
                    self.favorites.put(item, false);
                }
                GatewayEvent::FavoriteItemDelete {
                    kind: Some(kind),
                    item_ids,
                    message_ids,
                    resync,
                } if kind == "message" => {
                    if *resync {
                        self.forget_bookmarks(effects);
                        self.favorites.resync(effects);
                        return;
                    }
                    for message_id in message_ids {
                        self.on_unsaved(*message_id, ctx);
                    }
                    self.favorites.remove(Target::Items(item_ids.clone()));
                }
                GatewayEvent::FavoriteItemDelete {
                    item_ids, resync, ..
                } if self.favorites.archive_progress().is_some() => {
                    if *resync {
                        self.favorites.leave_archive();
                    } else {
                        self.favorites.remove(Target::Items(item_ids.clone()));
                    }
                }
                GatewayEvent::MessageDelete { id, .. } => {
                    self.favorites.withdraw(Target::Messages(vec![*id]));
                }
                GatewayEvent::MessageDeleteBulk { ids, .. } => {
                    self.favorites.withdraw(Target::Messages(ids.clone()));
                }
                GatewayEvent::ChannelDelete(channel) => {
                    self.favorites.withdraw(Target::Channel(channel.id));
                }
                GatewayEvent::ThreadDelete { id, .. } => {
                    self.favorites.withdraw(Target::Channel(*id));
                }
                GatewayEvent::GuildDelete {
                    id,
                    unavailable: false,
                } => self.favorites.withdraw(Target::Guild(*id)),
                GatewayEvent::RecentMentionDelete { message_id } => {
                    self.mentions.retain(|message| message.id != *message_id);
                }
                _ => {}
            },
            CoreEvent::Timer(id) => self.favorites.archive_timer(*id, effects),
            CoreEvent::EffectFailed { id, error } => {
                self.favorites.fail(*id, error, effects);
                if self.loading == Some(*id) {
                    self.loading = None;
                    self.loading_tab = None;
                    self.loading_more = false;
                }
                if let Some(message_id) = self.states.reading(*id) {
                    tracing::warn!(%message_id, %error, "could not read whether a message is bookmarked");
                    if is_refused(error) {
                        self.on_state(message_id, *id, None, ctx, effects);
                    } else {
                        let wait = match error {
                            CoreError::RateLimited { retry_after } => *retry_after,
                            _ => Duration::ZERO,
                        };
                        self.states.put_off_read(message_id, wait, ctx.monotonic_now);
                    }
                    return;
                }
                match self.states.fail_write(*id) {
                    Some(true) if is_bookmark_limit(error) => {
                        self.refusal = Some(InboxRefusal::BookmarkLimit {
                            max: limits(ctx).max_bookmarks,
                        });
                    }
                    Some(true) => *toast = Some(BOOKMARK_NOT_ADDED.to_owned()),
                    Some(false) => *toast = Some(BOOKMARK_NOT_REMOVED.to_owned()),
                    None => {}
                }
            }
            _ => {}
        }
    }

    /// Whether this message shows as bookmarked: what is being written, else what is known of
    /// it, else whether the list has it.
    #[must_use]
    pub fn is_saved(&self, message_id: Snowflake) -> bool {
        self.states
            .shown(message_id)
            .unwrap_or_else(|| self.is_listed(message_id))
    }

    fn is_listed(&self, message_id: Snowflake) -> bool {
        self.bookmarks
            .iter()
            .any(|entry| entry.message_id == message_id)
    }

    fn unlist(&mut self, message_id: Snowflake) {
        self.bookmarks
            .retain(|entry| entry.message_id != message_id);
        self.favorites.remove(Target::Messages(vec![message_id]));
    }

    fn on_unsaved(&mut self, message_id: Snowflake, ctx: &ChatCtx<'_>) {
        let as_of = self.states.tick();
        self.states
            .learn(message_id, false, as_of, ctx.monotonic_now);
        self.unlist(message_id);
    }

    /// The answer to a read of one message's state; `None` when the server did not tell. The
    /// list is then all there is to go by.
    fn on_state(
        &mut self,
        message_id: Snowflake,
        id: EffectId,
        saved: Option<bool>,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        if !self.states.finish_read(message_id, id, saved, ctx.monotonic_now) {
            return;
        }
        if saved == Some(false) {
            self.unlist(message_id);
        } else if saved.is_none() && !self.bookmarks_loaded && self.loading.is_none() {
            self.fetch_newest(InboxTab::Bookmarks, effects);
        }
    }

    /// A page of bookmarks. The newest page replaces the list, except for what changed since
    /// it was asked for.
    fn on_bookmarks(&mut self, id: EffectId, items: &[SavedMessage], ctx: &ChatCtx<'_>) {
        let Some(page) = self.bookmarks_page.filter(|_| self.loading == Some(id)) else {
            tracing::debug!("dropping a bookmarks page nobody is waiting for");
            return;
        };
        self.bookmarks_page = None;
        self.loading = None;
        self.loading_tab = None;
        self.loading_more = false;
        self.bookmarks_loaded = true;
        self.bookmarks_more = items.len() >= usize::from(SAVED_MESSAGES_PAGE_SIZE);
        if page.before.is_none() {
            let states = &self.states;
            self.bookmarks
                .retain(|entry| states.changed_since(entry.message_id, page.as_of) == Some(true));
        }
        for entry in items {
            let id = entry.message_id;
            if self.states.changed_since(id, page.as_of) == Some(false) {
                continue;
            }
            // The answer to a write on its way will be newer than this page.
            if !self.states.is_writing(id) {
                self.states.learn(id, true, page.as_of, ctx.monotonic_now);
            }
            if !self.is_listed(id) {
                self.bookmarks.push(entry.clone());
            }
        }
    }

    /// A new session: bookmarks may have changed while there was none.
    fn on_ready(&mut self, effects: &mut Effects<'_>) {
        self.favorites = Default::default();
        self.forget_bookmarks(effects);
    }

    fn forget_bookmarks(&mut self, effects: &mut Effects<'_>) {
        self.states.reset();
        self.bookmarks.clear();
        self.bookmarks_loaded = false;
        self.bookmarks_more = false;
        if self.loading_tab == Some(InboxTab::Bookmarks) {
            self.loading = None;
            self.loading_tab = None;
            self.loading_more = false;
        }
        if self.open == Some(InboxTab::Bookmarks) {
            self.fetch_newest(InboxTab::Bookmarks, effects);
        }
    }

    fn open(&mut self, tab: InboxTab, effects: &mut Effects<'_>) {
        self.open = Some(tab);
        let loaded = match tab {
            InboxTab::Bookmarks => self.bookmarks_loaded,
            InboxTab::Mentions => self.mentions_loaded,
        };
        if loaded || self.loading_tab == Some(tab) {
            return;
        }
        self.fetch_newest(tab, effects);
    }

    fn fetch_newest(&mut self, tab: InboxTab, effects: &mut Effects<'_>) {
        let request = match tab {
            InboxTab::Bookmarks => self.bookmarks_request(None),
            InboxTab::Mentions => ApiRequest::FetchRecentMentions(MentionsQuery {
                limit: MENTIONS_PAGE_SIZE,
                before: None,
                roles: None,
                everyone: None,
                guilds: None,
            }),
        };
        self.loading = Some(effects.api(request));
        self.loading_tab = Some(tab);
        self.loading_more = false;
    }

    /// The next page of the open tab, once its list is loaded, while the last page was full
    /// and nothing is on its way (`loadMore` at 80 % of the scroll, #395): bookmarks before
    /// the last one's message (`cursor`), mentions before the last mention.
    fn load_more(&mut self, effects: &mut Effects<'_>) {
        let Some(tab) = self.open else {
            return;
        };
        if self.loading.is_some() {
            return;
        }
        let request = match tab {
            InboxTab::Bookmarks if self.bookmarks_loaded && self.bookmarks_more => {
                let Some(last) = self.bookmarks.last() else {
                    return;
                };
                let before = last.message_id;
                self.bookmarks_request(Some(before))
            }
            InboxTab::Mentions if self.mentions_loaded && self.mentions_more => {
                let Some(last) = self.mentions.last() else {
                    return;
                };
                ApiRequest::FetchRecentMentions(MentionsQuery {
                    limit: MENTIONS_PAGE_SIZE,
                    before: Some(last.id),
                    roles: None,
                    everyone: None,
                    guilds: None,
                })
            }
            _ => return,
        };
        self.loading = Some(effects.api(request));
        self.loading_tab = Some(tab);
        self.loading_more = true;
    }

    fn bookmarks_request(&mut self, before: Option<Snowflake>) -> ApiRequest {
        self.bookmarks_page = Some(BookmarksPage {
            before,
            as_of: self.states.tick(),
        });
        ApiRequest::FetchSavedMessages {
            limit: SAVED_MESSAGES_PAGE_SIZE,
            before,
        }
    }

    /// "Bookmark" / "Remove bookmark" (`requestToggleBookmark`), as the label shown says; not
    /// again while the last change of this message is on its way. At the limit a new bookmark
    /// is refused before asking; the server's `MAX_BOOKMARKS` is shown the same way.
    fn toggle(
        &mut self,
        channel_id: Snowflake,
        message_id: Snowflake,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        if self.states.is_writing(message_id) {
            return;
        }
        if self.is_saved(message_id) {
            self.refusal = None;
            let id = effects.api(ApiRequest::UnsaveMessage { message_id });
            self.states.begin_write(message_id, id, false);
            return;
        }
        let max = limits(ctx).max_bookmarks;
        if self.bookmarks.len() >= usize::try_from(max).unwrap_or(usize::MAX) {
            self.refusal = Some(InboxRefusal::BookmarkLimit { max });
            return;
        }
        let id = effects.api(ApiRequest::SaveMessage {
            channel_id,
            message_id,
        });
        self.states.begin_write(message_id, id, true);
    }
}

/// Whether the server refused the question itself, as one that does not know `with_saved` may,
/// and asking again would not help. A 404 can also mean a message it no longer shows; neither
/// says that the message is not bookmarked.
fn is_refused(error: &CoreError) -> bool {
    matches!(
        error,
        CoreError::Http {
            status: 400 | 404,
            ..
        }
    )
}

fn is_bookmark_limit(error: &CoreError) -> bool {
    matches!(error, CoreError::Http { code: Some(code), .. } if code == MAX_BOOKMARKS)
}

fn find_message<'a>(ctx: &'a ChatCtx<'_>, message_id: Snowflake) -> Option<&'a Message> {
    ctx.messages
        .by_channel
        .values()
        .find_map(|channel| channel.items.get(&message_id))
        .map(|record| &record.message)
}

/// The chat limits as the reducers see them: [`chat::limits`](super::limits) without the
/// whole store.
fn limits(ctx: &ChatCtx<'_>) -> ChatLimits {
    super::state::resolve_limits(
        ctx.session,
        ctx.guilds,
        ctx.channels,
        ctx.ui.selected_channel,
    )
}
