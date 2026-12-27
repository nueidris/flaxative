//! Forum and media channels (Text chat spec §18.2.1, §18.2.2, §18.4 "chat::forums").
//!
//! A forum's posts are threads whose parent is the forum. The active ones are the threads
//! the store knows ([`Threads`], filled by `THREAD_LIST_SYNC` once the guild is subscribed);
//! the archived ones come a page of 25 at a time from `GET /channels/{forum}/threads/search`
//! (`archived=true`, offset paging), or from `threads/archived/public` when the instance has
//! search switched off; a text search is the same endpoint with `name=` and
//! `sort_by=relevance`, 300 ms after the last keystroke (`feat/forum/state/ForumPosts.ts`).
//! An HTTP 202 means the search index is still being built: the request is repeated after
//! `retry_after` seconds, doubling each time, six times at most.
//!
//! Cards need the post's first message, the starter, whose id is the post's
//! (`MessageSendService.ts:756`): it comes with search results, with `MESSAGE_CREATE` in the
//! post, or from `POST /channels/{forum}/post-data` for the cards on screen (each post once,
//! at most 100 per call). Unread counts of posts the user is not in come from gateway op 28
//! (`ForumReadState.ts`): at most 40 posts per request, 4 requests per 5 s, and a count
//! applies only while the post's read marker is the one sent.
//!
//! The new-post composer keeps its title and tags here; its body is the composer draft of
//! the forum itself (`Composers::by_channel[forum]`), so the editor, attachments and drafts
//! work as in any channel. This stands in for the spec's draft key `forum-post:{forum}` (the
//! original's): a forum or media channel has no message composer of its own, so its id is
//! free to key the post draft, and no separate key space is needed. A post
//! without files is `ApiRequest::CreateForumPost`; with files it is an upload job
//! ([`UploadCommand::StartForumPost`](super::UploadCommand::StartForumPost)).
//!
//! Beyond the original (#780): an "Active / Archived / All" filter for archived posts
//! ([`ArchivedFilter`], in the "Sort & view" popout), remembered per forum in the local
//! settings ([`ForumFilters`]). "Active" (the default) shows the pinned and active posts and
//! loads no archived ones; "Archived" only the archived ones, page by page; "All" is the
//! original's list. A text search ignores it, as the original's search does.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use fluxer_proto::gateway::{ForumUnreadRequest, ForumUnreads, RequestForumUnreads};
use fluxer_proto::models::forum::{
    FORUM_UNREADS_MAX_THREADS, MAX_APPLIED_TAGS, POST_DATA_MAX_IDS, THREAD_SEARCH_LIMIT_MAX,
};
use fluxer_proto::models::{
    ArchivedThreads, Attachment, ChannelFlags, EditThreadRequest, ForumLayout, ForumPostCreated,
    ForumPostMessage, ForumSortOrder, ForumTag, ForumTagSetting, PostData, Reaction, SortOrder,
    StartForumPost, ThreadSearchQuery, ThreadSearchResponse, ThreadSearchResults, ThreadSortBy,
};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, Message, Permissions, ReactionEmoji, Snowflake,
};

use super::actions::Confirm;
use super::auth_tokens::{self, Held};
use super::composer::{ComposerEnv, Composers, Draft, PendingAttachment, attachment_payload};
use super::content::wire_with;
use super::port::{
    ArchivedBefore, ArchivedKind, ClipboardWrite, ForumAction, ForumPostUploadSpec, UploadEvent,
    UploadPath,
};
use super::reactions::{ReactionModel, emoji_ref, same_emoji};
use super::threads::{THREAD_NAME_MAX_LENGTH, Threads, is_archived};
use super::uploads::Uploads;
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::channels::Channels;
use crate::effect::{ApiRequest, Effect};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, GatewayState, UserAction};
use crate::guilds::Guilds;
use crate::ids::{EffectId, TimerId};
use crate::read_state::ReadStates;
use crate::selectors::members::display_name;

/// A text search is sent this long after the last keystroke (`FORUM_SEARCH_DEBOUNCE_MS`).
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);
/// The window of the op 28 rate limit (`FORUM_UNREADS_WINDOW_MS`).
pub const FORUM_UNREADS_WINDOW: Duration = Duration::from_secs(5);
/// Op 28 requests per [`FORUM_UNREADS_WINDOW`] (`FORUM_UNREADS_SENDS_PER_WINDOW`).
pub const FORUM_UNREADS_SENDS_PER_WINDOW: usize = 4;
/// A post asked about with op 28 may be asked again when no answer came within this
/// (`FORUM_UNREADS_REPLY_TIMEOUT_MS`).
pub const FORUM_UNREADS_REPLY_TIMEOUT: Duration = Duration::from_secs(15);
/// Tag pills on a card before "+N" (`MAX_CARD_TAGS`).
pub const MAX_CARD_TAGS: usize = 3;
/// A 202 is retried this many times before the list fails (`SEARCH_RETRY_MAX_ATTEMPTS`).
pub const SEARCH_RETRY_MAX_ATTEMPTS: u32 = 6;
/// The longest wait between two retries (`SEARCH_RETRY_MAX_DELAY_MS`).
const SEARCH_RETRY_MAX_DELAY: Duration = Duration::from_secs(60);
/// The post cooldown's step.
const COOLDOWN_TICK: Duration = Duration::from_secs(1);
/// `FEATURE_TEMPORARILY_DISABLED` with 403: the instance has thread search switched off.
const SEARCH_DISABLED_CODE: &str = "FEATURE_TEMPORARILY_DISABLED";
/// The forums whose archived-post filter is remembered (#780): the most recently chosen
/// ones; an older choice falls back to the default.
pub const FORUM_FILTERS_MAX: usize = 100;
/// Archived posts asked for in one page when thread search is switched off and the list falls
/// back to `threads/archived/public` (Text chat spec §18.2.1: `limit=25`, the search's page).
pub const FORUM_ARCHIVED_PAGE: u8 = 25;

/// Which posts a forum's list shows when nothing is searched (#780; not in the original,
/// which always shows them all).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ArchivedFilter {
    /// The pinned post and the active posts; archived posts are not loaded.
    #[default]
    Active,
    /// Only the archived posts, loaded page by page.
    Archived,
    /// The original's list: pinned, active, then "Older posts".
    All,
}

impl ArchivedFilter {
    /// The name the settings file keeps it by.
    #[must_use]
    pub fn stored(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
            Self::All => "all",
        }
    }

    /// The filter named `name` in the settings file; `None` for a name it does not know.
    #[must_use]
    pub fn from_stored(name: &str) -> Option<Self> {
        match name {
            "active" => Some(Self::Active),
            "archived" => Some(Self::Archived),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

/// The archived-post filter chosen per forum (#780), kept in the local settings: the most
/// recent choice first, only the forums not on the default ([`ArchivedFilter::Active`]),
/// one entry per forum and at most [`FORUM_FILTERS_MAX`]. A deleted forum's entry goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForumFilters(Vec<(Snowflake, ArchivedFilter)>);

impl ForumFilters {
    /// The filters of `entries`, most recent first, as the file lists them: a forum's later
    /// entries, default choices and those past [`FORUM_FILTERS_MAX`] are dropped.
    #[must_use]
    pub fn from_entries(entries: impl IntoIterator<Item = (Snowflake, ArchivedFilter)>) -> Self {
        let mut kept: Vec<(Snowflake, ArchivedFilter)> = Vec::new();
        let mut seen = HashSet::new();
        for (forum, filter) in entries {
            if !seen.insert(forum) {
                continue;
            }
            if filter != ArchivedFilter::Active {
                kept.push((forum, filter));
            }
            if kept.len() == FORUM_FILTERS_MAX {
                break;
            }
        }
        Self(kept)
    }

    /// The entries, most recent first.
    #[must_use]
    pub fn entries(&self) -> &[(Snowflake, ArchivedFilter)] {
        &self.0
    }

    /// The filter of `forum`.
    #[must_use]
    pub fn get(&self, forum: Snowflake) -> ArchivedFilter {
        self.0
            .iter()
            .find(|(id, _)| *id == forum)
            .map_or(ArchivedFilter::Active, |(_, filter)| *filter)
    }

    /// Chooses `filter` for `forum`: the default leaves the list, any other choice goes
    /// first.
    pub fn set(&mut self, forum: Snowflake, filter: ArchivedFilter) {
        self.remove(forum);
        if filter != ArchivedFilter::Active {
            self.0.insert(0, (forum, filter));
            self.0.truncate(FORUM_FILTERS_MAX);
        }
    }

    /// Forgets `forum` (deleted).
    pub fn remove(&mut self, forum: Snowflake) {
        self.0.retain(|(id, _)| *id != forum);
    }
}

/// Every forum or media channel the user has opened, and what their cards need.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Forums {
    pub by_forum: HashMap<Snowflake, ForumState>,
    /// The first message of each post asked about: `None` when it was deleted (or the
    /// server has none); absent while unknown.
    pub first_messages: HashMap<Snowflake, Option<Message>>,
    /// Unread counts of posts the user is not in, from `FORUM_UNREADS`.
    pub unreads: HashMap<Snowflake, PostUnread>,
    /// The instance answered a thread search with `FEATURE_TEMPORARILY_DISABLED`: the
    /// search box is a spacer and archived posts come from `threads/archived/public`.
    pub search_unavailable: bool,
    /// The new-post composer, when it is open.
    pub composer: Option<ForumComposer>,
    /// The archived-post filter of each forum (#780), from and for the local settings.
    pub filters: ForumFilters,
    /// The last toast ("Post link copied", "Couldn't create the post: …"); the next forum
    /// action clears it.
    pub toast: Option<String>,
    /// Whole seconds before the user may start another post, by forum (the forum's
    /// slowmode); forums without a cooldown are absent.
    pub cooldowns: HashMap<Snowflake, u32>,
    /// The forum's read marker when the user opened it: newer posts get the "New" badge.
    snapshots: HashMap<Snowflake, Snowflake>,
    /// Posts whose post data was asked for (or is known).
    requested: HashSet<Snowflake>,
    post_data: HashMap<EffectId, (Snowflake, Vec<Snowflake>)>,
    unread_requests: UnreadRequests,
    /// Card reaction clicks on their way, to undo when they fail.
    reactions: HashMap<EffectId, ReactionChange>,
    /// Post edits (pin, tags) on their way, for the failure toast.
    edits: HashSet<EffectId>,
    timers: HashMap<TimerId, ForumTimer>,
    cooldown_tick: Option<TimerId>,
    /// A gateway session is up (op 28 is sent only then).
    live: bool,
    /// Counts the forum post upload jobs, for their nonces.
    jobs: u64,
    /// Posts to open once this event is through (a post just created).
    follow_ups: Vec<Snowflake>,
}

/// One forum's view: what the user chose and what is loaded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForumState {
    /// The sort the user chose; `None` follows the forum's `default_sort_order`.
    pub sort: Option<ForumSortOrder>,
    /// The layout the user chose; `None` follows the forum's `default_forum_layout`.
    pub layout: Option<ForumLayout>,
    /// The tags of the filter row that are selected.
    pub tag_filter: BTreeSet<Snowflake>,
    /// The search box.
    pub query: String,
    /// The archived posts loaded so far ("Older posts").
    pub archived: PostList,
    /// The results of the search in `query`.
    pub search: PostList,
    /// `total_results` of the last search answer.
    pub search_total: u32,
    search_timer: Option<TimerId>,
}

/// A list of posts loaded page by page (`ForumListState`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PostList {
    pub ids: Vec<Snowflake>,
    pub has_more: bool,
    pub loading: bool,
    /// A page was received.
    pub loaded: bool,
    /// The search index is being built; the request is repeated.
    pub indexing: bool,
    pub failed: bool,
    request: Option<ListRequest>,
    /// 202s answered in a row.
    attempts: u32,
    /// Bumped by every reset and request: timers of older ones do nothing.
    generation: u64,
}

/// The request a [`PostList`] waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ListRequest {
    effect: EffectId,
    /// The search sent; `None` for the `threads/archived/public` fallback.
    query: Option<ThreadSearchQuery>,
    append: bool,
}

/// Which list of a forum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ListKind {
    Archived,
    Search,
}

/// A post's unread count as `FORUM_UNREADS` gave it, for the read marker it was asked with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PostUnread {
    pub count: u32,
    pub ack: Snowflake,
}

/// The op 28 queue (`ForumReadState`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct UnreadRequests {
    /// Posts to ask about, oldest first; one entry per post.
    queue: Vec<QueuedAck>,
    /// The read marker each post was last asked with.
    sent: HashMap<Snowflake, Snowflake>,
    /// Posts asked about and not answered yet, with their reply timeout.
    awaiting: HashMap<Snowflake, TimerId>,
    /// One timer per request sent in the last [`FORUM_UNREADS_WINDOW`].
    slots: Vec<TimerId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct QueuedAck {
    post: Snowflake,
    guild: Snowflake,
    forum: Snowflake,
    ack: Snowflake,
}

/// A card reaction click (the default reaction or a pill) on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ReactionChange {
    post: Snowflake,
    emoji: ReactionEmoji,
    add: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ForumTimer {
    /// The search box settled.
    Search(Snowflake),
    /// Ask a list again after a 202.
    Retry {
        forum: Snowflake,
        kind: ListKind,
        append: bool,
        generation: u64,
    },
    /// An op 28 request left the rate-limit window.
    UnreadSlot,
    /// No answer to these op 28 posts in time.
    UnreadTimeout(Vec<Snowflake>),
}

/// The new-post composer (`ForumPostComposer.tsx`). Its body is the forum's composer draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForumComposer {
    pub forum_id: Snowflake,
    /// At most [`THREAD_NAME_MAX_LENGTH`] UTF-16 code units.
    pub title: String,
    /// At most [`MAX_APPLIED_TAGS`], each a tag of the forum the user may apply.
    pub tags: Vec<Snowflake>,
    /// The preview is shown instead of the editor.
    pub preview: bool,
    pub error: Option<ForumComposerError>,
    pending: Option<PendingPost>,
}

/// The post on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PendingPost {
    Api(EffectId),
    Upload(String),
}

/// Why "Post" did not post, with the original's strings ([`text`](Self::text)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForumComposerError {
    /// `POST_TITLE_REQUIRED_DESCRIPTOR`.
    TitleRequired,
    /// `POST_TAG_REQUIRED_DESCRIPTOR` (the forum has `REQUIRE_TAG`).
    TagRequired,
    /// `POST_MEDIA_REQUIRED_DESCRIPTOR` (media channels).
    MediaRequired,
    /// `POST_FAVORITE_MEDIA_UNSUPPORTED_DESCRIPTOR`.
    SavedMedia,
    /// `SLOWMODE_COOLDOWN_DESCRIPTOR`: seconds left.
    Cooldown(u32),
    /// `POST_CREATE_FAILED_DESCRIPTOR`, with the server's message.
    Failed(String),
}

impl ForumComposerError {
    /// What the composer (or the toast) says.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Self::TitleRequired => "Give the post a title before you send.".to_owned(),
            Self::TagRequired => "Pick at least one tag for this post.".to_owned(),
            Self::MediaRequired => {
                "Attach an image or a video to post in a media channel.".to_owned()
            }
            Self::SavedMedia => {
                "Saved media cannot start a post. Upload the file instead.".to_owned()
            }
            Self::Cooldown(seconds) => format!(
                "You can start another thread in {seconds} {}.",
                if *seconds == 1 { "second" } else { "seconds" }
            ),
            Self::Failed(detail) => format!("Couldn't create the post: {detail}"),
        }
    }
}

/// What the forum reducer reads besides its own state.
pub(crate) struct ForumEnv<'a> {
    pub composer: &'a ComposerEnv<'a>,
    pub threads: &'a Threads,
}

impl<'a> ForumEnv<'a> {
    fn ctx(&self) -> &'a ChatCtx<'a> {
        self.composer.ctx
    }
}

impl Forums {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        env: &ForumEnv<'_>,
        composers: &mut Composers,
        uploads: &mut Uploads,
        confirm: &mut Option<Confirm>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx();
        match event {
            CoreEvent::Gateway(event) => self.on_gateway(event, env, effects),
            CoreEvent::GatewayState(state) if !matches!(state, GatewayState::Ready { .. }) => {
                self.live = false;
                self.unread_requests.queue.clear();
            }
            CoreEvent::Api(result) => self.on_result(result, env, composers, effects),
            CoreEvent::EffectFailed { id, error } => self.on_failed(*id, error, env, effects),
            CoreEvent::Timer(timer) => self.on_timer(*timer, env, effects),
            CoreEvent::Upload(event) => self.on_upload(event, env, effects),
            CoreEvent::User(UserAction::Forum(action)) => {
                self.toast = None;
                self.on_action(action, env, composers, uploads, confirm, effects);
            }
            CoreEvent::User(UserAction::ConfirmAuthToken) => {
                let asked = confirm.as_ref().and_then(Confirm::held).cloned();
                if let Some(asked @ Held::ForumPost { .. }) = asked {
                    *confirm = None;
                    let unchanged = self.composer.as_ref().is_some_and(|composer| {
                        held_post(composer, composers.by_channel.get(&composer.forum_id)) == asked
                    });
                    if unchanged {
                        self.submit(true, env, composers, uploads, confirm, effects);
                    }
                }
            }
            CoreEvent::User(UserAction::SelectChannel(id)) => self.on_select(*id, ctx),
            // [`Uploads`] put the draft back; the runtime reports nothing after a cancel, so
            // the composer stops waiting here.
            CoreEvent::User(UserAction::CancelUpload { nonce }) => {
                if let Some(composer) = self.composer.as_mut().filter(|composer| {
                    composer.pending.as_ref() == Some(&PendingPost::Upload(nonce.clone()))
                }) {
                    composer.pending = None;
                }
            }
            CoreEvent::User(UserAction::PickMeme { channel_id, .. }) => {
                if let Some(composer) = self
                    .composer
                    .as_mut()
                    .filter(|composer| composer.forum_id == *channel_id)
                {
                    composer.error = Some(ForumComposerError::SavedMedia);
                }
            }
            _ => {}
        }
        // The forum on screen loads its first archived page when it needs one.
        let selected = match event {
            CoreEvent::User(UserAction::SelectChannel(id)) => Some(*id),
            _ => ctx.ui.selected_channel,
        };
        if let Some(forum) = selected {
            self.ensure_first_page(forum, env, effects);
        }
    }

    /// The events this one leads to (opening a post just created).
    pub(crate) fn take_follow_ups(&mut self) -> Vec<CoreEvent> {
        self.follow_ups
            .drain(..)
            .map(|post| CoreEvent::User(UserAction::OpenThread(post)))
            .collect()
    }

    fn on_select(&mut self, id: Snowflake, ctx: &ChatCtx<'_>) {
        self.snapshots.retain(|forum, _| *forum == id);
        if forum_channel(ctx.channels, id).is_none() {
            return;
        }
        self.by_forum.entry(id).or_default();
        if let Some(ack) = ctx.read_state.last_read(id) {
            self.snapshots.entry(id).or_insert(ack);
        }
    }

    fn on_gateway(&mut self, event: &GatewayEvent, env: &ForumEnv<'_>, effects: &mut Effects<'_>) {
        let ctx = env.ctx();
        match event {
            GatewayEvent::Ready(_) => {
                self.live = true;
                self.on_ready();
            }
            GatewayEvent::Resumed => {
                self.live = true;
                self.drain_unreads(effects);
            }
            GatewayEvent::ForumUnreads(unreads) => self.on_forum_unreads(unreads, ctx.read_state),
            GatewayEvent::MessageCreate(message) => {
                if message.id == message.channel_id && is_post(env, ctx.channels, message.id) {
                    self.first_messages
                        .insert(message.id, Some(message.as_ref().clone()));
                    self.requested.insert(message.id);
                }
            }
            GatewayEvent::MessageUpdate(update) => {
                if update.id != update.channel_id {
                    return;
                }
                if let Some(Some(message)) = self.first_messages.get_mut(&update.id) {
                    if let Some(content) = &update.content {
                        message.content.clone_from(content);
                    }
                    if update.edited_timestamp.is_some() {
                        message
                            .edited_timestamp
                            .clone_from(&update.edited_timestamp);
                    }
                    if let Some(embeds) = &update.embeds {
                        message.embeds.clone_from(embeds);
                    }
                    if let Some(attachments) = &update.attachments {
                        message.attachments.clone_from(attachments);
                    }
                    if let Some(flags) = update.flags {
                        message.flags = flags;
                    }
                }
            }
            GatewayEvent::MessageDelete { id, channel_id, .. } => {
                if id == channel_id && self.first_messages.contains_key(id) {
                    self.first_messages.insert(*id, None);
                }
            }
            GatewayEvent::ReactionAdd(reaction) => self.on_reaction(
                reaction.channel_id,
                reaction.message_id,
                &reaction.emoji,
                true,
                reaction.user_id == ctx.me.id,
            ),
            GatewayEvent::ReactionAddMany(many) => {
                for entry in &many.reactions {
                    self.on_reaction(
                        many.channel_id,
                        many.message_id,
                        &entry.emoji,
                        true,
                        entry.user_id == ctx.me.id,
                    );
                }
            }
            GatewayEvent::ReactionRemove(reaction) => self.on_reaction(
                reaction.channel_id,
                reaction.message_id,
                &reaction.emoji,
                false,
                reaction.user_id == ctx.me.id,
            ),
            GatewayEvent::ReactionRemoveAll {
                channel_id,
                message_id,
                ..
            } => {
                if channel_id == message_id
                    && let Some(Some(message)) = self.first_messages.get_mut(message_id)
                {
                    message.reactions.clear();
                }
            }
            GatewayEvent::ReactionRemoveEmoji {
                channel_id,
                message_id,
                emoji,
                ..
            } => {
                if channel_id == message_id
                    && let Some(Some(message)) = self.first_messages.get_mut(message_id)
                {
                    message
                        .reactions
                        .retain(|reaction| !same_emoji(&reaction.emoji, emoji));
                }
            }
            GatewayEvent::ChannelDelete(channel) => {
                self.by_forum.remove(&channel.id);
                self.cooldowns.remove(&channel.id);
                self.filters.remove(channel.id);
                if self
                    .composer
                    .as_ref()
                    .is_some_and(|composer| composer.forum_id == channel.id)
                {
                    self.composer = None;
                }
            }
            _ => {}
        }
    }

    /// A new gateway session (`ForumPosts.handleGatewayReady`,
    /// `ForumReadState.handleGatewayReady`): the lists, searches and post data start over;
    /// the sort and layout chosen stay for the session.
    fn on_ready(&mut self) {
        for state in self.by_forum.values_mut() {
            *state = ForumState {
                sort: state.sort,
                layout: state.layout,
                ..ForumState::default()
            };
        }
        self.first_messages.clear();
        self.requested.clear();
        self.post_data.clear();
        self.unread_requests = UnreadRequests::default();
        self.search_unavailable = false;
        self.timers.clear();
    }

    fn on_result(
        &mut self,
        result: &ApiResult,
        env: &ForumEnv<'_>,
        composers: &mut Composers,
        effects: &mut Effects<'_>,
    ) {
        match result {
            ApiResult::ThreadSearch {
                channel_id,
                query,
                response,
            } => self.on_search(*channel_id, query, response, effects),
            ApiResult::ArchivedThreads {
                channel_id,
                kind: ArchivedKind::Public,
                page,
            } => self.on_archived_page(*channel_id, page),
            ApiResult::PostData { forum_id, data } => self.on_post_data(*forum_id, data),
            // A card's reaction went through: its undo is not needed any more (the oldest
            // request on the post, as the server answers in order).
            ApiResult::ReactionDone {
                channel_id,
                message_id,
            } if channel_id == message_id => {
                if let Some(id) = self
                    .reactions
                    .iter()
                    .filter(|(_, change)| change.post == *message_id)
                    .map(|(id, _)| *id)
                    .min()
                {
                    self.reactions.remove(&id);
                }
            }
            ApiResult::ForumPostCreated(created) => {
                let pending = self.composer.as_ref().is_some_and(|composer| {
                    matches!(composer.pending, Some(PendingPost::Api(_)))
                        && Some(composer.forum_id) == created.thread.parent_id
                });
                if pending {
                    self.on_created(created, env, Some(composers), effects);
                } else {
                    self.take_starter(created);
                }
            }
            _ => {}
        }
    }

    fn on_failed(
        &mut self,
        id: EffectId,
        error: &CoreError,
        env: &ForumEnv<'_>,
        effects: &mut Effects<'_>,
    ) {
        if let Some((_, ids)) = self.post_data.remove(&id) {
            for post in ids {
                if !self.first_messages.contains_key(&post) {
                    self.requested.remove(&post);
                }
            }
            return;
        }
        if let Some(change) = self.reactions.remove(&id) {
            self.on_reaction(change.post, change.post, &change.emoji, !change.add, true);
            return;
        }
        if self.edits.remove(&id) {
            self.toast = Some(format!("Couldn't update the post: {}", detail(error)));
            return;
        }
        if let Some(composer) = self
            .composer
            .as_mut()
            .filter(|composer| composer.pending == Some(PendingPost::Api(id)))
        {
            composer.pending = None;
            self.toast = Some(ForumComposerError::Failed(detail(error)).text());
            return;
        }
        let found = self.by_forum.iter().find_map(|(forum, state)| {
            [ListKind::Archived, ListKind::Search]
                .into_iter()
                .find(|kind| {
                    state
                        .list(*kind)
                        .request
                        .as_ref()
                        .is_some_and(|request| request.effect == id)
                })
                .map(|kind| (*forum, kind))
        });
        let Some((forum, kind)) = found else {
            return;
        };
        let disabled = matches!(
            error,
            CoreError::Http { status: 403, code: Some(code), .. } if code == SEARCH_DISABLED_CODE
        );
        let Some(state) = self.by_forum.get_mut(&forum) else {
            return;
        };
        let list = state.list_mut(kind);
        let append = list.request.take().is_some_and(|request| request.append);
        list.loading = false;
        if disabled {
            tracing::debug!(%forum, "thread search is switched off on this instance");
            self.disable_search();
            if kind == ListKind::Archived {
                self.fetch(forum, kind, append, env, effects);
            }
            return;
        }
        tracing::debug!(%forum, %error, "a forum list could not be loaded");
        list.indexing = false;
        list.failed = true;
    }

    fn on_timer(&mut self, timer: TimerId, env: &ForumEnv<'_>, effects: &mut Effects<'_>) {
        if self.cooldown_tick == Some(timer) {
            self.cooldown_tick = None;
            self.cooldowns.retain(|_, seconds| {
                *seconds = seconds.saturating_sub(1);
                *seconds > 0
            });
            if !self.cooldowns.is_empty() {
                self.cooldown_tick = Some(effects.schedule(COOLDOWN_TICK));
            }
            return;
        }
        let Some(fired) = self.timers.remove(&timer) else {
            return;
        };
        match fired {
            ForumTimer::Search(forum) => {
                let Some(state) = self.by_forum.get_mut(&forum) else {
                    return;
                };
                if state.search_timer != Some(timer) {
                    return;
                }
                state.search_timer = None;
                self.fetch(forum, ListKind::Search, false, env, effects);
            }
            ForumTimer::Retry {
                forum,
                kind,
                append,
                generation,
            } => {
                if self
                    .by_forum
                    .get(&forum)
                    .is_some_and(|state| state.list(kind).generation == generation)
                {
                    self.fetch(forum, kind, append, env, effects);
                }
            }
            ForumTimer::UnreadSlot => {
                self.unread_requests.slots.retain(|slot| *slot != timer);
                self.drain_unreads(effects);
            }
            ForumTimer::UnreadTimeout(posts) => {
                let requests = &mut self.unread_requests;
                for post in posts {
                    if requests.awaiting.get(&post) == Some(&timer) {
                        requests.awaiting.remove(&post);
                        requests.sent.remove(&post);
                    }
                }
            }
        }
    }

    /// The upload job of a post with files ended. [`Uploads`] put the draft back already
    /// when it failed.
    fn on_upload(&mut self, event: &UploadEvent, env: &ForumEnv<'_>, effects: &mut Effects<'_>) {
        let nonce = match event {
            UploadEvent::ForumPostDone { nonce, .. } | UploadEvent::Failed { nonce, .. } => nonce,
            _ => return,
        };
        let ours = self.composer.as_ref().is_some_and(|composer| {
            composer.pending.as_ref() == Some(&PendingPost::Upload(nonce.clone()))
        });
        match event {
            UploadEvent::ForumPostDone { created, .. } if ours => {
                self.on_created(created, env, None, effects);
            }
            UploadEvent::ForumPostDone { created, .. } => self.take_starter(created),
            UploadEvent::Failed { error, .. } if ours => {
                if let Some(composer) = &mut self.composer {
                    composer.pending = None;
                }
                self.toast = Some(ForumComposerError::Failed(detail(error)).text());
            }
            _ => {}
        }
    }

    fn take_starter(&mut self, created: &ForumPostCreated) {
        if let Some(message) = &created.message {
            self.first_messages
                .insert(created.thread.id, Some(message.clone()));
            self.requested.insert(created.thread.id);
        }
    }

    /// The post exists: the composer closes, its draft goes, the forum's slowmode starts,
    /// and the post opens (`ForumPostComposer.handleSubmit`).
    fn on_created(
        &mut self,
        created: &ForumPostCreated,
        env: &ForumEnv<'_>,
        composers: Option<&mut Composers>,
        effects: &mut Effects<'_>,
    ) {
        let post = created.thread.id;
        self.take_starter(created);
        let Some(composer) = self.composer.take() else {
            return;
        };
        let forum = composer.forum_id;
        if let Some(composers) = composers
            && composers.by_channel.remove(&forum).is_some()
        {
            composers.schedule_save(effects);
        }
        let ctx = env.ctx();
        if let Some(channel) = ctx.channels.by_id.get(&forum) {
            let seconds = channel.rate_limit_per_user.unwrap_or(0);
            let bypass = ctx
                .guilds
                .permissions_in(ctx.me.id, channel)
                .contains(Permissions::BYPASS_SLOWMODE);
            if seconds > 0 && !bypass {
                self.cooldowns.insert(forum, seconds);
                if self.cooldown_tick.is_none() {
                    self.cooldown_tick = Some(effects.schedule(COOLDOWN_TICK));
                }
            }
        }
        self.follow_ups.push(post);
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one arm per forum action, each short"
    )]
    fn on_action(
        &mut self,
        action: &ForumAction,
        env: &ForumEnv<'_>,
        composers: &mut Composers,
        uploads: &mut Uploads,
        confirm: &mut Option<Confirm>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx();
        let selected = ctx
            .ui
            .selected_channel
            .and_then(|id| forum_channel(ctx.channels, id));
        match action {
            ForumAction::SetSort(sort) => {
                let Some(channel) = selected else { return };
                let state = self.by_forum.entry(channel.id).or_default();
                if state.sort_order(channel) == *sort {
                    return;
                }
                state.sort = Some(*sort);
                state.reset(ListKind::Archived);
            }
            ForumAction::SetArchivedFilter(filter) => {
                let Some(channel) = selected else { return };
                self.filters.set(channel.id, *filter);
            }
            ForumAction::SetLayout(layout) => {
                let Some(channel) = selected else { return };
                if channel.r#type == ChannelType::GuildMedia {
                    return;
                }
                self.by_forum.entry(channel.id).or_default().layout = Some(*layout);
            }
            ForumAction::ToggleTag(tag) => {
                let Some(channel) = selected else { return };
                let state = self.by_forum.entry(channel.id).or_default();
                if !state.tag_filter.remove(tag) {
                    state.tag_filter.insert(*tag);
                }
                self.tags_changed(channel.id, env, effects);
            }
            ForumAction::ClearTags => {
                let Some(channel) = selected else { return };
                let state = self.by_forum.entry(channel.id).or_default();
                if state.tag_filter.is_empty() {
                    return;
                }
                state.tag_filter.clear();
                self.tags_changed(channel.id, env, effects);
            }
            ForumAction::Search(text) => {
                let Some(channel) = selected else { return };
                self.set_query(channel.id, text, effects);
            }
            ForumAction::ClearSearch => {
                let Some(channel) = selected else { return };
                self.set_query(channel.id, "", effects);
            }
            ForumAction::LoadOlder => {
                let Some(channel) = selected else { return };
                let filter = self.filters.get(channel.id);
                let state = self.by_forum.entry(channel.id).or_default();
                let kind = state.kind();
                // "Active" shows no archived posts, so it has no older ones to load.
                if kind == ListKind::Archived && filter == ArchivedFilter::Active {
                    return;
                }
                let append = state.list(kind).loaded;
                self.fetch(channel.id, kind, append, env, effects);
            }
            ForumAction::Retry => {
                let Some(channel) = selected else { return };
                let state = self.by_forum.entry(channel.id).or_default();
                let kind = state.kind();
                let list = state.list_mut(kind);
                list.attempts = 0;
                list.failed = false;
                let append = list.loaded && !list.ids.is_empty();
                self.fetch(channel.id, kind, append, env, effects);
            }
            ForumAction::OpenComposer { title } => {
                let Some(channel) = selected else { return };
                if !can_post(ctx.guilds, ctx.me.id, env.threads, channel) {
                    return;
                }
                let title = title.as_deref().unwrap_or_default().trim();
                self.composer = Some(ForumComposer {
                    forum_id: channel.id,
                    title: cut_utf16(title, THREAD_NAME_MAX_LENGTH).to_owned(),
                    tags: Vec::new(),
                    preview: false,
                    error: None,
                    pending: None,
                });
            }
            ForumAction::CloseComposer => {
                if self
                    .composer
                    .as_ref()
                    .is_some_and(|composer| composer.pending.is_none())
                {
                    self.composer = None;
                }
            }
            ForumAction::ComposerTitle(title) => {
                if let Some(composer) = &mut self.composer {
                    composer.title = cut_utf16(title, THREAD_NAME_MAX_LENGTH).to_owned();
                    composer.error = None;
                }
            }
            ForumAction::ComposerTags(tags) => {
                let Some(composer) = &mut self.composer else {
                    return;
                };
                let Some(channel) = ctx.channels.by_id.get(&composer.forum_id) else {
                    return;
                };
                let moderator = is_moderator(ctx.guilds, ctx.me.id, channel);
                let mut chosen: Vec<Snowflake> = Vec::new();
                for tag in tags {
                    let usable = channel
                        .available_tags
                        .iter()
                        .any(|known| known.id == *tag && (!known.moderated || moderator));
                    if usable && !chosen.contains(tag) && chosen.len() < MAX_APPLIED_TAGS {
                        chosen.push(*tag);
                    }
                }
                composer.tags = chosen;
                composer.error = None;
            }
            ForumAction::ComposerPreview(preview) => {
                if let Some(composer) = &mut self.composer {
                    composer.preview = *preview;
                }
            }
            ForumAction::SubmitPost => {
                self.submit(false, env, composers, uploads, confirm, effects);
            }
            ForumAction::ToggleDefaultReaction(post) => {
                self.toggle_reaction(*post, None, env, effects);
            }
            ForumAction::ToggleReaction { post, emoji } => {
                self.toggle_reaction(*post, Some(emoji), env, effects);
            }
            ForumAction::FollowPost(post, follow) => follow_post(*post, *follow, env, effects),
            ForumAction::PinPost(post, pin) => self.pin(*post, *pin, env, effects),
            ForumAction::EditPostTags { post_id, tags } => {
                self.edit_tags(*post_id, tags, env, effects);
            }
            ForumAction::CopyPostLink(post) => {
                let Some(thread) = env
                    .threads
                    .by_id
                    .get(post)
                    .filter(|thread| parent_of(ctx.channels, thread).is_some())
                else {
                    return;
                };
                let base = ctx
                    .session
                    .endpoints
                    .as_ref()
                    .map_or(ctx.session.instance.as_str(), |endpoints| {
                        endpoints.webapp.as_str()
                    })
                    .trim_end_matches('/');
                let guild = thread
                    .guild_id
                    .map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
                effects.push(Effect::Clipboard(ClipboardWrite::Text(format!(
                    "{base}/channels/{guild}/{post}"
                ))));
                self.toast = Some("Post link copied".to_owned());
            }
            ForumAction::Visible { forum_id, post_ids } => {
                self.request_post_data(*forum_id, post_ids, env, effects);
                self.request_unreads(*forum_id, post_ids, env, effects);
            }
        }
    }

    fn tags_changed(&mut self, forum: Snowflake, env: &ForumEnv<'_>, effects: &mut Effects<'_>) {
        let Some(state) = self.by_forum.get_mut(&forum) else {
            return;
        };
        state.reset(ListKind::Archived);
        if state.searching() {
            if let Some(timer) = state.search_timer.take() {
                self.timers.remove(&timer);
            }
            self.fetch(forum, ListKind::Search, false, env, effects);
        }
    }

    fn set_query(&mut self, forum: Snowflake, text: &str, effects: &mut Effects<'_>) {
        if self.search_unavailable {
            return;
        }
        let state = self.by_forum.entry(forum).or_default();
        state.query = text.to_owned();
        if let Some(timer) = state.search_timer.take() {
            self.timers.remove(&timer);
        }
        state.reset(ListKind::Search);
        state.search_total = 0;
        if text.trim().is_empty() {
            return;
        }
        let timer = effects.schedule(SEARCH_DEBOUNCE);
        state.search_timer = Some(timer);
        self.timers.insert(timer, ForumTimer::Search(forum));
    }

    /// `ForumPosts.disableSearch`: searches stop, the search box empties.
    fn disable_search(&mut self) {
        self.search_unavailable = true;
        for state in self.by_forum.values_mut() {
            if let Some(timer) = state.search_timer.take() {
                self.timers.remove(&timer);
            }
            state.reset(ListKind::Search);
            state.query.clear();
            state.search_total = 0;
        }
    }

    /// `ForumPosts.fetchList`: the first page (or, with `append`, the next) of a list.
    fn fetch(
        &mut self,
        forum: Snowflake,
        kind: ListKind,
        append: bool,
        env: &ForumEnv<'_>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx();
        let Some(channel) = forum_channel(ctx.channels, forum) else {
            return;
        };
        if !can_request(ctx.guilds, ctx.me.id, env.threads, channel) {
            return;
        }
        let unavailable = self.search_unavailable;
        let state = self.by_forum.entry(forum).or_default();
        let current = state.list(kind);
        if append && (current.loading || !current.has_more) {
            return;
        }
        let query_text = state.query.trim().to_owned();
        if kind == ListKind::Search && query_text.is_empty() {
            return;
        }
        let sort = state.sort_order(channel);
        let tags: Vec<Snowflake> = state.tag_filter.iter().copied().collect();
        let list = state.list_mut(kind);
        if !append {
            *list = PostList {
                generation: list.generation,
                attempts: list.attempts,
                ..PostList::default()
            };
        }
        list.generation += 1;
        list.loading = true;
        list.failed = false;
        list.indexing = false;

        if kind == ListKind::Archived && unavailable {
            let before = if append {
                list.ids
                    .last()
                    .and_then(|last| env.threads.by_id.get(last))
                    .and_then(|post| post.thread_metadata.as_ref())
                    .and_then(|metadata| metadata.archive_timestamp)
                    .map(ArchivedBefore::Archived)
            } else {
                None
            };
            let effect = effects.api(ApiRequest::ArchivedThreads {
                channel_id: forum,
                kind: ArchivedKind::Public,
                before,
                limit: FORUM_ARCHIVED_PAGE,
            });
            list.request = Some(ListRequest {
                effect,
                query: None,
                append,
            });
            return;
        }
        let sort_by = match (kind, sort) {
            (ListKind::Search, _) => ThreadSortBy::Relevance,
            (ListKind::Archived, ForumSortOrder::CreationTime) => ThreadSortBy::CreationTime,
            (ListKind::Archived, _) => ThreadSortBy::LastMessageTime,
        };
        let query = ThreadSearchQuery {
            name: (kind == ListKind::Search).then_some(query_text),
            tags,
            tag_setting: tag_setting(channel),
            archived: (kind == ListKind::Archived).then_some(true),
            sort_by,
            sort_order: SortOrder::Desc,
            limit: THREAD_SEARCH_LIMIT_MAX,
            offset: if append {
                u32::try_from(list.ids.len()).unwrap_or(u32::MAX)
            } else {
                0
            },
        };
        let effect = effects.api(ApiRequest::SearchThreads {
            channel_id: forum,
            query: query.clone(),
        });
        list.request = Some(ListRequest {
            effect,
            query: Some(query),
            append,
        });
    }

    fn on_search(
        &mut self,
        forum: Snowflake,
        query: &ThreadSearchQuery,
        response: &ThreadSearchResponse,
        effects: &mut Effects<'_>,
    ) {
        let Some(state) = self.by_forum.get_mut(&forum) else {
            return;
        };
        let Some(kind) = [ListKind::Archived, ListKind::Search]
            .into_iter()
            .find(|kind| {
                state
                    .list(*kind)
                    .request
                    .as_ref()
                    .is_some_and(|request| request.query.as_ref() == Some(query))
            })
        else {
            return;
        };
        let list = state.list_mut(kind);
        let append = list.request.take().is_some_and(|request| request.append);
        list.loading = false;
        match response {
            ThreadSearchResponse::NotReady { retry_after_s } => {
                if list.attempts >= SEARCH_RETRY_MAX_ATTEMPTS {
                    list.attempts = 0;
                    list.indexing = false;
                    list.failed = true;
                    return;
                }
                let delay = retry_delay(*retry_after_s, list.attempts);
                list.attempts += 1;
                list.indexing = true;
                let timer = effects.schedule(delay);
                self.timers.insert(
                    timer,
                    ForumTimer::Retry {
                        forum,
                        kind,
                        append,
                        generation: list.generation,
                    },
                );
            }
            ThreadSearchResponse::Results(results) => {
                list.attempts = 0;
                list.indexing = false;
                list.loaded = true;
                list.has_more = results.has_more;
                merge(&mut list.ids, posts_of(forum, &results.threads), append);
                if kind == ListKind::Search {
                    state.search_total = results.total_results;
                }
                self.take_first_messages(results);
            }
        }
    }

    fn on_archived_page(&mut self, forum: Snowflake, page: &ArchivedThreads) {
        let Some(state) = self.by_forum.get_mut(&forum) else {
            return;
        };
        let list = &mut state.archived;
        let Some(request) = list.request.take_if(|request| request.query.is_none()) else {
            return;
        };
        list.loading = false;
        list.loaded = true;
        list.has_more = page.has_more;
        merge(
            &mut list.ids,
            posts_of(forum, &page.threads),
            request.append,
        );
    }

    fn take_first_messages(&mut self, results: &ThreadSearchResults) {
        for message in &results.first_messages {
            self.first_messages
                .insert(message.channel_id, Some(message.clone()));
            self.requested.insert(message.channel_id);
        }
    }

    /// The first archived page of the forum on screen, when nothing else fills it
    /// (`ForumPostList`'s `needsFirstPage`).
    fn ensure_first_page(
        &mut self,
        forum: Snowflake,
        env: &ForumEnv<'_>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx();
        let Some(channel) = forum_channel(ctx.channels, forum) else {
            return;
        };
        if !can_request(ctx.guilds, ctx.me.id, env.threads, channel) {
            return;
        }
        let filter = self.filters.get(forum);
        let state = self.by_forum.entry(forum).or_default();
        let list = &state.archived;
        if state.searching() || list.loaded || list.loading || list.indexing || list.failed {
            return;
        }
        let wanted = match filter {
            // #780: "Active" never loads archived posts.
            ArchivedFilter::Active => false,
            ArchivedFilter::Archived => true,
            ArchivedFilter::All => {
                build_list(channel, state, env.threads).current().len()
                    < usize::from(THREAD_SEARCH_LIMIT_MAX)
            }
        };
        if wanted {
            self.fetch(forum, ListKind::Archived, false, env, effects);
        }
    }

    fn request_post_data(
        &mut self,
        forum: Snowflake,
        posts: &[Snowflake],
        env: &ForumEnv<'_>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx();
        let Some(channel) = forum_channel(ctx.channels, forum) else {
            return;
        };
        if !can_request(ctx.guilds, ctx.me.id, env.threads, channel) {
            return;
        }
        let mut wanted = Vec::new();
        for post in posts {
            if self.requested.contains(post) || self.first_messages.contains_key(post) {
                continue;
            }
            self.requested.insert(*post);
            wanted.push(*post);
        }
        for chunk in wanted.chunks(POST_DATA_MAX_IDS) {
            let effect = effects.api(ApiRequest::PostData {
                forum_id: forum,
                ids: chunk.to_vec(),
            });
            self.post_data.insert(effect, (forum, chunk.to_vec()));
        }
    }

    /// Post data arrived: every post of its request gets its first message, or `None`.
    fn on_post_data(&mut self, forum: Snowflake, data: &PostData) {
        let batch = self
            .post_data
            .iter()
            .filter(|(_, (of, ids))| {
                *of == forum
                    && (data.threads.is_empty() || data.threads.keys().any(|id| ids.contains(id)))
            })
            .min_by_key(|(effect, _)| effect.0)
            .map(|(effect, _)| *effect);
        let asked = batch
            .and_then(|effect| self.post_data.remove(&effect))
            .map(|(_, ids)| ids)
            .unwrap_or_default();
        for (post, entry) in &data.threads {
            self.requested.insert(*post);
            self.first_messages
                .insert(*post, entry.first_message.clone());
        }
        for post in asked {
            self.first_messages.entry(post).or_insert(None);
        }
    }

    /// `ForumReadState.requestPostUnreads`: the posts the user is not in, that have a read
    /// marker not asked about yet.
    fn request_unreads(
        &mut self,
        forum: Snowflake,
        posts: &[Snowflake],
        env: &ForumEnv<'_>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx();
        let Some(channel) = forum_channel(ctx.channels, forum) else {
            return;
        };
        let Some(guild) = channel.guild_id else {
            return;
        };
        if !self.live || !can_request(ctx.guilds, ctx.me.id, env.threads, channel) {
            return;
        }
        let requests = &mut self.unread_requests;
        for post in posts {
            if env
                .threads
                .by_id
                .get(post)
                .is_none_or(|thread| thread.member.is_some())
            {
                continue;
            }
            let Some(ack) = ctx.read_state.last_read(*post) else {
                continue;
            };
            if requests.sent.get(post) == Some(&ack) {
                continue;
            }
            let entry = QueuedAck {
                post: *post,
                guild,
                forum,
                ack,
            };
            match requests
                .queue
                .iter_mut()
                .find(|queued| queued.post == *post)
            {
                Some(queued) => *queued = entry,
                None => requests.queue.push(entry),
            }
        }
        self.drain_unreads(effects);
    }

    /// Sends what the rate limit allows, 40 posts of one forum per request.
    fn drain_unreads(&mut self, effects: &mut Effects<'_>) {
        let requests = &mut self.unread_requests;
        while let Some(head) = requests.queue.first().copied() {
            if !self.live {
                requests.queue.clear();
                return;
            }
            if requests.slots.len() >= FORUM_UNREADS_SENDS_PER_WINDOW {
                return;
            }
            let mut batch = Vec::new();
            requests.queue.retain(|entry| {
                if batch.len() < FORUM_UNREADS_MAX_THREADS
                    && entry.guild == head.guild
                    && entry.forum == head.forum
                {
                    batch.push(*entry);
                    false
                } else {
                    true
                }
            });
            let slot = effects.schedule(FORUM_UNREADS_WINDOW);
            requests.slots.push(slot);
            self.timers.insert(slot, ForumTimer::UnreadSlot);
            let timeout = effects.schedule(FORUM_UNREADS_REPLY_TIMEOUT);
            self.timers.insert(
                timeout,
                ForumTimer::UnreadTimeout(batch.iter().map(|entry| entry.post).collect()),
            );
            for entry in &batch {
                requests.sent.insert(entry.post, entry.ack);
                requests.awaiting.insert(entry.post, timeout);
            }
            let request = RequestForumUnreads {
                guild_id: head.guild,
                channel_id: head.forum,
                threads: batch
                    .iter()
                    .map(|entry| ForumUnreadRequest {
                        thread_id: entry.post,
                        ack_message_id: Some(entry.ack),
                    })
                    .collect(),
            };
            effects.push(Effect::SendGateway(request.into_envelope()));
        }
    }

    /// `ForumReadState.handleForumUnreads`: a count applies to the read marker it was asked
    /// with, while it is still the post's.
    fn on_forum_unreads(&mut self, unreads: &ForumUnreads, read_state: &ReadStates) {
        for entry in &unreads.threads {
            let post = entry.thread_id;
            self.unread_requests.awaiting.remove(&post);
            let sent = self.unread_requests.sent.get(&post).copied();
            let count = entry.count.unwrap_or(0);
            match sent {
                Some(ack)
                    if !entry.missing && count > 0 && read_state.last_read(post) == Some(ack) =>
                {
                    self.unreads.insert(post, PostUnread { count, ack });
                }
                _ => {
                    self.unreads.remove(&post);
                }
            }
        }
    }

    /// A reaction change on a post's first message (`ForumPosts.handleReaction`). The
    /// user's own change that is already shown (the optimistic one) changes nothing.
    fn on_reaction(
        &mut self,
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: &ReactionEmoji,
        add: bool,
        me: bool,
    ) {
        if channel_id != message_id {
            return;
        }
        if let Some(Some(message)) = self.first_messages.get_mut(&message_id) {
            apply_reaction(&mut message.reactions, emoji, add, me);
        }
    }

    /// A reaction of a card on the post's first message: the forum's default reaction
    /// (`emoji` `None`) or one of the card's reaction pills (#620). Shown at once and undone
    /// when the request fails.
    fn toggle_reaction(
        &mut self,
        post: Snowflake,
        emoji: Option<&ReactionEmoji>,
        env: &ForumEnv<'_>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx();
        let Some(thread) = env.threads.by_id.get(&post) else {
            return;
        };
        let Some(forum) = parent_of(ctx.channels, thread) else {
            return;
        };
        let Some(emoji) = emoji.cloned().or_else(|| default_emoji(ctx.guilds, forum)) else {
            return;
        };
        let Some(Some(message)) = self.first_messages.get(&post) else {
            return;
        };
        let (_, me, enabled) =
            reaction_state(ctx.guilds, ctx.me.id, forum, thread, message, &emoji);
        if !enabled {
            return;
        }
        let request = if me {
            ApiRequest::RemoveOwnReaction {
                channel_id: post,
                message_id: post,
                emoji: emoji.clone(),
            }
        } else {
            ApiRequest::AddReaction {
                channel_id: post,
                message_id: post,
                emoji: emoji.clone(),
            }
        };
        let effect = effects.api(request);
        self.on_reaction(post, post, &emoji, !me, true);
        self.reactions.insert(
            effect,
            ReactionChange {
                post,
                emoji,
                add: !me,
            },
        );
    }

    /// "Pin post" / "Unpin post": moderators, an active post, one pinned post per forum
    /// (the server refuses a second, `ThreadModifyService.ts:145-148`).
    fn pin(&mut self, post: Snowflake, pin: bool, env: &ForumEnv<'_>, effects: &mut Effects<'_>) {
        let ctx = env.ctx();
        let Some(thread) = env.threads.by_id.get(&post) else {
            return;
        };
        let Some(forum) = parent_of(ctx.channels, thread) else {
            return;
        };
        if !is_moderator(ctx.guilds, ctx.me.id, forum) || is_archived(thread) {
            return;
        }
        let flags = thread.channel_flags();
        let next = if pin {
            let other_pinned = env
                .threads
                .by_parent
                .get(&forum.id)
                .into_iter()
                .flatten()
                .filter(|id| **id != post)
                .filter_map(|id| env.threads.by_id.get(id))
                .any(|other| is_pinned(other) && !is_archived(other));
            if other_pinned {
                tracing::debug!(%post, "the forum has a pinned post already");
                return;
            }
            flags | ChannelFlags::PINNED
        } else {
            flags - ChannelFlags::PINNED
        };
        if next == flags {
            return;
        }
        let effect = effects.api(ApiRequest::EditThread {
            thread_id: post,
            request: EditThreadRequest {
                flags: Some(next.bits()),
                ..EditThreadRequest::default()
            },
        });
        self.edits.insert(effect);
    }

    /// "Edit tags" (`canEditPostTags`): the post's owner or a moderator, at most five tags,
    /// moderated tags (added or removed) only by moderators.
    fn edit_tags(
        &mut self,
        post: Snowflake,
        tags: &[Snowflake],
        env: &ForumEnv<'_>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx();
        let Some(thread) = env.threads.by_id.get(&post) else {
            return;
        };
        let Some(forum) = parent_of(ctx.channels, thread) else {
            return;
        };
        if tags.len() > MAX_APPLIED_TAGS || is_archived(thread) {
            return;
        }
        let moderator = is_moderator(ctx.guilds, ctx.me.id, forum);
        let owner = thread.owner_id == Some(ctx.me.id);
        let locked = thread
            .thread_metadata
            .as_ref()
            .is_some_and(|metadata| metadata.locked);
        if !(moderator || owner) || (locked && !moderator) {
            return;
        }
        let moderated = |id: &Snowflake| {
            forum
                .available_tags
                .iter()
                .any(|tag| tag.id == *id && tag.moderated)
        };
        let touches_moderated = tags
            .iter()
            .filter(|tag| !thread.applied_tags.contains(tag))
            .chain(thread.applied_tags.iter().filter(|tag| !tags.contains(tag)))
            .any(moderated);
        if touches_moderated && !moderator {
            return;
        }
        let effect = effects.api(ApiRequest::EditThread {
            thread_id: post,
            request: EditThreadRequest {
                applied_tags: Some(tags.to_vec()),
                ..EditThreadRequest::default()
            },
        });
        self.edits.insert(effect);
    }

    /// "Post": the checks of `ForumPostComposer.handleSubmit`, then the post as JSON or, with
    /// files, as an upload job that takes the draft. `token_accepted`: the user agreed to
    /// send this very post despite its token.
    #[allow(
        clippy::too_many_lines,
        reason = "the post's checks in the original's order"
    )]
    fn submit(
        &mut self,
        token_accepted: bool,
        env: &ForumEnv<'_>,
        composers: &mut Composers,
        uploads: &mut Uploads,
        confirm: &mut Option<Confirm>,
        effects: &mut Effects<'_>,
    ) {
        let ctx = env.ctx();
        let Some(composer) = &mut self.composer else {
            return;
        };
        if composer.pending.is_some() {
            return;
        }
        let forum = composer.forum_id;
        let Some(channel) = forum_channel(ctx.channels, forum) else {
            return;
        };
        if !can_post(ctx.guilds, ctx.me.id, env.threads, channel) {
            return;
        }
        let draft = composers.by_channel.get(&forum);
        let attachments: &[PendingAttachment] =
            draft.map_or(&[], |draft| draft.attachments.as_slice());
        let name = composer.title.trim().to_owned();
        let media = channel.r#type == ChannelType::GuildMedia;
        let error = if name.is_empty() {
            Some(ForumComposerError::TitleRequired)
        } else if requires_tag(channel) && composer.tags.is_empty() {
            Some(ForumComposerError::TagRequired)
        } else if media && !attachments.iter().any(is_visual) {
            Some(ForumComposerError::MediaRequired)
        } else {
            self.cooldowns
                .get(&forum)
                .copied()
                .filter(|seconds| *seconds > 0)
                .map(ForumComposerError::Cooldown)
        };
        if let Some(error) = error {
            composer.error = Some(error);
            return;
        }
        let content = draft
            .map(|draft| wire_with(draft, &env.composer.rules(forum)).content)
            .unwrap_or_default();
        if content.trim().is_empty() && attachments.is_empty() {
            tracing::debug!(%forum, "not starting a post without content");
            return;
        }
        composer.error = None;
        if !token_accepted {
            let text = auth_tokens::outgoing_text(&content, attachments);
            let text = format!("{name}\n{text}");
            let held = || held_post(composer, draft);
            if let Some(warning) = auth_tokens::warning(ctx.channels, &[forum], &text, held) {
                *confirm = Some(warning);
                return;
            }
        }
        let mut request = StartForumPost {
            name,
            auto_archive_duration: channel.default_auto_archive_duration,
            rate_limit_per_user: None,
            applied_tags: composer.tags.clone(),
            message: ForumPostMessage {
                content,
                flags: None,
                attachments: Vec::new(),
                sticker_ids: draft
                    .and_then(|draft| draft.sticker.as_ref())
                    .map(|sticker| vec![sticker.id])
                    .unwrap_or_default(),
            },
        };
        if attachments.is_empty() {
            let effect = effects.api(ApiRequest::CreateForumPost {
                forum_id: forum,
                request: Box::new(request),
            });
            composer.pending = Some(PendingPost::Api(effect));
            return;
        }
        let mode = if ctx.session.presigned_uploads {
            UploadPath::Presigned
        } else {
            UploadPath::Multipart
        };
        let Some(sent) = composers.by_channel.remove(&forum) else {
            return;
        };
        composers.schedule_save(effects);
        request.message.attachments = sent
            .attachments
            .iter()
            .zip(0_u32..)
            .map(|(attachment, index)| attachment_payload(attachment, index, mode))
            .collect();
        self.jobs += 1;
        let nonce = format!("forum-post-{forum}-{}", self.jobs);
        let spec = ForumPostUploadSpec {
            nonce: nonce.clone(),
            forum_id: forum,
            request,
            files: sent
                .attachments
                .iter()
                .map(|attachment| attachment.file.clone())
                .collect(),
            mode,
        };
        uploads.start_forum_post(spec, sent, effects);
        composer.pending = Some(PendingPost::Upload(nonce));
    }
}

/// The post being written, as the token warning asks about it.
fn held_post(composer: &ForumComposer, draft: Option<&Draft>) -> Held {
    Held::ForumPost {
        title: composer.title.trim().to_owned(),
        tags: composer.tags.clone(),
        draft: draft.map(Draft::without_cursors).unwrap_or_default(),
    }
}

/// "Follow" / "Following" (`ForumPostActions`): join or leave the post's thread. An archived
/// post cannot be joined, nor a locked one but by moderators (`canJoinThread`).
fn follow_post(post: Snowflake, follow: bool, env: &ForumEnv<'_>, effects: &mut Effects<'_>) {
    let ctx = env.ctx();
    let Some(thread) = env.threads.by_id.get(&post) else {
        return;
    };
    let member = thread.member.is_some();
    if follow && !member {
        let locked = thread
            .thread_metadata
            .as_ref()
            .is_some_and(|metadata| metadata.locked);
        let moderator = parent_of(ctx.channels, thread)
            .is_some_and(|forum| is_moderator(ctx.guilds, ctx.me.id, forum));
        if is_archived(thread) || (locked && !moderator) {
            return;
        }
        effects.api(ApiRequest::JoinThread { thread_id: post });
    } else if !follow && member {
        effects.api(ApiRequest::LeaveThread { thread_id: post });
    }
}

impl ForumState {
    fn list(&self, kind: ListKind) -> &PostList {
        match kind {
            ListKind::Archived => &self.archived,
            ListKind::Search => &self.search,
        }
    }

    fn list_mut(&mut self, kind: ListKind) -> &mut PostList {
        match kind {
            ListKind::Archived => &mut self.archived,
            ListKind::Search => &mut self.search,
        }
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn kind(&self) -> ListKind {
        if self.searching() {
            ListKind::Search
        } else {
            ListKind::Archived
        }
    }

    /// `ForumPosts.resetList`: forgets the list; a request on its way is ignored.
    fn reset(&mut self, kind: ListKind) {
        let list = self.list_mut(kind);
        *list = PostList {
            generation: list.generation + 1,
            ..PostList::default()
        };
    }

    /// The sort in effect (`getSortOrder`).
    fn sort_order(&self, forum: &Channel) -> ForumSortOrder {
        self.sort.unwrap_or_else(|| default_sort(forum))
    }

    /// The layout in effect (`getLayout`): media channels are always a gallery.
    fn layout(&self, forum: &Channel) -> ForumLayout {
        if forum.r#type == ChannelType::GuildMedia {
            return ForumLayout::Grid;
        }
        match self.layout {
            Some(ForumLayout::Grid) => ForumLayout::Grid,
            Some(_) => ForumLayout::List,
            None => default_layout(forum),
        }
    }
}

/// `getDefaultSortOrder`: anything but "Date posted" is "Recently active".
fn default_sort(forum: &Channel) -> ForumSortOrder {
    if forum.default_sort_order == Some(ForumSortOrder::CreationTime) {
        ForumSortOrder::CreationTime
    } else {
        ForumSortOrder::LatestActivity
    }
}

/// `getDefaultLayout`: a gallery when asked for, else a list.
fn default_layout(forum: &Channel) -> ForumLayout {
    if forum.r#type == ChannelType::GuildMedia
        || forum.default_forum_layout == Some(ForumLayout::Grid)
    {
        ForumLayout::Grid
    } else {
        ForumLayout::List
    }
}

/// `getDefaultTagSetting`.
fn tag_setting(forum: &Channel) -> ForumTagSetting {
    if forum.default_tag_setting == Some(ForumTagSetting::MatchAll) {
        ForumTagSetting::MatchAll
    } else {
        ForumTagSetting::MatchSome
    }
}

fn requires_tag(forum: &Channel) -> bool {
    forum.channel_flags().contains(ChannelFlags::REQUIRE_TAG)
}

fn is_pinned(post: &Channel) -> bool {
    post.channel_flags().contains(ChannelFlags::PINNED)
}

/// `channel_id` as a forum or media channel the store knows.
fn forum_channel(channels: &Channels, id: Snowflake) -> Option<&Channel> {
    channels.by_id.get(&id).filter(|channel| {
        matches!(
            channel.r#type,
            ChannelType::GuildForum | ChannelType::GuildMedia
        )
    })
}

/// The forum or media channel `post` is a post of.
fn parent_of<'a>(channels: &'a Channels, post: &Channel) -> Option<&'a Channel> {
    post.parent_id
        .and_then(|parent| forum_channel(channels, parent))
}

/// `id` is a post the store knows (a thread of a forum or media channel).
fn is_post(env: &ForumEnv<'_>, channels: &Channels, id: Snowflake) -> bool {
    env.threads
        .by_id
        .get(&id)
        .is_some_and(|thread| parent_of(channels, thread).is_some())
}

fn guild_has_threads(threads: &Threads, forum: &Channel) -> bool {
    forum
        .guild_id
        .is_some_and(|guild| threads.enabled.contains(&guild))
}

/// `canRequestForumPosts`: the guild has threads and the user may read the history.
fn can_request(guilds: &Guilds, me: Snowflake, threads: &Threads, forum: &Channel) -> bool {
    guild_has_threads(threads, forum)
        && guilds
            .permissions_in(me, forum)
            .contains(Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY)
}

/// `canCreatePost`: SEND_MESSAGES on the forum (`ThreadPermissionUtils.ts:222-223`).
fn can_post(guilds: &Guilds, me: Snowflake, threads: &Threads, forum: &Channel) -> bool {
    guild_has_threads(threads, forum)
        && guilds
            .permissions_in(me, forum)
            .contains(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES)
}

/// `isModeratorOfParent`: MANAGE_THREADS (owners and administrators have every permission).
fn is_moderator(guilds: &Guilds, me: Snowflake, forum: &Channel) -> bool {
    guilds
        .permissions_in(me, forum)
        .contains(Permissions::MANAGE_THREADS)
}

/// An image or a video file (media channels need one).
fn is_visual(attachment: &PendingAttachment) -> bool {
    let media = attachment.file.content_type.to_ascii_lowercase();
    media.starts_with("image/") || media.starts_with("video/")
}

/// The ids of `threads` that are posts of `forum`.
fn posts_of(forum: Snowflake, threads: &[Channel]) -> Vec<Snowflake> {
    threads
        .iter()
        .filter(|thread| thread.parent_id == Some(forum))
        .map(|thread| thread.id)
        .collect()
}

fn merge(ids: &mut Vec<Snowflake>, more: Vec<Snowflake>, append: bool) {
    if !append {
        *ids = more;
        return;
    }
    for id in more {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
}

/// `searchRetryDelayMs`: `retry_after` (at least 1 s), doubled per attempt, at most a
/// minute.
fn retry_delay(retry_after_s: f64, attempt: u32) -> Duration {
    let base = if retry_after_s.is_finite() {
        retry_after_s.max(1.0)
    } else {
        1.0
    };
    let factor = 2_f64.powi(i32::try_from(attempt).unwrap_or(i32::MAX));
    let seconds = (base * factor).min(SEARCH_RETRY_MAX_DELAY.as_secs_f64());
    Duration::try_from_secs_f64(seconds).unwrap_or(SEARCH_RETRY_MAX_DELAY)
}

/// The server's message of a failure, for the toasts.
fn detail(error: &CoreError) -> String {
    match error {
        CoreError::Http { message, .. } if !message.is_empty() => message.clone(),
        other => other.to_string(),
    }
}

/// The longest prefix of `text` of at most `max` UTF-16 code units.
fn cut_utf16(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, character) in text.char_indices() {
        units += character.len_utf16();
        if units > max {
            return &text[..at];
        }
    }
    text
}

/// `applyReaction` of `ForumPosts.ts`: adds or removes one reaction; the user's own change
/// that is already there does nothing.
fn apply_reaction(reactions: &mut Vec<Reaction>, emoji: &ReactionEmoji, add: bool, me: bool) {
    let existing = reactions
        .iter()
        .position(|reaction| same_emoji(&reaction.emoji, emoji));
    if add {
        match existing {
            None => reactions.push(Reaction {
                emoji: emoji.clone(),
                count: 1,
                me,
            }),
            Some(index) => {
                let reaction = &mut reactions[index];
                if me && reaction.me {
                    return;
                }
                reaction.count = reaction.count.saturating_add(1);
                reaction.me |= me;
            }
        }
        return;
    }
    let Some(index) = existing else {
        return;
    };
    let reaction = &mut reactions[index];
    if me && !reaction.me {
        return;
    }
    if reaction.count <= 1 {
        reactions.remove(index);
        return;
    }
    reaction.count -= 1;
    if me {
        reaction.me = false;
    }
}

/// The forum's default reaction as a reaction emoji; a custom emoji without a name takes
/// the guild's name for it (or "emoji", as the original).
fn default_emoji(guilds: &Guilds, forum: &Channel) -> Option<ReactionEmoji> {
    let mut emoji = forum.default_reaction_emoji.as_ref()?.as_reaction_emoji()?;
    if let Some(id) = emoji.id
        && emoji.name.is_empty()
    {
        emoji.name = forum
            .guild_id
            .and_then(|guild| guilds.by_id.get(&guild))
            .and_then(|record| record.guild.emojis.iter().find(|known| known.id == id))
            .map_or_else(|| "emoji".to_owned(), |known| known.name.clone());
    }
    Some(emoji)
}

/// The default reaction on a first message: `(count, me, enabled)`. It may be clicked with
/// ADD_REACTIONS on the forum, or when someone reacted already; never on a locked or
/// archived post.
fn reaction_state(
    guilds: &Guilds,
    me: Snowflake,
    forum: &Channel,
    post: &Channel,
    message: &Message,
    emoji: &ReactionEmoji,
) -> (u32, bool, bool) {
    let found = message
        .reactions
        .iter()
        .find(|reaction| same_emoji(&reaction.emoji, emoji));
    let count = found.map_or(0, |reaction| reaction.count);
    let mine = found.is_some_and(|reaction| reaction.me);
    let can_react = guilds
        .permissions_in(me, forum)
        .contains(Permissions::ADD_REACTIONS)
        || mine
        || count > 0;
    let locked = post
        .thread_metadata
        .as_ref()
        .is_some_and(|metadata| metadata.locked);
    (count, mine, can_react && !locked && !is_archived(post))
}

/// `lastActivityId`: the newest message, or the post itself.
fn last_activity(post: &Channel) -> Snowflake {
    post.last_message_id
        .filter(|last| *last > post.id)
        .unwrap_or(post.id)
}

/// The posts of a forum, split as `buildForumPostList` splits them.
struct BuiltList<'a> {
    pinned: Option<&'a Channel>,
    active: Vec<&'a Channel>,
    archived: Vec<&'a Channel>,
}

impl BuiltList<'_> {
    fn current(&self) -> Vec<Snowflake> {
        self.pinned
            .iter()
            .chain(self.active.iter())
            .map(|post| post.id)
            .collect()
    }
}

fn build_list<'a>(forum: &Channel, state: &ForumState, threads: &'a Threads) -> BuiltList<'a> {
    let setting = tag_setting(forum);
    let sort = state.sort_order(forum);
    let mut seen = HashSet::new();
    let mut built = BuiltList {
        pinned: None,
        active: Vec::new(),
        archived: Vec::new(),
    };
    let known = threads.by_parent.get(&forum.id).into_iter().flatten();
    for id in known.chain(state.archived.ids.iter()) {
        if !seen.insert(*id) {
            continue;
        }
        let Some(post) = threads
            .by_id
            .get(id)
            .filter(|post| post.parent_id == Some(forum.id))
        else {
            continue;
        };
        let matches = state.tag_filter.is_empty()
            || if setting == ForumTagSetting::MatchAll {
                state
                    .tag_filter
                    .iter()
                    .all(|tag| post.applied_tags.contains(tag))
            } else {
                state
                    .tag_filter
                    .iter()
                    .any(|tag| post.applied_tags.contains(tag))
            };
        if !matches {
            continue;
        }
        let archived = is_archived(post);
        if is_pinned(post) && !archived && built.pinned.is_none() {
            built.pinned = Some(post);
            continue;
        }
        if archived {
            built.archived.push(post);
        } else {
            built.active.push(post);
        }
    }
    let key = |post: &&Channel| {
        if sort == ForumSortOrder::CreationTime {
            post.id
        } else {
            last_activity(post)
        }
    };
    built
        .active
        .sort_by_key(|post| std::cmp::Reverse(key(post)));
    built
        .archived
        .sort_by_key(|post| std::cmp::Reverse(key(post)));
    built
}

// Selectors ---------------------------------------------------------------------------------

/// Forum or media channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ForumKind {
    #[default]
    Forum,
    Media,
}

/// The search card (`ForumToolbar.tsx`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchBoxModel {
    pub query: String,
    pub state: SearchBoxState,
    /// "{count} matching post(s)" (the server's `total_results`).
    pub count: u32,
}

/// What the search card says under the box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SearchBoxState {
    /// Nothing typed.
    #[default]
    Idle,
    /// "Searching...".
    Searching,
    /// "No matching posts" or "{count} matching post(s)".
    Done,
    /// The instance has no search: the box is a spacer.
    Unavailable,
}

/// A tag of the filter row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagPill {
    pub tag: ForumTag,
    pub selected: bool,
}

/// A run of post cards; the archived run is titled "Older posts".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostSection {
    pub title: Option<String>,
    pub posts: Vec<Snowflake>,
}

/// What the post list shows besides its cards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ListState {
    /// Skeleton cards / a spinner.
    #[default]
    Loading,
    Ready,
    /// "There are no posts yet".
    Empty,
    /// The "Active" filter and no active post (#780).
    EmptyActive,
    /// The "Archived" filter and no archived post (#780).
    EmptyArchived,
    /// "No posts match your search".
    EmptySearch,
    /// "Couldn't load posts. Try again later." and "Retry".
    Failed,
    /// The search index is being built.
    Indexing,
}

/// A tag the composer can apply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerTag {
    pub tag: ForumTag,
    pub selected: bool,
    /// Moderated tags only for moderators ("Only moderators can apply this tag.").
    pub usable: bool,
}

/// The new-post composer (`ForumPostComposer.tsx`); its body is the composer of the forum.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "a view model: one flag per thing the composer shows"
)]
pub struct ForumComposerModel {
    pub title: String,
    /// The body's placeholder: "Enter a message", or "Add a description (optional)" in
    /// media channels.
    pub placeholder: String,
    pub tags: Vec<ComposerTag>,
    /// The forum has `REQUIRE_TAG` ("Required").
    pub tag_required: bool,
    /// "You can pick up to {count} tags."
    pub tag_limit: usize,
    pub preview: bool,
    pub error: Option<String>,
    /// Seconds before another post may be started; 0 for none.
    pub cooldown: u32,
    /// "Post" is enabled.
    pub can_submit: bool,
    /// The post is on its way.
    pub submitting: bool,
    pub media: bool,
}

/// The forum or media view (`ForumChannelView.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForumViewModel {
    pub kind: ForumKind,
    /// The forum's `topic`, shown as "Post guidelines".
    pub guidelines: Option<String>,
    /// "New post" and the search placeholder "Search or create a post...".
    pub can_post: bool,
    pub search: SearchBoxModel,
    pub sort: ForumSortOrder,
    pub layout: ForumLayout,
    /// "View as" in the sort & view popout (not for media channels).
    pub layout_choice_visible: bool,
    pub tags: Vec<TagPill>,
    pub sections: Vec<PostSection>,
    pub state: ListState,
    /// "Load older posts".
    pub can_load_older: bool,
    /// The archived-post filter chosen for the forum (#780), shown in "Sort & view".
    pub archived_filter: ArchivedFilter,
    /// "Show archived posts" at the end of the list: the "Active" filter, nothing searched.
    pub show_archived: bool,
    pub composer: Option<ForumComposerModel>,
}

impl Default for ForumViewModel {
    /// An empty forum view: what a channel that is not a forum shows.
    fn default() -> Self {
        Self {
            kind: ForumKind::Forum,
            guidelines: None,
            can_post: false,
            search: SearchBoxModel::default(),
            sort: ForumSortOrder::LatestActivity,
            layout: ForumLayout::List,
            layout_choice_visible: true,
            tags: Vec::new(),
            sections: Vec::new(),
            state: ListState::default(),
            can_load_older: false,
            archived_filter: ArchivedFilter::Active,
            show_archived: false,
            composer: None,
        }
    }
}

/// What a card's text preview shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PostPreview {
    /// The first message as notification text.
    Text(String),
    /// "Original message was deleted".
    Deleted,
    /// Not known yet.
    #[default]
    Loading,
}

/// The image or video of a card.
#[derive(Clone, Debug, PartialEq)]
pub struct CardMedia {
    pub attachment: Attachment,
    /// Draw `Play` over it.
    pub video: bool,
}

/// The default-reaction button of a card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultReactionModel {
    pub emoji: ReactionEmoji,
    pub count: u32,
    pub me: bool,
    pub enabled: bool,
}

/// The unread label of a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnreadLabel {
    /// "{n} new message(s)".
    Count(u32),
    /// "New messages".
    Some,
}

/// One post card (`ForumPostCard.tsx`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostCardModel {
    pub name: String,
    pub pinned: bool,
    /// The "New" badge.
    pub new: bool,
    /// The first [`MAX_CARD_TAGS`] tags.
    pub tags: Vec<ForumTag>,
    /// "+N".
    pub extra_tags: usize,
    pub author: Option<String>,
    pub preview: PostPreview,
    pub media: Option<CardMedia>,
    pub reaction: Option<DefaultReactionModel>,
    /// The other reactions on the starter message, in the server's order: every reaction
    /// but the default one, which [`reaction`](Self::reaction) shows (#620). An addition to
    /// the original, whose card shows only the default reaction.
    pub reactions: Vec<ReactionModel>,
    /// A click on one of [`reactions`](Self::reactions) toggles the user's reaction: not on
    /// a locked or archived post.
    pub reactions_enabled: bool,
    pub message_count: u32,
    pub unread: Option<UnreadLabel>,
    /// The newest message's id (or the post's): its time is the card's "last activity".
    pub last_activity: Snowflake,
    /// The post is open in the side panel or as the selected channel.
    pub open: bool,
    /// The post is archived: the card says so (#780; the original's card does not).
    pub archived: bool,
}

/// The forum or media view of `forum`; an empty model for a channel that is neither.
#[must_use]
pub fn forum_view(app: &App, forum: Snowflake) -> ForumViewModel {
    let Some(channel) = forum_channel(&app.channels, forum) else {
        return ForumViewModel::default();
    };
    let Some(me) = app.session.user().map(|user| user.id) else {
        return ForumViewModel::default();
    };
    let forums = &app.chat.forums;
    let threads = &app.chat.threads;
    let empty = ForumState::default();
    let state = forums.by_forum.get(&forum).unwrap_or(&empty);
    let media = channel.r#type == ChannelType::GuildMedia;
    let searching = state.searching();
    let filter = forums.filters.get(forum);
    let list = state.list(state.kind());
    let built = build_list(channel, state, threads);

    let mut sections = Vec::new();
    if searching {
        let results: Vec<Snowflake> = state
            .search
            .ids
            .iter()
            .filter(|id| {
                threads
                    .by_id
                    .get(id)
                    .is_some_and(|post| post.parent_id == Some(forum))
            })
            .copied()
            .collect();
        if !results.is_empty() {
            sections.push(PostSection {
                title: None,
                posts: results,
            });
        }
    } else {
        let current = built.current();
        let archived: Vec<Snowflake> = built.archived.iter().map(|post| post.id).collect();
        match filter {
            ArchivedFilter::Active => {
                if !current.is_empty() {
                    sections.push(PostSection {
                        title: None,
                        posts: current,
                    });
                }
            }
            ArchivedFilter::Archived => {
                if !archived.is_empty() {
                    sections.push(PostSection {
                        title: None,
                        posts: archived,
                    });
                }
            }
            ArchivedFilter::All => {
                if !current.is_empty() {
                    sections.push(PostSection {
                        title: None,
                        posts: current,
                    });
                }
                if !archived.is_empty() {
                    sections.push(PostSection {
                        title: Some("Older posts".to_owned()),
                        posts: archived,
                    });
                }
            }
        }
    }
    // "Active" waits for no list: its posts are the ones the store knows.
    let active_only = !searching && filter == ArchivedFilter::Active;
    let settled = !list.loading && !list.indexing;
    let list_state = if active_only {
        if sections.is_empty() {
            ListState::EmptyActive
        } else {
            ListState::Ready
        }
    } else if list.failed {
        ListState::Failed
    } else if list.indexing {
        ListState::Indexing
    } else if list.loading
        || !list.loaded && (searching || sections.is_empty() || filter == ArchivedFilter::Archived)
    {
        ListState::Loading
    } else if sections.is_empty() {
        if searching {
            ListState::EmptySearch
        } else if filter == ArchivedFilter::Archived {
            ListState::EmptyArchived
        } else {
            ListState::Empty
        }
    } else {
        ListState::Ready
    };
    let needs_first_page = !searching && !list.loaded && settled && !list.failed;
    let can_load_older = !active_only
        && settled
        && !list.failed
        && if list.loaded {
            list.has_more
        } else {
            needs_first_page
                && filter == ArchivedFilter::All
                && built.current().len() >= usize::from(THREAD_SEARCH_LIMIT_MAX)
        };
    let search_state = if forums.search_unavailable {
        SearchBoxState::Unavailable
    } else if !searching {
        SearchBoxState::Idle
    } else if state.search.loaded && !state.search.loading {
        SearchBoxState::Done
    } else {
        SearchBoxState::Searching
    };
    let composer = forums
        .composer
        .as_ref()
        .filter(|composer| composer.forum_id == forum)
        .map(|composer| composer_model(app, me, channel, composer));
    ForumViewModel {
        kind: if media {
            ForumKind::Media
        } else {
            ForumKind::Forum
        },
        guidelines: channel
            .topic
            .clone()
            .filter(|topic| !topic.trim().is_empty()),
        can_post: can_post(&app.guilds, me, threads, channel),
        search: SearchBoxModel {
            query: state.query.clone(),
            state: search_state,
            count: if search_state == SearchBoxState::Done {
                state.search_total
            } else {
                0
            },
        },
        sort: state.sort_order(channel),
        layout: state.layout(channel),
        layout_choice_visible: !media,
        tags: channel
            .available_tags
            .iter()
            .map(|tag| TagPill {
                tag: tag.clone(),
                selected: state.tag_filter.contains(&tag.id),
            })
            .collect(),
        sections,
        state: list_state,
        can_load_older,
        archived_filter: filter,
        show_archived: active_only,
        composer,
    }
}

fn composer_model(
    app: &App,
    me: Snowflake,
    forum: &Channel,
    composer: &ForumComposer,
) -> ForumComposerModel {
    let media = forum.r#type == ChannelType::GuildMedia;
    let moderator = is_moderator(&app.guilds, me, forum);
    let draft = app.chat.composer.by_channel.get(&forum.id);
    let attachments: &[PendingAttachment] = draft.map_or(&[], |draft| draft.attachments.as_slice());
    let has_text = draft.is_some_and(|draft| !draft.text.trim().is_empty());
    let cooldown = app
        .chat
        .forums
        .cooldowns
        .get(&forum.id)
        .copied()
        .unwrap_or(0);
    let tag_required = requires_tag(forum);
    let has_body = if media {
        attachments.iter().any(is_visual)
    } else {
        has_text || !attachments.is_empty()
    };
    let can_submit = !composer.title.trim().is_empty()
        && cooldown == 0
        && composer.pending.is_none()
        && has_body
        && (!tag_required || !composer.tags.is_empty());
    ForumComposerModel {
        title: composer.title.clone(),
        placeholder: if media {
            "Add a description (optional)"
        } else {
            "Enter a message"
        }
        .to_owned(),
        tags: forum
            .available_tags
            .iter()
            .map(|tag| ComposerTag {
                tag: tag.clone(),
                selected: composer.tags.contains(&tag.id),
                usable: !tag.moderated || moderator,
            })
            .collect(),
        tag_required,
        tag_limit: MAX_APPLIED_TAGS,
        preview: composer.preview,
        error: composer.error.as_ref().map(ForumComposerError::text),
        cooldown,
        can_submit,
        submitting: composer.pending.is_some(),
        media,
    }
}

/// The card of `post`; an empty card (preview loading) for a post the store does not know.
#[must_use]
pub fn post_card(app: &App, post: Snowflake) -> PostCardModel {
    let Some(thread) = app.chat.threads.by_id.get(&post) else {
        return PostCardModel::default();
    };
    let Some(me) = app.session.user().map(|user| user.id) else {
        return PostCardModel::default();
    };
    let forum = parent_of(&app.channels, thread);
    let forums = &app.chat.forums;
    let first = forums.first_messages.get(&post);
    let preview = match first {
        None => PostPreview::Loading,
        Some(None) => PostPreview::Deleted,
        Some(Some(message)) => {
            PostPreview::Text(crate::notifications::body(app, message, thread.guild_id))
        }
    };
    let message = first.and_then(Option::as_ref);
    let author = message
        .map(|message| message.author.id)
        .or(thread.owner_id)
        .map(|author| author_name(app, author, thread.guild_id, message));
    let tags: Vec<ForumTag> = forum
        .map(|forum| {
            thread
                .applied_tags
                .iter()
                .filter_map(|id| forum.available_tags.iter().find(|tag| tag.id == *id))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let extra_tags = tags.len().saturating_sub(MAX_CARD_TAGS);
    let media = message.and_then(|message| {
        message.attachments.iter().find_map(|attachment| {
            let kind = attachment
                .content_type
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let video = kind.starts_with("video/");
            ((kind.starts_with("image/") || video)
                && !attachment.is_spoiler()
                && !attachment.nsfw
                && !attachment.expired)
                .then(|| CardMedia {
                    attachment: attachment.clone(),
                    video,
                })
        })
    });
    let default = forum.and_then(|forum| default_emoji(&app.guilds, forum));
    let reactions: Vec<ReactionModel> = message
        .map(|message| {
            message
                .reactions
                .iter()
                .filter(|reaction| reaction.count > 0)
                .filter(|reaction| {
                    default
                        .as_ref()
                        .is_none_or(|default| !same_emoji(&reaction.emoji, default))
                })
                .map(|reaction| ReactionModel {
                    emoji: emoji_ref(&reaction.emoji),
                    count: reaction.count,
                    me: reaction.me,
                    tooltip_names: Vec::new(),
                    tooltip_loading: false,
                })
                .collect()
        })
        .unwrap_or_default();
    let locked = thread
        .thread_metadata
        .as_ref()
        .is_some_and(|metadata| metadata.locked);
    let reactions_enabled = !locked && !is_archived(thread);
    let reaction = forum.zip(message).and_then(|(forum, message)| {
        let emoji = default.clone()?;
        let (count, mine, enabled) =
            reaction_state(&app.guilds, me, forum, thread, message, &emoji);
        Some(DefaultReactionModel {
            emoji,
            count,
            me: mine,
            enabled,
        })
    });
    let joined = thread.member.is_some();
    let ack = app.read_state.last_read(post);
    let forum_count = if joined {
        0
    } else {
        forums
            .unreads
            .get(&post)
            .filter(|unread| Some(unread.ack) == ack)
            .map_or(0, |unread| unread.count)
    };
    let unread = if joined && crate::read_state::unread(app, post) {
        Some(UnreadLabel::Some)
    } else if forum_count > 0 {
        Some(UnreadLabel::Count(forum_count))
    } else {
        None
    };
    let new = unread.is_none()
        && thread.owner_id != Some(me)
        && thread
            .parent_id
            .and_then(|parent| forums.snapshots.get(&parent))
            .is_some_and(|snapshot| post > *snapshot);
    PostCardModel {
        name: thread.name.clone().unwrap_or_default(),
        pinned: is_pinned(thread),
        new,
        tags: tags.into_iter().take(MAX_CARD_TAGS).collect(),
        extra_tags,
        author,
        preview,
        media,
        reaction,
        reactions,
        reactions_enabled,
        message_count: thread.message_count.unwrap_or(0),
        unread,
        last_activity: last_activity(thread),
        open: app.chat.threads.open_panel == Some(post) || app.ui.selected_channel == Some(post),
        archived: is_archived(thread),
    }
}

/// The author's name as the store knows them, else as the message names them.
fn author_name(
    app: &App,
    author: Snowflake,
    guild: Option<Snowflake>,
    message: Option<&Message>,
) -> String {
    let known = app.users.get(author).is_some()
        || guild
            .and_then(|guild| app.guilds.by_id.get(&guild))
            .is_some_and(|record| record.members.contains_key(&author));
    if known {
        return display_name(app, author, guild);
    }
    message
        .filter(|message| message.author.id == author)
        .map(|message| {
            message
                .author
                .global_name
                .clone()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| message.author.username.clone())
        })
        .unwrap_or_else(|| display_name(app, author, guild))
}
