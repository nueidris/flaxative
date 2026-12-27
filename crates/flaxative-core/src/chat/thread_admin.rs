//! Thread administration (Text chat spec §18.2.5, §18.4 "chat::thread_admin"): the thread
//! browser, the thread menu and settings, join and leave, members and notification levels,
//! the full-view header, the composer notices, the starter message, and purging personal
//! notes (§18.2.7).
//!
//! The permission rules are the original's `ThreadPermissionUtils.ts`
//! (`packages/constants/src/`) as `ThreadActionRules.ts` applies them, without what this
//! client does not model (timeouts, MFA-gated moderation): a moderator is whoever has
//! MANAGE_THREADS in the parent (the guild's owner and administrators have every permission).

use std::collections::HashMap;
use std::time::Duration;

use fluxer_proto::gateway::ThreadMemberListEntry;
use fluxer_proto::models::forum::THREAD_SEARCH_LIMIT_MAX;
use fluxer_proto::models::{
    EditThreadRequest, SortOrder, ThreadMemberFlags, ThreadMemberSettingsPatch, ThreadSearchQuery,
    ThreadSearchResponse, ThreadSortBy,
};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, Message, MessageType, Permissions, Snowflake, UserStatus,
};

use super::actions::{ActionBlock, Confirm};
use super::port::{
    ArchivedBefore, ArchivedKind, BrowserTab, ThreadBrowserAction, ThreadEdit, ThreadNotifyLevel,
};
use super::threads::{Threads, can_create_thread, is_archived};
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::channels::Channels;
use crate::effect::ApiRequest;
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::{EffectId, TimerId};
use crate::messages::{MessageState, Messages};
use crate::read_state::{has_unread_messages, mention_count};
use crate::selectors::members::display_name;
use crate::selectors::sidebar::{ChannelIcon, row_icon};

/// Archived threads the thread browser asks for in one page: the server's default, and what the
/// original's thread browser gets (it sends no `limit`).
pub const ARCHIVED_PAGE: u8 = 50;

/// The thread browser's search waits this long after the last keystroke
/// (`THREAD_SEARCH_DEBOUNCE_MS`, `useThreadSearch.ts`).
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);
/// How often a search is retried while the server builds its index (`MAX_INDEX_RETRIES`).
pub const MAX_INDEX_RETRIES: u32 = 6;
/// The longest wait between those retries (`SEARCH_RETRY_MAX_DELAY_MS`).
const SEARCH_RETRY_MAX_DELAY: Duration = Duration::from_secs(60);
/// Longest search text (`THREAD_SEARCH_NAME_MAX_LENGTH`).
const SEARCH_NAME_MAX_CHARS: usize = 100;

/// The toast after a thread was deleted.
pub const THREAD_DELETED: &str = "Thread deleted";
/// The alert when purging personal notes failed.
pub const PURGE_FAILED: &str = "Couldn't clear personal notes";

/// The toast after "Purge personal notes" (`DirectMessageList.tsx:82-89`).
#[must_use]
pub fn purge_toast(deleted: u64) -> String {
    match deleted {
        0 => "Personal notes were already empty".to_owned(),
        1 => "Purged 1 message from personal notes".to_owned(),
        n => format!("Purged {n} messages from personal notes"),
    }
}

/// What thread administration keeps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThreadAdmin {
    /// The thread browser, while it is open.
    pub browser: Option<ThreadBrowserState>,
    /// The last toast put up after a thread action, a purge, an edit the thread's state
    /// refused or a bookmark that could not be changed, kept until the next.
    pub toast: Option<String>,
    /// How many toasts were put up: each event that sets the toast counts one, the same
    /// text again included (`App::run`). The screen shows the toast when this changes
    /// (#1552).
    pub toasts: u64,
    /// Starter messages (`THREAD_STARTER_MESSAGE`) fetched from the parent, by the id of the
    /// message they reference.
    starters: HashMap<Snowflake, Starter>,
    /// Requests whose outcome makes a toast.
    requests: HashMap<EffectId, Request>,
}

#[derive(Clone, Debug, PartialEq)]
enum Starter {
    Loading(EffectId),
    Found(Box<Message>),
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Delete,
    Purge,
    /// Any other thread action ("Something went wrong: …").
    Other,
}

/// The thread browser of one channel (`ThreadBrowser.tsx`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThreadBrowserState {
    pub parent: Snowflake,
    pub tab: BrowserTab,
    /// The search text as typed.
    pub query: String,
    /// The archived threads of the tab loaded so far, newest archived first.
    pub archived: Vec<Channel>,
    /// The server has another archived page.
    pub archived_more: bool,
    pub archived_loading: bool,
    pub archived_failed: bool,
    pub search: BrowserSearch,
    archived_request: Option<EffectId>,
    /// The debounce or retry timer of the search.
    search_timer: Option<TimerId>,
    /// The offset the timer sends.
    search_offset: u32,
    /// The query of the search on its way or answered last.
    search_sent: Option<ThreadSearchQuery>,
    search_in_flight: bool,
    search_request: Option<EffectId>,
    index_retries: u32,
}

/// The browser's search (`ThreadSearchState`).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum BrowserSearch {
    /// Nothing typed.
    #[default]
    Idle,
    Loading,
    /// The server is building its index; the search is retried.
    Indexing,
    Failed,
    Done {
        threads: Vec<Channel>,
        has_more: bool,
    },
}

impl ThreadBrowserState {
    fn new(parent: Snowflake) -> Self {
        Self {
            parent,
            ..Self::default()
        }
    }

    fn searching(&self) -> Option<&str> {
        let trimmed = self.query.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    }

    fn kind(&self) -> Option<ArchivedKind> {
        match self.tab {
            BrowserTab::Active => None,
            BrowserTab::Archived => Some(ArchivedKind::Public),
            BrowserTab::ArchivedPrivate => Some(ArchivedKind::Private),
        }
    }

    /// The first archived page of the tab, or the next one.
    fn fetch_archived(&mut self, next: bool, effects: &mut Effects<'_>) {
        let Some(kind) = self.kind() else {
            return;
        };
        if self.archived_loading {
            return;
        }
        let before = if next {
            let Some(last) = self.archived.last() else {
                return;
            };
            match kind {
                ArchivedKind::MinePrivate => Some(ArchivedBefore::Thread(last.id)),
                ArchivedKind::Public | ArchivedKind::Private => {
                    let Some(stamp) = last
                        .thread_metadata
                        .as_ref()
                        .and_then(|metadata| metadata.archive_timestamp)
                    else {
                        return;
                    };
                    Some(ArchivedBefore::Archived(stamp))
                }
            }
        } else {
            self.archived.clear();
            self.archived_more = false;
            None
        };
        self.archived_loading = true;
        self.archived_failed = false;
        self.archived_request = Some(effects.api(ApiRequest::ArchivedThreads {
            channel_id: self.parent,
            kind,
            before,
            limit: ARCHIVED_PAGE,
        }));
    }

    /// The search text or tab changed: search again after the debounce.
    fn restart_search(&mut self, effects: &mut Effects<'_>) {
        self.search_sent = None;
        self.search_in_flight = false;
        self.search_request = None;
        self.index_retries = 0;
        if self.searching().is_none() {
            self.search = BrowserSearch::Idle;
            self.search_timer = None;
            if self.kind().is_some() && self.archived.is_empty() && !self.archived_loading {
                self.fetch_archived(false, effects);
            }
            return;
        }
        if self.search != BrowserSearch::Indexing {
            self.search = BrowserSearch::Loading;
        }
        self.search_offset = 0;
        self.search_timer = Some(effects.schedule(SEARCH_DEBOUNCE));
    }

    fn send_search(&mut self, offset: u32, effects: &mut Effects<'_>) {
        let Some(name) = self.searching() else {
            return;
        };
        let query = ThreadSearchQuery {
            name: Some(name.to_owned()),
            archived: Some(self.tab != BrowserTab::Active),
            sort_by: ThreadSortBy::Relevance,
            sort_order: SortOrder::Desc,
            limit: THREAD_SEARCH_LIMIT_MAX,
            offset,
            ..ThreadSearchQuery::default()
        };
        self.search_request = Some(effects.api(ApiRequest::SearchThreads {
            channel_id: self.parent,
            query: query.clone(),
        }));
        self.search_sent = Some(query);
        self.search_in_flight = true;
    }

    fn on_search(
        &mut self,
        query: &ThreadSearchQuery,
        response: &ThreadSearchResponse,
        effects: &mut Effects<'_>,
    ) {
        if !self.search_in_flight || self.search_sent.as_ref() != Some(query) {
            tracing::debug!(parent = %self.parent, "dropping the answer to an older thread search");
            return;
        }
        self.search_in_flight = false;
        self.search_request = None;
        match response {
            ThreadSearchResponse::Results(results) => {
                self.index_retries = 0;
                let tab = self.tab;
                let parent = self.parent;
                let found = results
                    .threads
                    .iter()
                    .map(|thread| with_member(thread, &results.members))
                    .filter(|thread| thread.parent_id == Some(parent) && matches_tab(thread, tab));
                match &mut self.search {
                    BrowserSearch::Done { threads, has_more } if query.offset > 0 => {
                        threads.extend(found);
                        *has_more = results.has_more;
                    }
                    search => {
                        *search = BrowserSearch::Done {
                            threads: found.collect(),
                            has_more: results.has_more,
                        };
                    }
                }
            }
            ThreadSearchResponse::NotReady { retry_after_s } => {
                if self.index_retries >= MAX_INDEX_RETRIES {
                    self.search = BrowserSearch::Failed;
                    return;
                }
                let delay = retry_delay(*retry_after_s, self.index_retries);
                self.index_retries += 1;
                self.search = BrowserSearch::Indexing;
                self.search_offset = query.offset;
                self.search_timer = Some(effects.schedule(delay));
            }
        }
    }
}

/// `searchRetryDelayMs` (`feat/forum/state/ForumPosts.ts:125-128`): the server's
/// `retry_after` (at least one second), doubled per attempt, at most a minute.
fn retry_delay(retry_after_s: f64, attempt: u32) -> Duration {
    let base = if retry_after_s.is_finite() {
        retry_after_s.max(1.0)
    } else {
        1.0
    };
    let factor = f64::from(2_u32.saturating_pow(attempt.min(16)));
    Duration::try_from_secs_f64(base * factor)
        .unwrap_or(SEARCH_RETRY_MAX_DELAY)
        .min(SEARCH_RETRY_MAX_DELAY)
}

/// The thread with the user's membership from a page's `members`.
fn with_member(thread: &Channel, members: &[fluxer_proto::models::ThreadMember]) -> Channel {
    let mut thread = thread.clone();
    if let Some(member) = members.iter().find(|member| member.id == Some(thread.id)) {
        thread.member = Some(member.clone());
    }
    thread
}

/// `matchesTab` of the browser.
fn matches_tab(thread: &Channel, tab: BrowserTab) -> bool {
    match tab {
        BrowserTab::Active => !is_archived(thread),
        BrowserTab::Archived => is_archived(thread) && !is_private(thread),
        BrowserTab::ArchivedPrivate => is_archived(thread) && is_private(thread),
    }
}

fn is_private(thread: &Channel) -> bool {
    thread.r#type == ChannelType::PrivateThread
}

fn is_locked(thread: &Channel) -> bool {
    thread
        .thread_metadata
        .as_ref()
        .is_some_and(|metadata| metadata.locked)
}

/// The facts of `ThreadActorContext`: what the user is to one thread.
#[derive(Clone, Copy, Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per fact of ThreadActorContext"
)]
struct Actor {
    /// MANAGE_THREADS in the parent (`isThreadModerator`).
    moderator: bool,
    /// VIEW_CHANNEL in the parent.
    view_parent: bool,
    /// The user is in the thread.
    member: bool,
    /// The user started the thread.
    owner: bool,
    archived: bool,
    locked: bool,
    private: bool,
}

impl Actor {
    fn of(guilds: &Guilds, me: Snowflake, thread: &Channel, parent: &Channel) -> Self {
        let permissions = guilds.permissions_in(me, parent);
        Self {
            moderator: permissions.contains(Permissions::MANAGE_THREADS),
            view_parent: permissions.contains(Permissions::VIEW_CHANNEL),
            member: thread.member.is_some(),
            owner: thread.owner_id == Some(me),
            archived: is_archived(thread),
            locked: is_locked(thread),
            private: is_private(thread),
        }
    }

    /// `canViewThread`.
    const fn can_view(&self) -> bool {
        self.view_parent && !(self.private && !self.member && !self.moderator)
    }

    /// `threadWriteBlock('send')`.
    const fn can_send(&self) -> bool {
        !(self.locked && !self.moderator)
    }

    /// `canUnarchive`.
    const fn can_unarchive(&self) -> bool {
        self.moderator || (!self.locked && (self.member || self.owner))
    }

    /// `canJoinThread`.
    const fn can_join(&self) -> bool {
        self.can_view() && !self.archived && !(self.locked && !self.moderator)
    }

    /// `canLeave`.
    const fn can_leave(&self) -> bool {
        self.member && !self.archived
    }

    /// `canRemoveThreadMember`.
    const fn can_remove(&self) -> bool {
        !self.archived && (self.moderator || (self.private && self.owner))
    }

    /// `threadPatchRequirement`.
    fn can_patch(&self, patch: &EditThreadRequest, current_flags: u32) -> bool {
        if patch.archived == Some(false) && self.archived && !self.can_unarchive() {
            return false;
        }
        let stays_archived = self.archived && patch.archived != Some(false);
        let changes_flags = patch.flags.is_some_and(|flags| flags != current_flags);
        let touches_other = patch.name.is_some()
            || patch.auto_archive_duration.is_some()
            || patch.locked.is_some()
            || patch.invitable.is_some()
            || patch.rate_limit_per_user.is_some()
            || changes_flags
            || patch.applied_tags.is_some();
        if stays_archived && touches_other {
            return false;
        }
        let changes_lock = patch.locked.is_some_and(|locked| locked != self.locked);
        let owner_locks = patch.locked == Some(true) && self.owner;
        if changes_lock && !self.moderator && !owner_locks {
            return false;
        }
        if self.locked && !self.moderator {
            return false;
        }
        let requires_ownership = patch.name.is_some()
            || patch.auto_archive_duration.is_some()
            || (patch.archived == Some(true) && !self.archived)
            || patch.invitable.is_some();
        if requires_ownership && !(self.moderator || self.owner) {
            return false;
        }
        !((patch.rate_limit_per_user.is_some() || changes_flags) && !self.moderator)
    }
}

/// A thread the store knows, its parent and what the user is to it.
fn lookup<'a>(
    threads: &'a Threads,
    channels: &'a Channels,
    guilds: &Guilds,
    me: Snowflake,
    thread_id: Snowflake,
) -> Option<(&'a Channel, &'a Channel, Actor)> {
    let thread = threads.by_id.get(&thread_id)?;
    let parent = channels.by_id.get(&thread.parent_id?)?;
    Some((thread, parent, Actor::of(guilds, me, thread, parent)))
}

/// Text and announcement channels have the thread browser (`TEXT_THREAD_PARENT_CHANNEL_TYPES`).
fn is_browser_parent(channel: &Channel) -> bool {
    matches!(
        channel.r#type,
        ChannelType::GuildText | ChannelType::GuildAnnouncement
    )
}

/// Forum and media channels: their threads are posts.
fn is_post_parent(channel: &Channel) -> bool {
    matches!(
        channel.r#type,
        ChannelType::GuildForum | ChannelType::GuildMedia
    )
}

/// The patch of an edit, before the permission check; `None` when it changes nothing.
fn patch_of(edit: &ThreadEdit, actor: &Actor) -> Option<EditThreadRequest> {
    let lock = |locked: bool| -> Option<EditThreadRequest> {
        (actor.locked != locked).then(|| EditThreadRequest {
            // An archived thread is opened again to (un)lock it (`useThreadMenuData`).
            archived: actor.archived.then_some(false),
            locked: Some(locked),
            ..EditThreadRequest::default()
        })
    };
    let request = match edit {
        ThreadEdit::Settings(request) => {
            let mut request = request.clone();
            // `invitable` is sent only for private threads (spec §18.2.5).
            if !actor.private {
                request.invitable = None;
            }
            request
        }
        ThreadEdit::Close => {
            if actor.archived {
                return None;
            }
            EditThreadRequest {
                archived: Some(true),
                ..EditThreadRequest::default()
            }
        }
        ThreadEdit::Reopen => {
            if !actor.archived {
                return None;
            }
            EditThreadRequest {
                archived: Some(false),
                ..EditThreadRequest::default()
            }
        }
        ThreadEdit::Lock => lock(true)?,
        ThreadEdit::Unlock => lock(false)?,
    };
    (request != EditThreadRequest::default()).then_some(request)
}

const fn level_flag(level: ThreadNotifyLevel) -> ThreadMemberFlags {
    match level {
        ThreadNotifyLevel::AllMessages => ThreadMemberFlags::ALL_MESSAGES,
        ThreadNotifyLevel::OnlyMentions => ThreadMemberFlags::ONLY_MENTIONS,
        ThreadNotifyLevel::NoMessages => ThreadMemberFlags::NO_MESSAGES,
    }
}

/// `getThreadNotificationSetting`: `None` is "Default" (the parent's setting).
fn level_of(flags: u32) -> Option<ThreadNotifyLevel> {
    let flags = ThreadMemberFlags::from_bits_retain(flags);
    if flags.contains(ThreadMemberFlags::ALL_MESSAGES) {
        Some(ThreadNotifyLevel::AllMessages)
    } else if flags.contains(ThreadMemberFlags::ONLY_MENTIONS) {
        Some(ThreadNotifyLevel::OnlyMentions)
    } else if flags.contains(ThreadMemberFlags::NO_MESSAGES) {
        Some(ThreadNotifyLevel::NoMessages)
    } else {
        None
    }
}

impl ThreadAdmin {
    pub(crate) fn reduce(
        &mut self,
        confirm: &mut Option<Confirm>,
        threads: &Threads,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => self.on_user(confirm, threads, action, ctx, effects),
            CoreEvent::Api(result) => self.on_result(result, ctx, effects),
            CoreEvent::Gateway(GatewayEvent::MessageCreate(message)) => {
                self.fetch_starter(message, ctx.messages, effects);
            }
            CoreEvent::Timer(id) => {
                if let Some(browser) = &mut self.browser
                    && browser.search_timer == Some(*id)
                {
                    browser.search_timer = None;
                    let offset = browser.search_offset;
                    browser.send_search(offset, effects);
                }
            }
            CoreEvent::EffectFailed { id, error } => self.on_failed(*id, error),
            _ => {}
        }
        // A dialog about a thread that is gone closes.
        let gone = match confirm {
            Some(Confirm::DeleteThread { thread_id } | Confirm::LeaveThread { thread_id }) => {
                !threads.by_id.contains_key(thread_id)
            }
            _ => false,
        };
        if gone {
            *confirm = None;
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one arm per thread action, each a few lines"
    )]
    fn on_user(
        &mut self,
        confirm: &mut Option<Confirm>,
        threads: &Threads,
        action: &UserAction,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let me = ctx.me.id;
        let find = |thread_id: Snowflake| lookup(threads, ctx.channels, ctx.guilds, me, thread_id);
        match action {
            UserAction::OpenThreadBrowser(parent) => {
                let opens = ctx.channels.by_id.get(parent).is_some_and(|channel| {
                    is_browser_parent(channel)
                        && channel
                            .guild_id
                            .is_some_and(|guild| threads.enabled.contains(&guild))
                });
                self.browser = opens.then(|| ThreadBrowserState::new(*parent));
            }
            UserAction::CloseThreadBrowser => self.browser = None,
            UserAction::ThreadBrowser(action) => self.on_browser(action, ctx, effects),
            UserAction::EditThread { thread_id, edit } => {
                let Some((thread, _, actor)) = find(*thread_id) else {
                    return;
                };
                let Some(request) = patch_of(edit, &actor) else {
                    return;
                };
                if !actor.can_patch(&request, thread.flags) {
                    tracing::debug!(thread = %thread_id, "not editing the thread: not allowed");
                    return;
                }
                self.request(
                    effects,
                    Request::Other,
                    ApiRequest::EditThread {
                        thread_id: *thread_id,
                        request,
                    },
                );
            }
            UserAction::DeleteThread {
                thread_id,
                confirmed,
            } => {
                let Some((_, _, actor)) = find(*thread_id) else {
                    return;
                };
                if !actor.moderator {
                    tracing::debug!(thread = %thread_id, "not deleting the thread: MANAGE_THREADS only");
                    return;
                }
                if *confirmed {
                    *confirm = None;
                    self.request(
                        effects,
                        Request::Delete,
                        ApiRequest::DeleteChannel { id: *thread_id },
                    );
                } else {
                    *confirm = Some(Confirm::DeleteThread {
                        thread_id: *thread_id,
                    });
                }
            }
            UserAction::JoinThread(thread_id) => {
                let Some((_, _, actor)) = find(*thread_id) else {
                    return;
                };
                if actor.member || !actor.can_join() {
                    tracing::debug!(thread = %thread_id, "not joining the thread");
                    return;
                }
                self.request(
                    effects,
                    Request::Other,
                    ApiRequest::JoinThread {
                        thread_id: *thread_id,
                    },
                );
            }
            UserAction::LeaveThread {
                thread_id,
                confirmed,
            } => {
                let Some((_, _, actor)) = find(*thread_id) else {
                    return;
                };
                if !actor.can_leave() {
                    tracing::debug!(thread = %thread_id, "not leaving the thread");
                    return;
                }
                if actor.private && !*confirmed {
                    *confirm = Some(Confirm::LeaveThread {
                        thread_id: *thread_id,
                    });
                    return;
                }
                if matches!(confirm, Some(Confirm::LeaveThread { .. })) {
                    *confirm = None;
                }
                self.request(
                    effects,
                    Request::Other,
                    ApiRequest::LeaveThread {
                        thread_id: *thread_id,
                    },
                );
            }
            UserAction::RemoveThreadMember { thread_id, user_id } => {
                let Some((_, _, actor)) = find(*thread_id) else {
                    return;
                };
                if !actor.can_remove() {
                    tracing::debug!(thread = %thread_id, "not removing a thread member: not allowed");
                    return;
                }
                self.request(
                    effects,
                    Request::Other,
                    ApiRequest::RemoveThreadMember {
                        thread_id: *thread_id,
                        user_id: *user_id,
                    },
                );
            }
            UserAction::SetThreadNotifications { thread_id, level } => {
                if !find(*thread_id).is_some_and(|(_, _, actor)| actor.member) {
                    return;
                }
                self.request(
                    effects,
                    Request::Other,
                    ApiRequest::PatchThreadMemberSettings {
                        thread_id: *thread_id,
                        patch: ThreadMemberSettingsPatch {
                            flags: Some(level_flag(*level).bits()),
                            ..ThreadMemberSettingsPatch::default()
                        },
                    },
                );
            }
            UserAction::MuteThread { thread_id, muted } => {
                if !find(*thread_id).is_some_and(|(_, _, actor)| actor.member) {
                    return;
                }
                let patch = if *muted {
                    ThreadMemberSettingsPatch {
                        muted: Some(true),
                        mute_config: Some(None),
                        ..ThreadMemberSettingsPatch::default()
                    }
                } else {
                    ThreadMemberSettingsPatch {
                        muted: Some(false),
                        ..ThreadMemberSettingsPatch::default()
                    }
                };
                self.request(
                    effects,
                    Request::Other,
                    ApiRequest::PatchThreadMemberSettings {
                        thread_id: *thread_id,
                        patch,
                    },
                );
            }
            UserAction::PurgeNotes { confirmed } => {
                // The notes channel's id is the user's (`api/BrandedTypes.ts:168-170`).
                let Some(notes) = ctx
                    .channels
                    .by_id
                    .get(&me)
                    .filter(|channel| channel.r#type == ChannelType::DmPersonalNotes)
                else {
                    tracing::debug!("no personal notes to purge");
                    return;
                };
                if *confirmed {
                    *confirm = None;
                    self.request(
                        effects,
                        Request::Purge,
                        ApiRequest::PurgeNotes {
                            channel_id: notes.id,
                        },
                    );
                } else {
                    *confirm = Some(Confirm::PurgeNotes {
                        channel_id: notes.id,
                    });
                }
            }
            UserAction::CloseConfirm
                if matches!(
                    confirm,
                    Some(
                        Confirm::DeleteThread { .. }
                            | Confirm::LeaveThread { .. }
                            | Confirm::PurgeNotes { .. }
                    )
                ) =>
            {
                *confirm = None;
            }
            _ => {}
        }
    }

    fn request(&mut self, effects: &mut Effects<'_>, kind: Request, request: ApiRequest) {
        let id = effects.api(request);
        self.requests.insert(id, kind);
    }

    fn on_browser(
        &mut self,
        action: &ThreadBrowserAction,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        match action {
            ThreadBrowserAction::Tab(tab) => {
                if *tab == browser.tab {
                    return;
                }
                let private_allowed = ctx
                    .channels
                    .by_id
                    .get(&browser.parent)
                    .is_some_and(|parent| private_tab(ctx.guilds, ctx.me.id, parent));
                if *tab == BrowserTab::ArchivedPrivate && !private_allowed {
                    tracing::debug!("no archived private threads without MANAGE_THREADS");
                    return;
                }
                browser.tab = *tab;
                browser.archived.clear();
                browser.archived_more = false;
                browser.archived_loading = false;
                browser.archived_failed = false;
                browser.archived_request = None;
                if browser.searching().is_some() {
                    browser.restart_search(effects);
                } else {
                    browser.fetch_archived(false, effects);
                }
            }
            ThreadBrowserAction::Search(query) => {
                let query: String = query.chars().take(SEARCH_NAME_MAX_CHARS).collect();
                if query.trim() == browser.query.trim() {
                    browser.query = query;
                    return;
                }
                browser.query = query;
                browser.restart_search(effects);
            }
            ThreadBrowserAction::LoadMore => {
                if browser.searching().is_some() {
                    let next = match (&browser.search, &browser.search_sent) {
                        (BrowserSearch::Done { has_more: true, .. }, Some(sent))
                            if !browser.search_in_flight =>
                        {
                            sent.offset + u32::from(THREAD_SEARCH_LIMIT_MAX)
                        }
                        _ => return,
                    };
                    browser.send_search(next, effects);
                } else if browser.archived_more {
                    browser.fetch_archived(true, effects);
                }
            }
        }
    }

    fn on_result(&mut self, result: &ApiResult, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        match result {
            ApiResult::ThreadSearch {
                channel_id,
                query,
                response,
            } => {
                if let Some(browser) = &mut self.browser
                    && browser.parent == *channel_id
                {
                    browser.on_search(query, response, effects);
                }
            }
            ApiResult::ArchivedThreads {
                channel_id,
                kind,
                page,
            } => {
                let Some(browser) = &mut self.browser else {
                    return;
                };
                if browser.parent != *channel_id
                    || browser.kind() != Some(*kind)
                    || browser.archived_request.is_none()
                {
                    return;
                }
                browser.archived_request = None;
                browser.archived_loading = false;
                browser.archived_more = page.has_more;
                browser.archived.extend(
                    page.threads
                        .iter()
                        .map(|thread| with_member(thread, &page.members))
                        .filter(|thread| {
                            is_archived(thread) && thread.parent_id == Some(*channel_id)
                        }),
                );
            }
            ApiResult::Messages { items, .. } => {
                for message in items {
                    self.fetch_starter(message, ctx.messages, effects);
                }
            }
            ApiResult::MessagesAround {
                channel_id,
                around,
                items,
            } => {
                for message in items {
                    self.fetch_starter(message, ctx.messages, effects);
                }
                if matches!(self.starters.get(around), Some(Starter::Loading(_))) {
                    let found = items
                        .iter()
                        .find(|message| message.id == *around && message.channel_id == *channel_id);
                    self.starters.insert(
                        *around,
                        found.map_or(Starter::Gone, |message| {
                            Starter::Found(Box::new(message.clone()))
                        }),
                    );
                }
            }
            // The results carry no effect id: they are matched to their request by kind.
            ApiResult::NotesPurged(purged) => {
                self.requests.retain(|_, kind| *kind != Request::Purge);
                self.toast = Some(purge_toast(purged.deleted_count));
            }
            ApiResult::ThreadEdited(_)
            | ApiResult::ThreadJoined { .. }
            | ApiResult::ThreadLeft { .. }
            | ApiResult::ThreadMemberRemoved { .. }
            | ApiResult::ThreadMemberSettingsPatched { .. } => {
                let done = self
                    .requests
                    .iter()
                    .find(|(_, kind)| **kind == Request::Other)
                    .map(|(id, _)| *id);
                if let Some(id) = done {
                    self.requests.remove(&id);
                }
            }
            ApiResult::ChannelDeleted { .. }
                if self.requests.values().any(|kind| *kind == Request::Delete) =>
            {
                self.requests.retain(|_, kind| *kind != Request::Delete);
                self.toast = Some(THREAD_DELETED.to_owned());
            }
            _ => {}
        }
    }

    fn on_failed(&mut self, id: EffectId, error: &CoreError) {
        if let Some(browser) = &mut self.browser {
            if browser.archived_request == Some(id) {
                browser.archived_request = None;
                browser.archived_loading = false;
                browser.archived_failed = true;
            }
            if browser.search_request == Some(id) {
                browser.search_request = None;
                browser.search_in_flight = false;
                browser.search = BrowserSearch::Failed;
            }
        }
        let starter = self
            .starters
            .iter()
            .find(|(_, starter)| **starter == Starter::Loading(id))
            .map(|(message, _)| *message);
        if let Some(message) = starter {
            // A starter the server no longer has is deleted; any other failure is tried
            // again when the starter message shows up again.
            if matches!(
                error,
                CoreError::Http {
                    status: 403 | 404,
                    ..
                }
            ) {
                self.starters.insert(message, Starter::Gone);
            } else {
                self.starters.remove(&message);
            }
        }
        match self.requests.remove(&id) {
            Some(Request::Purge) => self.toast = Some(PURGE_FAILED.to_owned()),
            Some(Request::Delete | Request::Other) => {
                let detail = match error {
                    CoreError::Http { message, .. } if !message.is_empty() => message.clone(),
                    other => other.to_string(),
                };
                self.toast = Some(format!("Something went wrong: {detail}"));
            }
            None => {}
        }
    }

    /// A `THREAD_STARTER_MESSAGE` whose parent message the store does not have: that message
    /// is fetched once from the parent (`MessageReferences.getMessageReference`).
    fn fetch_starter(&mut self, message: &Message, messages: &Messages, effects: &mut Effects<'_>) {
        if message.r#type != MessageType::ThreadStarterMessage
            || message.referenced_message.is_some()
        {
            return;
        }
        let Some(reference) = &message.message_reference else {
            return;
        };
        let Some(target) = reference.message_id else {
            return;
        };
        if self.starters.contains_key(&target)
            || loaded(messages, reference.channel_id, target).is_some()
        {
            return;
        }
        let id = effects.api(ApiRequest::FetchMessages {
            channel_id: reference.channel_id,
            before: None,
            around: Some(target),
            limit: 1,
        });
        self.starters.insert(target, Starter::Loading(id));
    }
}

/// A sent message the store has.
fn loaded(messages: &Messages, channel_id: Snowflake, message_id: Snowflake) -> Option<&Message> {
    messages
        .by_channel
        .get(&channel_id)?
        .items
        .get(&message_id)
        .filter(|record| record.state == MessageState::Sent)
        .map(|record| &record.message)
}

/// "Archived private threads" is a tab of text channels for moderators (spec §18.2.5).
fn private_tab(guilds: &Guilds, me: Snowflake, parent: &Channel) -> bool {
    parent.r#type == ChannelType::GuildText
        && guilds
            .permissions_in(me, parent)
            .contains(Permissions::MANAGE_THREADS)
}

// Selectors.

/// The full view's header of a thread (`ChannelHeader.tsx`, `ThreadHeaderButtons.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadHeaderModel {
    /// `ThreadParentCrumb`: the parent's id, name and icon.
    pub parent: Option<(Snowflake, String, ChannelIcon)>,
    pub name: String,
    /// The bell is crossed out.
    pub muted: bool,
    /// The user is in the thread: the notification button shows.
    pub joined: bool,
    /// "Threads" opens the thread browser of the parent.
    pub browser: bool,
    /// "Thread members".
    pub members: bool,
    /// The thread is a forum or media post.
    pub is_post: bool,
}

/// The header of `thread_id`, when it is a thread the store knows.
#[must_use]
pub fn thread_header(app: &App, thread_id: Snowflake) -> Option<ThreadHeaderModel> {
    let thread = app.chat.threads.by_id.get(&thread_id)?;
    let parent = thread
        .parent_id
        .and_then(|parent| app.channels.by_id.get(&parent));
    let enabled = thread
        .guild_id
        .is_some_and(|guild| app.chat.threads.enabled.contains(&guild));
    Some(ThreadHeaderModel {
        parent: parent.map(|parent| {
            (
                parent.id,
                parent.name.clone().unwrap_or_default(),
                row_icon(app, parent),
            )
        }),
        name: thread.name.clone().unwrap_or_default(),
        muted: thread.member.as_ref().is_some_and(|member| member.muted),
        joined: thread.member.is_some(),
        browser: enabled && parent.is_some_and(is_browser_parent),
        members: true,
        is_post: parent.is_some_and(is_post_parent),
    })
}

/// A notice above a thread's composer (`ThreadComposerArea.tsx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadNotice {
    /// Locked, and the user is no moderator: no composer.
    Locked,
    /// Closed (archived): sending opens it again.
    Closed,
    /// Not in the thread: "Join thread".
    Join,
}

impl ThreadNotice {
    /// The notice's text.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Locked => "This thread is locked. Only moderators can send messages.",
            Self::Closed => "This thread is closed. Sending a message will open it again.",
            Self::Join => {
                "Join this thread to follow it in your channel list and get notifications."
            }
        }
    }

    /// The notice replaces the composer.
    #[must_use]
    pub const fn hides_composer(self) -> bool {
        matches!(self, Self::Locked)
    }
}

/// The notice above the composer of `thread_id`, if any.
#[must_use]
pub fn thread_composer_notice(app: &App, thread_id: Snowflake) -> Option<ThreadNotice> {
    let me = app.session.user()?;
    let (thread, parent, actor) = lookup(
        &app.chat.threads,
        &app.channels,
        &app.guilds,
        me.id,
        thread_id,
    )?;
    if actor.locked && !actor.can_send() {
        return Some(ThreadNotice::Locked);
    }
    if actor.archived {
        return Some(ThreadNotice::Closed);
    }
    (!is_post_parent(parent) && thread.member.is_none() && actor.can_join())
        .then_some(ThreadNotice::Join)
}

/// What keeps the user from editing their messages in `thread_id` (`threadEditDenial`);
/// `None` too for a channel that is no thread.
pub(super) fn edit_block(
    threads: &Threads,
    channels: &Channels,
    guilds: &Guilds,
    me: Snowflake,
    thread_id: Snowflake,
) -> Option<ActionBlock> {
    let (_, parent, actor) = lookup(threads, channels, guilds, me, thread_id)?;
    let post = is_post_parent(parent);
    if !actor.can_send() {
        return Some(ActionBlock::ThreadLocked { post });
    }
    actor.archived.then_some(ActionBlock::ThreadClosed { post })
}

/// What a `THREAD_STARTER_MESSAGE` shows (`ThreadStarterMessage`).
#[derive(Clone, Debug, PartialEq)]
pub enum StarterModel {
    /// The parent's message, in full.
    Message(Box<Message>),
    /// "Original message was deleted."
    Deleted,
    /// Being fetched.
    Loading,
}

/// The starter of a thread, for a message of type 21; `None` for any other message.
#[must_use]
pub fn thread_starter(app: &App, message: &Message) -> Option<StarterModel> {
    if message.r#type != MessageType::ThreadStarterMessage {
        return None;
    }
    let Some((channel_id, Some(target))) = message
        .message_reference
        .as_ref()
        .map(|reference| (reference.channel_id, reference.message_id))
    else {
        return Some(StarterModel::Deleted);
    };
    match &message.referenced_message {
        Some(Some(referenced)) => return Some(StarterModel::Message(referenced.clone())),
        Some(None) => return Some(StarterModel::Deleted),
        None => {}
    }
    if let Some(found) = loaded(&app.messages, channel_id, target) {
        return Some(StarterModel::Message(Box::new(found.clone())));
    }
    Some(match app.chat.thread_admin.starters.get(&target) {
        Some(Starter::Found(found)) => StarterModel::Message(found.clone()),
        Some(Starter::Gone) => StarterModel::Deleted,
        Some(Starter::Loading(_)) | None => StarterModel::Loading,
    })
}

/// `ThreadWelcomeSection`: the top of a thread's messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WelcomeModel {
    /// `Chats` for a thread, the forum's icon for a post.
    pub icon: ChannelIcon,
    pub name: String,
    /// "Started by {name}"; never for a post.
    pub started_by: Option<String>,
}

/// The welcome section of `thread_id`.
#[must_use]
pub fn thread_welcome(app: &App, thread_id: Snowflake) -> Option<WelcomeModel> {
    let thread = app.chat.threads.by_id.get(&thread_id)?;
    let forum = thread
        .parent_id
        .and_then(|parent| app.channels.by_id.get(&parent))
        .filter(|parent| is_post_parent(parent));
    Some(WelcomeModel {
        icon: forum.map_or(ChannelIcon::Thread, |forum| row_icon(app, forum)),
        name: thread.name.clone().unwrap_or_default(),
        started_by: if forum.is_some() {
            None
        } else {
            thread
                .owner_id
                .map(|owner| display_name(app, owner, thread.guild_id))
        },
    })
}

/// One row of the thread browser (`ThreadBrowserItem`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserRow {
    pub thread_id: Snowflake,
    pub name: String,
    /// The lock icon of a private thread.
    pub private: bool,
    pub message_count: u32,
    /// The newest message's id (or the thread's), for the relative time.
    pub last_activity: Snowflake,
}

/// What the browser's list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BrowserState {
    Loading,
    Ready,
    /// "There are no threads".
    Empty,
    /// "No threads match".
    EmptySearch,
    /// The server is building its search index.
    Indexing,
    /// "Couldn't search threads. Try again later." (search), or the archived list failed.
    Failed,
}

/// The thread browser (`ThreadBrowser.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadBrowserModel {
    pub parent: Snowflake,
    pub tabs: Vec<BrowserTab>,
    pub tab: BrowserTab,
    pub query: String,
    /// "Joined threads" (the active tab only).
    pub joined: Vec<BrowserRow>,
    /// "Other threads" on the active tab; every row of the archived tabs and of a search.
    pub other: Vec<BrowserRow>,
    pub state: BrowserState,
    /// "Load more".
    pub can_load_more: bool,
    /// "Create thread".
    pub can_create: bool,
}

fn last_activity(thread: &Channel) -> Snowflake {
    thread.last_message_id.unwrap_or(thread.id)
}

fn row(app: &App, thread: &Channel) -> BrowserRow {
    // The store's copy is newer than a page's.
    let thread = app.chat.threads.by_id.get(&thread.id).unwrap_or(thread);
    BrowserRow {
        thread_id: thread.id,
        name: thread.name.clone().unwrap_or_default(),
        private: is_private(thread),
        message_count: thread.message_count.unwrap_or(0),
        last_activity: last_activity(thread),
    }
}

/// The open thread browser, if any.
#[must_use]
pub fn thread_browser(app: &App) -> Option<ThreadBrowserModel> {
    let me = app.session.user()?;
    let browser = app.chat.thread_admin.browser.as_ref()?;
    let parent = app.channels.by_id.get(&browser.parent)?;
    let mut tabs = vec![BrowserTab::Active, BrowserTab::Archived];
    if private_tab(&app.guilds, me.id, parent) {
        tabs.push(BrowserTab::ArchivedPrivate);
    }
    let mut joined = Vec::new();
    let mut other = Vec::new();
    let (state, can_load_more) = if browser.searching().is_some() {
        match &browser.search {
            BrowserSearch::Idle | BrowserSearch::Loading => (BrowserState::Loading, false),
            BrowserSearch::Indexing => (BrowserState::Indexing, false),
            BrowserSearch::Failed => (BrowserState::Failed, false),
            BrowserSearch::Done { threads, has_more } => {
                other.extend(threads.iter().map(|thread| row(app, thread)));
                let state = if other.is_empty() {
                    BrowserState::EmptySearch
                } else {
                    BrowserState::Ready
                };
                (state, *has_more && !browser.search_in_flight)
            }
        }
    } else if browser.tab == BrowserTab::Active {
        let threads = &app.chat.threads;
        let mut active: Vec<&Channel> = threads
            .by_parent
            .get(&parent.id)
            .into_iter()
            .flatten()
            .filter_map(|id| threads.by_id.get(id))
            .filter(|thread| {
                !is_archived(thread) && Actor::of(&app.guilds, me.id, thread, parent).can_view()
            })
            .collect();
        active.sort_by_key(|thread| std::cmp::Reverse(last_activity(thread)));
        for thread in active {
            if thread.member.is_some() {
                joined.push(row(app, thread));
            } else {
                other.push(row(app, thread));
            }
        }
        let state = if joined.is_empty() && other.is_empty() {
            BrowserState::Empty
        } else {
            BrowserState::Ready
        };
        (state, false)
    } else {
        other.extend(browser.archived.iter().map(|thread| row(app, thread)));
        let state = match (
            other.is_empty(),
            browser.archived_loading,
            browser.archived_failed,
        ) {
            (true, true, _) => BrowserState::Loading,
            (true, false, true) => BrowserState::Failed,
            (true, false, false) => BrowserState::Empty,
            (false, ..) => BrowserState::Ready,
        };
        (state, browser.archived_more && !browser.archived_loading)
    };
    Some(ThreadBrowserModel {
        parent: parent.id,
        tabs,
        tab: browser.tab,
        query: browser.query.clone(),
        joined,
        other,
        state,
        can_load_more,
        can_create: can_create_thread(app, parent.id),
    })
}

/// What one item of the thread menu does (`useThreadMenuData.tsx`). The UI renders its label
/// and icon and maps a click to the matching [`UserAction`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThreadMenuAction {
    /// "Mark as read".
    MarkAsRead,
    /// "Open thread" (the side panel).
    Open,
    /// "Open in full view".
    OpenFullView,
    Mute,
    Unmute,
    /// "Notification settings": a submenu of "Default" (`None`), "All messages", "Only
    /// @mentions" and "Nothing", with the current one selected.
    Notifications(Option<ThreadNotifyLevel>),
    /// "Edit thread": the settings modal.
    Edit,
    /// "Close thread".
    Close,
    /// "Open thread again".
    Reopen,
    Lock,
    Unlock,
    Join,
    Leave,
    /// "Delete thread" (asks first).
    Delete,
    /// "Copy link" ([`thread_link`]).
    CopyLink,
    /// "Copy thread ID".
    CopyId,
}

/// One item of the thread menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MenuItem {
    pub action: ThreadMenuAction,
    /// Drawn in red.
    pub danger: bool,
    /// Items of one group sit between the same separators; groups count up from 0.
    pub group: u8,
}

/// The thread menu of `thread_id` with the original's items and rules. "Delete my messages"
/// and the developer-mode "Debug thread" are not built; "Copy thread ID" is always there,
/// as this client has no developer mode.
#[must_use]
pub fn thread_menu(app: &App, thread_id: Snowflake) -> Vec<MenuItem> {
    use ThreadMenuAction as A;
    let Some(me) = app.session.user() else {
        return Vec::new();
    };
    let Some((thread, _, actor)) = lookup(
        &app.chat.threads,
        &app.channels,
        &app.guilds,
        me.id,
        thread_id,
    ) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut push = |group: u8, action: ThreadMenuAction, danger: bool| {
        items.push(MenuItem {
            action,
            danger,
            group,
        });
    };
    if has_unread_messages(app, thread_id) || mention_count(app, thread_id) > 0 {
        push(0, A::MarkAsRead, false);
    }
    let selected = app.ui.selected_channel == Some(thread_id);
    if !selected && app.chat.threads.open_panel != Some(thread_id) {
        push(1, A::Open, false);
    }
    if !selected {
        push(1, A::OpenFullView, false);
    }
    if let Some(member) = &thread.member {
        push(2, if member.muted { A::Unmute } else { A::Mute }, false);
        push(2, A::Notifications(level_of(member.flags)), false);
    }
    let rename = EditThreadRequest {
        name: thread.name.clone(),
        ..EditThreadRequest::default()
    };
    if actor.can_patch(&rename, thread.flags) {
        push(3, A::Edit, false);
    }
    let close = EditThreadRequest {
        archived: Some(true),
        ..EditThreadRequest::default()
    };
    if actor.archived {
        if actor.can_unarchive() {
            push(3, A::Reopen, false);
        }
    } else if actor.can_patch(&close, thread.flags) {
        push(3, A::Close, false);
    }
    if actor.moderator {
        push(3, if actor.locked { A::Unlock } else { A::Lock }, false);
    }
    if !actor.member && actor.can_join() {
        push(3, A::Join, false);
    }
    if actor.member && actor.can_leave() {
        push(3, A::Leave, actor.private);
    }
    if actor.moderator {
        push(3, A::Delete, true);
    }
    push(4, A::CopyLink, false);
    push(4, A::CopyId, false);
    items
}

/// The link "Copy link" copies: `{webapp}/channels/{guild}/{thread}` (`buildChannelLink`).
#[must_use]
pub fn thread_link(app: &App, thread_id: Snowflake) -> Option<String> {
    let thread = app.chat.threads.by_id.get(&thread_id)?;
    let guild = thread.guild_id?;
    let base = app
        .session
        .endpoints
        .as_ref()
        .map_or(app.session.instance.as_str(), |endpoints| {
            endpoints.webapp.as_str()
        })
        .trim_end_matches('/');
    Some(format!("{base}/channels/{guild}/{thread_id}"))
}

/// One member of a thread's member list (`ThreadMembersList`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    pub user_id: Snowflake,
    pub name: String,
    pub status: UserStatus,
    pub mobile: bool,
    /// The guild's owner (the crown).
    pub owner: bool,
    /// "Remove from thread" is offered (not for the user themselves).
    pub removable: bool,
}

/// The members of `thread_id` from its last `THREAD_MEMBER_LIST_UPDATE`, by name; empty
/// until one came.
#[must_use]
pub fn thread_members(app: &App, thread_id: Snowflake) -> Vec<MemberRow> {
    let Some(me) = app.session.user() else {
        return Vec::new();
    };
    let Some(entries) = app.chat.threads.member_lists.get(&thread_id) else {
        return Vec::new();
    };
    let Some((thread, _, actor)) = lookup(
        &app.chat.threads,
        &app.channels,
        &app.guilds,
        me.id,
        thread_id,
    ) else {
        return Vec::new();
    };
    let guild_owner = thread
        .guild_id
        .and_then(|guild| app.guilds.by_id.get(&guild))
        .map(|record| record.guild.owner_id);
    let mut rows: Vec<MemberRow> = entries
        .iter()
        .map(|entry| MemberRow {
            user_id: entry.user_id,
            name: member_name(app, entry, thread.guild_id),
            status: entry
                .presence
                .as_ref()
                .map_or(UserStatus::Offline, |presence| presence.status.clone()),
            mobile: entry
                .presence
                .as_ref()
                .is_some_and(|presence| presence.mobile),
            owner: guild_owner == Some(entry.user_id),
            removable: actor.can_remove() && entry.user_id != me.id,
        })
        .collect();
    rows.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.user_id.cmp(&b.user_id))
    });
    rows
}

/// The nickname or name the list entry carries, else what the store knows.
fn member_name(app: &App, entry: &ThreadMemberListEntry, guild: Option<Snowflake>) -> String {
    let carried = entry.member.as_ref().and_then(|member| {
        let user = member.user.full();
        [
            member.nick.as_deref(),
            user.and_then(|user| user.global_name.as_deref()),
            user.map(|user| user.username.as_str()),
        ]
        .into_iter()
        .flatten()
        .find(|name| !name.is_empty())
        .map(str::to_owned)
    });
    carried.unwrap_or_else(|| display_name(app, entry.user_id, guild))
}
