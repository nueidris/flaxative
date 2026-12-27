//! Threads (Text chat spec §6.2 "Threads", scope of §17 Q4): which guilds have them, the
//! threads the user can see, the side panel and creating a thread.
//!
//! A guild has threads when its `READY` / `GUILD_CREATE` snapshot carries the `threads` key
//! (`fluxer_app/src/features/threads/state/ThreadGuilds.ts:63`). The THREAD_* events keep the
//! list as `ChannelThreads.ts` does. A thread is a channel: [`App::apply`](crate::App::apply)
//! mirrors [`Threads::by_id`] into [`Channels`] after every change, so its messages load,
//! arrive and are sent like any channel's, with the composer keyed by the thread's id.
//!
//! Text chat 38 (spec §18.1, §18.4): the gateway tells a session only about the threads the
//! user joined, until it subscribes the guild with op 14 `threads: true`
//! (`ThreadSubscriptions.ts:38-125`): this module does so for the selected thread-enabled
//! guild, again after every `READY`, and sends `threads: false` when that guild stops having
//! threads. A thread the store does not know (from a search result, a link, an archived
//! thread, a forum card) is fetched with [`ApiRequest::FetchChannel`] and opens, in the side
//! panel or as the selected channel ([`ThreadOpenMode`]), once it is in the store.

use std::collections::{BTreeMap, HashMap, HashSet};

use fluxer_proto::gateway::{
    GuildReadyData, GuildSubscription, LazyRequest, ThreadMemberListEntry, ThreadMemberListUpdate,
};
use fluxer_proto::models::{
    MessageThread, ThreadCreate, ThreadCreateFromMessage, ThreadMember, ThreadSearchResponse,
};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, Message, Permissions, Snowflake, ThreadListSync,
    ThreadMembersUpdate,
};

use super::port::{FileDialog, FilePurpose, FileRef, FilesPicked, ThreadOpenMode, UploadEvent};
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::channels::Channels;
use crate::effect::{ApiRequest, Effect};
use crate::event::{ApiResult, CoreEvent, GatewayState, UserAction};
use crate::guilds::Guilds;
use crate::ids::EffectId;
use crate::selectors::members::display_name;
use crate::selectors::{TimelineItem, can_view, timeline};

/// Longest thread name the server takes (`THREAD_NAME_MAX_LENGTH`,
/// `packages/constants/src/ThreadConstants.ts:123`), in UTF-16 code units.
pub const THREAD_NAME_MAX_LENGTH: usize = 100;

/// The threads the client knows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Threads {
    /// Guilds whose `READY` entry has the `threads` key.
    pub enabled: HashSet<Snowflake>,
    /// Every thread the client knows, with the user's own membership in `member`.
    pub by_id: HashMap<Snowflake, Channel>,
    /// Thread ids by parent channel, oldest first.
    pub by_parent: HashMap<Snowflake, Vec<Snowflake>>,
    /// The thread shown in the side panel.
    pub open_panel: Option<Snowflake>,
    /// A thread the store did not know, being fetched to be opened this way (Text chat 38).
    pub pending_open: Option<(Snowflake, ThreadOpenMode)>,
    /// The thread whose members popout is open: its member list is subscribed with op 14
    /// `thread_member_lists` (`UserAction::ThreadMembers`, Text chat 44).
    pub members_open: Option<Snowflake>,
    /// The member list of each thread named in op 14 `thread_member_lists`, as its last
    /// `THREAD_MEMBER_LIST_UPDATE` gave it (Text chat 40, `ThreadRoster.handleListUpdate`).
    pub member_lists: HashMap<Snowflake, Vec<ThreadMemberListEntry>>,
    /// The `FetchChannel` of `pending_open`.
    pending_fetch: Option<EffectId>,
    /// What op 14 said about threads in this gateway session.
    subscription: ThreadSubscription,
    /// Selections and panels to open once this event is through (`take_follow_ups`).
    follow_ups: Vec<FollowUp>,
    /// The create request on its way, its parent channel and the first message to send into
    /// the new thread once it is created (`sendThreadStarter`, #392).
    pending_starter: Option<(EffectId, Snowflake, ThreadStarter)>,
    /// The files picked for the create pane's starter message and the channel the thread is
    /// started in (the original's `thread-create:{parent}` draft, #392): kept until the
    /// thread is created, so a failed create keeps them.
    starter_files: Option<(Snowflake, Vec<FileRef>)>,
    /// `by_id` changed since [`Channels`] last mirrored it.
    changed: bool,
}

/// What this gateway session was told about threads (`ThreadSubscriptions.ts`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ThreadSubscription {
    /// A gateway session is up.
    live: bool,
    /// The guild subscribed with `threads: true` and the member lists sent with it; the
    /// original forgets it when another guild is selected, so coming back sends it again.
    sent: Option<(Snowflake, Vec<Snowflake>)>,
    /// The guild selected when this was last looked at.
    last_guild: Option<Snowflake>,
}

/// The first message of a thread, typed in the create pane's composer: sent into the thread
/// once it is created (`ThreadCreatePane.tsx` `handleSubmit`, `sendThreadStarter`, #392).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadStarter {
    pub content: String,
    pub files: Vec<FileRef>,
}

impl ThreadStarter {
    /// Nothing to send.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.content.trim().is_empty() && self.files.is_empty()
    }
}

/// A change for another domain, turned into an event by `Threads::take_follow_ups`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum FollowUp {
    /// Show the thread in the side panel.
    Panel(Snowflake),
    /// Send the starter message into the new thread: through its composer, as a message
    /// typed there (its files uploaded, its text converted).
    Starter {
        thread_id: Snowflake,
        starter: ThreadStarter,
    },
    /// Select the thread (in its guild).
    Select {
        guild_id: Option<Snowflake>,
        thread_id: Snowflake,
    },
}

impl Threads {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::Gateway(event) => self.on_gateway(event, ctx),
            CoreEvent::Api(result) => self.on_result(result, ctx),
            CoreEvent::User(action) => self.on_user(action, ctx, effects),
            CoreEvent::Files(picked) => self.on_files(picked),
            // A forum post created with files (Text chat 39).
            CoreEvent::Upload(UploadEvent::ForumPostDone { created, .. }) => {
                self.upsert(&created.thread, None);
            }
            CoreEvent::EffectFailed { id, .. }
                if self
                    .pending_starter
                    .as_ref()
                    .is_some_and(|(pending, ..)| pending == id) =>
            {
                // The thread was not created: nothing to send (the pane keeps the text).
                self.pending_starter = None;
            }
            CoreEvent::EffectFailed { id, error } if self.pending_fetch == Some(*id) => {
                tracing::debug!(thread = ?self.pending_open.map(|(id, _)| id), %error, "the thread to open could not be fetched");
                self.pending_open = None;
                self.pending_fetch = None;
            }
            _ => {}
        }
        self.sync_subscription(event, ctx, effects);
    }

    /// The events that open a thread fetched by this one, once it is in the store.
    pub(crate) fn take_follow_ups(&mut self) -> Vec<CoreEvent> {
        self.follow_ups
            .drain(..)
            .flat_map(|follow_up| match follow_up {
                FollowUp::Panel(thread_id) => {
                    vec![CoreEvent::User(UserAction::OpenThread(thread_id))]
                }
                FollowUp::Starter { thread_id, starter } => {
                    let mut events = Vec::new();
                    let content = starter.content.trim();
                    if !content.is_empty() {
                        // No typing is announced (`typingEnabled={false}`).
                        events.push(CoreEvent::User(UserAction::DraftEdited {
                            channel_id: thread_id,
                            text: content.to_owned(),
                            cursor: content.len(),
                        }));
                    }
                    if !starter.files.is_empty() {
                        events.push(CoreEvent::User(UserAction::AddFiles {
                            channel_id: thread_id,
                            files: starter.files,
                        }));
                    }
                    events.push(CoreEvent::User(UserAction::SendDraft(thread_id)));
                    events
                }
                FollowUp::Select {
                    guild_id,
                    thread_id,
                } => vec![
                    CoreEvent::User(UserAction::SelectGuild(guild_id)),
                    CoreEvent::User(UserAction::SelectChannel(thread_id)),
                ],
            })
            .collect()
    }

    /// Whether the store knows `id` as a channel or a thread.
    fn knows(&self, id: Snowflake, ctx: &ChatCtx<'_>) -> bool {
        self.by_id.contains_key(&id) || ctx.channels.by_id.contains_key(&id)
    }

    /// Fetches a thread the store does not know, to open it as `mode` when it arrives. A
    /// fetch of the same thread on its way is not repeated; one of another is superseded.
    fn fetch_to_open(&mut self, id: Snowflake, mode: ThreadOpenMode, effects: &mut Effects<'_>) {
        if self.pending_fetch.is_some() && self.pending_open.map(|(pending, _)| pending) == Some(id)
        {
            self.pending_open = Some((id, mode));
            return;
        }
        self.pending_fetch = Some(effects.api(ApiRequest::FetchChannel { id }));
        self.pending_open = Some((id, mode));
    }

    /// The thread becomes the selected channel (the full view): in its guild, out of the
    /// side panel.
    fn open_full(&mut self, id: Snowflake, ctx: &ChatCtx<'_>) {
        if self.open_panel == Some(id) {
            self.open_panel = None;
        }
        let guild_id = self.by_id.get(&id).and_then(|thread| thread.guild_id);
        if ctx.ui.selected_channel == Some(id) && ctx.ui.selected_guild == guild_id {
            return;
        }
        self.follow_ups.push(FollowUp::Select {
            guild_id,
            thread_id: id,
        });
    }

    /// `GET /channels/{id}` answered: a thread enters the store and, when it was fetched to
    /// be opened, opens.
    fn on_fetched(&mut self, channel: &Channel, ctx: &ChatCtx<'_>) {
        let kept = is_thread(channel.r#type) && self.upsert(channel, None);
        let Some((id, mode)) = self.pending_open.filter(|(id, _)| *id == channel.id) else {
            return;
        };
        self.pending_open = None;
        self.pending_fetch = None;
        if !kept {
            tracing::debug!(channel = %id, "the channel fetched to be opened is not a thread of a guild with threads");
            return;
        }
        match mode {
            ThreadOpenMode::Panel => self.follow_ups.push(FollowUp::Panel(id)),
            ThreadOpenMode::Full => self.open_full(id, ctx),
        }
    }

    /// Op 14 for threads, as `ThreadSubscriptions.apply` and `handleActiveGuildsChanged`:
    /// `threads: true` (with the member lists of the open members popout) for the selected
    /// guild when it has threads, once per gateway session and selection; `threads: false`
    /// when the subscribed guild stops having them.
    fn sync_subscription(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let subscription = &mut self.subscription;
        match event {
            CoreEvent::Gateway(GatewayEvent::Ready(_)) => {
                subscription.live = true;
                subscription.sent = None;
            }
            CoreEvent::Gateway(GatewayEvent::Resumed) => subscription.live = true,
            // A guild left or deleted needs no unsubscribing.
            CoreEvent::Gateway(GatewayEvent::GuildDelete {
                id,
                unavailable: false,
            }) if subscription
                .sent
                .as_ref()
                .is_some_and(|(guild, _)| guild == id) =>
            {
                subscription.sent = None;
            }
            CoreEvent::GatewayState(state) if !matches!(state, GatewayState::Ready { .. }) => {
                subscription.live = false;
                subscription.sent = None;
            }
            _ => {}
        }
        let live = subscription.live;
        let send = |effects: &mut Effects<'_>, guild: Snowflake, request: GuildSubscription| {
            effects.push(Effect::SendGateway(
                LazyRequest::guild(guild, request).into_envelope(),
            ));
        };
        if let Some((guild, _)) = subscription.sent.clone()
            && !self.enabled.contains(&guild)
        {
            subscription.sent = None;
            send(
                effects,
                guild,
                GuildSubscription {
                    threads: Some(false),
                    thread_member_lists: Some(Vec::new()),
                    ..GuildSubscription::default()
                },
            );
        }
        // The UI state is the one from before this event: a guild selection is read from
        // the action itself.
        let selected = match event {
            CoreEvent::User(UserAction::SelectGuild(guild)) => *guild,
            _ => ctx.ui.selected_guild,
        };
        if selected != subscription.last_guild {
            subscription.last_guild = selected;
            if let Some((guild, lists)) = subscription.sent.take()
                && !lists.is_empty()
                && live
            {
                send(
                    effects,
                    guild,
                    GuildSubscription {
                        thread_member_lists: Some(Vec::new()),
                        ..GuildSubscription::default()
                    },
                );
            }
        }
        let Some(guild) = selected.filter(|guild| live && self.enabled.contains(guild)) else {
            return;
        };
        let lists: Vec<Snowflake> = self
            .members_open
            .filter(|thread| {
                self.by_id
                    .get(thread)
                    .is_some_and(|thread| thread.guild_id == Some(guild))
            })
            .into_iter()
            .collect();
        if subscription.sent.as_ref() == Some(&(guild, lists.clone())) {
            return;
        }
        send(
            effects,
            guild,
            GuildSubscription {
                threads: Some(true),
                thread_member_lists: Some(lists.clone()),
                ..GuildSubscription::default()
            },
        );
        subscription.sent = Some((guild, lists));
    }

    /// Whether [`Channels`] has to mirror `by_id` again; clears the flag.
    pub(crate) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    fn on_gateway(&mut self, event: &GatewayEvent, ctx: &ChatCtx<'_>) {
        match event {
            GatewayEvent::Ready(ready) => {
                // `Channels` starts over on `READY`: so do the threads.
                self.enabled.clear();
                self.by_id.clear();
                self.by_parent.clear();
                self.member_lists.clear();
                self.changed = true;
                for guild in &ready.guilds {
                    self.on_guild(guild);
                }
                if self
                    .open_panel
                    .is_some_and(|open| !self.by_id.contains_key(&open))
                {
                    self.open_panel = None;
                }
            }
            GatewayEvent::GuildCreate(guild) | GatewayEvent::GuildSync(guild) => {
                // `Channels` drops the guild's channels, threads included: they come back
                // with the next mirroring.
                self.changed = true;
                self.on_guild(guild);
            }
            GatewayEvent::GuildDelete { id, unavailable } => {
                // An outage keeps what is known, as `Channels` does.
                if !*unavailable {
                    self.enabled.remove(id);
                    self.purge_guild(*id);
                }
            }
            GatewayEvent::ThreadCreate(thread) | GatewayEvent::ThreadUpdate(thread) => {
                self.upsert(thread, None);
            }
            GatewayEvent::ThreadDelete { id, .. } => self.remove(*id),
            GatewayEvent::ThreadListSync(sync) => self.on_list_sync(sync),
            GatewayEvent::ThreadMemberUpdate(member) => self.on_member_update(member, ctx),
            GatewayEvent::ThreadMembersUpdate(update) => self.on_members_update(update, ctx),
            GatewayEvent::ThreadMemberListUpdate(update) => self.on_member_list(update),
            GatewayEvent::ChannelDelete(channel) => {
                let mut gone: Vec<Snowflake> =
                    self.by_parent.get(&channel.id).cloned().unwrap_or_default();
                if self.by_id.contains_key(&channel.id) {
                    gone.push(channel.id);
                }
                for id in gone {
                    self.remove(id);
                }
            }
            GatewayEvent::MessageCreate(message) => {
                if let Some(thread) = self.by_id.get_mut(&message.channel_id)
                    && thread.last_message_id < Some(message.id)
                {
                    thread.last_message_id = Some(message.id);
                    self.changed = true;
                }
                self.ingest_message_thread(message, ctx.channels);
            }
            _ => {}
        }
    }

    fn on_result(&mut self, result: &ApiResult, ctx: &ChatCtx<'_>) {
        match result {
            ApiResult::Messages { items, .. } => {
                for message in items {
                    self.ingest_message_thread(message, ctx.channels);
                }
            }
            ApiResult::ThreadCreated(thread) => {
                if self.upsert(thread, None) {
                    self.open_panel = Some(thread.id);
                }
                if self
                    .pending_starter
                    .as_ref()
                    .is_some_and(|(_, parent, _)| thread.parent_id == Some(*parent))
                    && let Some((_, _, starter)) = self.pending_starter.take()
                {
                    if self
                        .starter_files
                        .as_ref()
                        .is_some_and(|(parent, _)| thread.parent_id == Some(*parent))
                    {
                        self.starter_files = None;
                    }
                    self.follow_ups.push(FollowUp::Starter {
                        thread_id: thread.id,
                        starter,
                    });
                }
            }
            ApiResult::ActiveThreads { guild_id, threads } if self.enabled.contains(guild_id) => {
                self.ingest_guild_threads(*guild_id, threads);
            }
            ApiResult::Channel(channel) => self.on_fetched(channel, ctx),
            // Posts and threads listed over REST (Text chat 39): forum cards, search results
            // and archived pages open without being fetched again.
            ApiResult::ForumPostCreated(created) => {
                self.upsert(&created.thread, None);
            }
            ApiResult::ThreadSearch {
                response: ThreadSearchResponse::Results(results),
                ..
            } => self.ingest_listed(&results.threads, &results.members),
            ApiResult::ArchivedThreads { page, .. } => {
                self.ingest_listed(&page.threads, &page.members);
            }
            _ => {}
        }
    }

    /// `ForumPosts.ingestSearch`: each listed thread with the user's membership from the
    /// list's members.
    fn ingest_listed(&mut self, threads: &[Channel], members: &[ThreadMember]) {
        for thread in threads {
            let mut thread = thread.clone();
            if let Some(member) = members.iter().find(|member| member.id == Some(thread.id)) {
                thread.member = Some(member.clone());
            }
            self.upsert(&thread, None);
        }
    }

    fn on_user(&mut self, action: &UserAction, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        match action {
            UserAction::OpenThread(id) => {
                if self.by_id.contains_key(id) {
                    self.open_panel = Some(*id);
                } else {
                    self.fetch_to_open(*id, ThreadOpenMode::Panel, effects);
                }
            }
            UserAction::OpenThreadFull(id) => {
                if self.by_id.contains_key(id) {
                    self.open_full(*id, ctx);
                } else {
                    self.fetch_to_open(*id, ThreadOpenMode::Full, effects);
                }
            }
            // A thread reached from a link in a guild with threads, or from a search
            // result or a mention: the selection is made, the messages are on their way,
            // and the thread itself is fetched.
            UserAction::SelectChannel(id)
                if !self.knows(*id, ctx)
                    && ctx
                        .ui
                        .selected_guild
                        .is_some_and(|guild| self.enabled.contains(&guild)) =>
            {
                self.fetch_to_open(*id, ThreadOpenMode::Full, effects);
            }
            UserAction::JumpToMessage { channel_id: id, .. } if !self.knows(*id, ctx) => {
                self.fetch_to_open(*id, ThreadOpenMode::Full, effects);
            }
            UserAction::CloseThread => self.open_panel = None,
            UserAction::ThreadMembers(thread) => self.members_open = *thread,
            UserAction::CreateThread {
                channel_id,
                message_id,
                name,
                private,
                starter,
            } => self.create(
                *channel_id,
                *message_id,
                name,
                *private,
                starter,
                ctx,
                effects,
            ),
            UserAction::OpenFileDialog(dialog @ FileDialog::ThreadStarter { parent }) => {
                if ctx.channels.by_id.contains_key(parent) {
                    effects.push(Effect::OpenFileDialog(dialog.clone()));
                }
            }
            UserAction::SetThreadStarterFiles { parent, files } => {
                self.starter_files = (!files.is_empty()).then(|| (*parent, files.clone()));
            }
            _ => {}
        }
    }

    /// Files picked for the create pane's starter message: added to those of the same
    /// channel, in place of another channel's (#392).
    fn on_files(&mut self, picked: &FilesPicked) {
        let FilePurpose::ThreadStarter { parent } = picked.purpose else {
            return;
        };
        if picked.files.is_empty() {
            return;
        }
        match &mut self.starter_files {
            Some((current, files)) if *current == parent => {
                files.extend(picked.files.iter().cloned());
            }
            slot => *slot = Some((parent, picked.files.clone())),
        }
    }

    /// The files picked for the starter message of a thread started in `parent` (#392).
    #[must_use]
    pub fn starter_files(&self, parent: Snowflake) -> &[FileRef] {
        match &self.starter_files {
            Some((current, files)) if *current == parent => files,
            _ => &[],
        }
    }

    /// Every file picked for a starter message (the shell's image previews).
    pub fn all_starter_files(&self) -> impl Iterator<Item = &FileRef> {
        self.starter_files.iter().flat_map(|(_, files)| files)
    }

    /// `ThreadGuilds.handleGuild` and `ChannelThreads.ingestGuildThreads`: the key turns
    /// threads on and lists the joined ones; without it they are off and forgotten.
    fn on_guild(&mut self, guild: &GuildReadyData) {
        if guild.properties.is_none() || guild.unavailable {
            // An unavailable stub says nothing about threads.
            return;
        }
        match &guild.threads {
            Some(threads) => {
                self.enabled.insert(guild.id);
                self.ingest_guild_threads(guild.id, threads);
            }
            None => {
                self.enabled.remove(&guild.id);
                self.purge_guild(guild.id);
            }
        }
    }

    /// A guild's threads as a snapshot lists them: the user is no longer in the active
    /// threads it leaves out.
    fn ingest_guild_threads(&mut self, guild_id: Snowflake, threads: &[Channel]) {
        let incoming: HashSet<Snowflake> = threads.iter().map(|thread| thread.id).collect();
        for thread in self.by_id.values_mut() {
            if thread.guild_id == Some(guild_id)
                && !incoming.contains(&thread.id)
                && !is_archived(thread)
                && thread.member.take().is_some()
            {
                self.changed = true;
            }
        }
        for thread in threads {
            if thread.member.is_none()
                && let Some(known) = self.by_id.get_mut(&thread.id)
            {
                known.member = None;
            }
            self.upsert(thread, Some(guild_id));
        }
    }

    /// `ChannelThreads.handleListSync`: the active threads of the synced parents that the
    /// list leaves out are gone; archived ones stay.
    fn on_list_sync(&mut self, sync: &ThreadListSync) {
        if !self.enabled.contains(&sync.guild_id) {
            return;
        }
        let incoming: HashSet<Snowflake> = sync.threads.iter().map(|thread| thread.id).collect();
        let gone: Vec<Snowflake> = self
            .by_id
            .values()
            .filter(|thread| {
                thread.guild_id == Some(sync.guild_id)
                    && !incoming.contains(&thread.id)
                    && !is_archived(thread)
                    && sync.channel_ids.as_ref().is_none_or(|parents| {
                        thread
                            .parent_id
                            .is_some_and(|parent| parents.contains(&parent))
                    })
            })
            .map(|thread| thread.id)
            .collect();
        for id in gone {
            self.remove(id);
        }
        for thread in &sync.threads {
            let member = sync
                .members
                .iter()
                .find(|member| member.id == Some(thread.id))
                .cloned();
            if member.is_none()
                && let Some(known) = self.by_id.get_mut(&thread.id)
            {
                known.member = None;
            }
            let mut thread = thread.clone();
            thread.member = member;
            self.upsert(&thread, Some(sync.guild_id));
        }
    }

    /// `THREAD_MEMBER_UPDATE` is the user's own membership.
    fn on_member_update(&mut self, member: &ThreadMember, ctx: &ChatCtx<'_>) {
        if member.user_id.is_some_and(|user| user != ctx.me.id) {
            return;
        }
        let Some(thread) = member.id.and_then(|id| self.by_id.get_mut(&id)) else {
            return;
        };
        thread.member = Some(member.clone());
        self.changed = true;
    }

    fn on_members_update(&mut self, update: &ThreadMembersUpdate, ctx: &ChatCtx<'_>) {
        let Some(thread) = self.by_id.get_mut(&update.id) else {
            return;
        };
        thread.member_count = Some(update.member_count);
        if let Some(me) = update
            .added_members
            .iter()
            .find(|member| member.user_id == Some(ctx.me.id))
        {
            thread.member = Some(me.clone());
        }
        if update.removed_member_ids.contains(&ctx.me.id) {
            thread.member = None;
        }
        self.changed = true;
    }

    /// `THREAD_MEMBER_LIST_UPDATE`: the whole list of a thread the client knows replaces the
    /// one it had.
    fn on_member_list(&mut self, update: &ThreadMemberListUpdate) {
        if !self.by_id.contains_key(&update.thread_id) {
            return;
        }
        self.member_lists
            .insert(update.thread_id, update.members.clone());
    }

    /// `ChannelThreads.ingestMessageThreads`: the thread a message carries, when the
    /// client does not know it yet (its own events are newer than what a message
    /// remembers of it).
    fn ingest_message_thread(&mut self, message: &Message, channels: &Channels) {
        let Some(thread) = &message.thread else {
            return;
        };
        if self.by_id.contains_key(&thread.id) {
            return;
        }
        let guild = thread.guild_id.or_else(|| {
            channels
                .by_id
                .get(&message.channel_id)
                .and_then(|channel| channel.guild_id)
        });
        self.upsert(&channel_of(thread), guild);
    }

    /// `ChannelThreads.upsert`: keeps a thread of a guild with threads. The membership and
    /// the newest message survive an update that leaves them out. Whether it was kept.
    fn upsert(&mut self, thread: &Channel, guild_hint: Option<Snowflake>) -> bool {
        let (Some(guild_id), Some(parent_id)) = (thread.guild_id.or(guild_hint), thread.parent_id)
        else {
            return false;
        };
        if !self.enabled.contains(&guild_id) || !is_thread(thread.r#type) {
            tracing::debug!(thread = %thread.id, "ignoring a thread of a guild without threads");
            return false;
        }
        let mut thread = thread.clone();
        thread.guild_id = Some(guild_id);
        if let Some(known) = self.by_id.get(&thread.id) {
            thread.last_message_id = thread.last_message_id.max(known.last_message_id);
            if thread.member.is_none() {
                thread.member.clone_from(&known.member);
            }
            if known.parent_id != Some(parent_id) {
                self.unindex(thread.id);
            }
        }
        let siblings = self.by_parent.entry(parent_id).or_default();
        if let Err(at) = siblings.binary_search(&thread.id) {
            siblings.insert(at, thread.id);
        }
        self.by_id.insert(thread.id, thread);
        self.changed = true;
        true
    }

    fn remove(&mut self, id: Snowflake) {
        if self.by_id.remove(&id).is_none() {
            return;
        }
        self.member_lists.remove(&id);
        self.unindex(id);
        if self.open_panel == Some(id) {
            self.open_panel = None;
        }
        self.changed = true;
    }

    fn unindex(&mut self, id: Snowflake) {
        self.by_parent.retain(|_, ids| {
            ids.retain(|known| *known != id);
            !ids.is_empty()
        });
    }

    fn purge_guild(&mut self, guild_id: Snowflake) {
        let gone: Vec<Snowflake> = self
            .by_id
            .values()
            .filter(|thread| thread.guild_id == Some(guild_id))
            .map(|thread| thread.id)
            .collect();
        for id in gone {
            self.remove(id);
        }
    }

    /// Starts a thread from a message (the name defaults to the message's text) or in the
    /// channel (a name is needed), when the user may.
    #[allow(clippy::too_many_arguments)]
    fn create(
        &mut self,
        channel_id: Snowflake,
        message_id: Option<Snowflake>,
        name: &str,
        private: bool,
        starter: &ThreadStarter,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(parent) = ctx.channels.by_id.get(&channel_id) else {
            tracing::debug!(%channel_id, "not starting a thread in an unknown channel");
            return;
        };
        let kind = match (message_id, private) {
            (Some(_), _) => CreateKind::FromMessage,
            (None, true) => CreateKind::Private,
            (None, false) => CreateKind::Public,
        };
        if !may_create(&self.enabled, ctx.guilds, ctx.me.id, parent, kind) {
            tracing::debug!(%channel_id, "not allowed to start a thread here");
            return;
        }
        let typed = name.trim();
        let name = if typed.is_empty() {
            message_id
                .and_then(|id| ctx.messages.by_channel.get(&channel_id)?.items.get(&id))
                .map(|record| suggested_name(&record.message.content))
                .unwrap_or_default()
        } else {
            cut_utf16(typed, THREAD_NAME_MAX_LENGTH).to_owned()
        };
        if name.is_empty() {
            tracing::debug!(%channel_id, "not starting a thread without a name");
            return;
        }
        let request = match message_id {
            Some(message_id) => ApiRequest::CreateThreadFromMessage {
                channel_id,
                message_id,
                request: ThreadCreateFromMessage {
                    name,
                    auto_archive_duration: None,
                },
            },
            None => ApiRequest::CreateThread {
                channel_id,
                request: ThreadCreate {
                    name,
                    r#type: if kind == CreateKind::Private {
                        ChannelType::PrivateThread
                    } else {
                        public_thread_type(parent.r#type)
                    },
                    invitable: None,
                    auto_archive_duration: None,
                },
            },
        };
        let id = effects.api(request);
        // Only the last create waits for its thread; an earlier one's starter is dropped.
        self.pending_starter = (!starter.is_empty()).then(|| (id, channel_id, starter.clone()));
    }
}

/// The name the create pane suggests for a thread started from a message whose text is
/// `content`: whitespace runs collapsed to one space, trimmed, cut to
/// [`THREAD_NAME_MAX_LENGTH`] UTF-16 code units (`ThreadCreatePane.tsx:74-84`). The original
/// renders the markdown to plain text first; this uses the text as written.
#[must_use]
pub fn suggested_name(content: &str) -> String {
    let collapsed = content.split_whitespace().collect::<Vec<_>>().join(" ");
    cut_utf16(&collapsed, THREAD_NAME_MAX_LENGTH).to_owned()
}

/// The longest prefix of `text` of at most `max` UTF-16 code units, never splitting a
/// character.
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

/// What the chip under a thread's starter message shows (`MessageThreadChip.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadChipModel {
    /// The thread, to open with [`UserAction::OpenThread`].
    pub thread_id: Snowflake,
    pub name: String,
    /// Messages in the thread, without the starter.
    pub message_count: u32,
    /// Who wrote the newest message and its text, when it is loaded.
    pub last: Option<(String, String)>,
}

/// The chip under `message` when it started a thread the user can see in a guild with
/// threads: the thread as the store knows it, else as the message carries it.
#[must_use]
pub fn thread_chip(app: &App, message: &Message) -> Option<ThreadChipModel> {
    let threads = &app.chat.threads;
    let carried = message.thread.as_ref().map(channel_of);
    let thread = threads
        .by_id
        .get(&message.id)
        .or(carried.as_ref())
        .filter(|thread| thread.parent_id == Some(message.channel_id))?;
    let parent = app.channels.by_id.get(&message.channel_id)?;
    let guild = thread.guild_id.or(parent.guild_id)?;
    if !threads.enabled.contains(&guild) || !can_view(app, parent) {
        return None;
    }
    let last = thread
        .last_message_id
        .and_then(|id| app.messages.by_channel.get(&thread.id)?.items.get(&id))
        .map(|record| {
            (
                display_name(app, record.message.author.id, Some(guild)),
                record.message.content.clone(),
            )
        });
    Some(ThreadChipModel {
        thread_id: thread.id,
        name: thread.name.clone().unwrap_or_default(),
        message_count: thread.message_count.unwrap_or(0),
        last,
    })
}

/// The thread side panel: the thread, its parent and its messages.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadPanelModel<'a> {
    pub thread: Channel,
    /// The channel the thread is in, for the panel's breadcrumb.
    pub parent: Option<Channel>,
    /// The thread's messages, as [`timeline`] gives them.
    pub items: Vec<TimelineItem<'a>>,
    /// Its history is being fetched.
    pub loading: bool,
    /// The user is in the thread.
    pub joined: bool,
}

/// The thread open in the side panel, if any.
#[must_use]
pub fn thread_panel(app: &App) -> Option<ThreadPanelModel<'_>> {
    let id = app.chat.threads.open_panel?;
    let thread = app.chat.threads.by_id.get(&id)?;
    Some(ThreadPanelModel {
        thread: thread.clone(),
        parent: thread
            .parent_id
            .and_then(|parent| app.channels.by_id.get(&parent))
            .cloned(),
        items: timeline(app, id),
        loading: app
            .messages
            .by_channel
            .get(&id)
            .is_some_and(|messages| messages.loading.is_some()),
        joined: thread.member.is_some(),
    })
}

/// Whether the user may start a thread in `channel`: a text or announcement channel of a
/// guild with threads, with `VIEW_CHANNEL` and `CREATE_PUBLIC_THREADS` there, or a text
/// channel with `CREATE_PRIVATE_THREADS` (`ThreadActionRules.canStartThreadIn`).
#[must_use]
pub fn can_create_thread(app: &App, channel: Snowflake) -> bool {
    can_create_public_thread(app, channel) || can_create_private_thread(app, channel)
}

/// Whether the user may start a public thread in `channel` (`canCreateThreadIn(parent,
/// 'public')`).
#[must_use]
pub fn can_create_public_thread(app: &App, channel: Snowflake) -> bool {
    can_create(app, channel, CreateKind::Public)
}

/// Whether the user may start a private thread in `channel`: a text channel, with
/// `CREATE_PRIVATE_THREADS` (`canCreateThreadIn(parent, 'private')`, #478).
#[must_use]
pub fn can_create_private_thread(app: &App, channel: Snowflake) -> bool {
    can_create(app, channel, CreateKind::Private)
}

fn can_create(app: &App, channel: Snowflake, kind: CreateKind) -> bool {
    let (Some(user), Some(parent)) = (app.session.user(), app.channels.by_id.get(&channel)) else {
        return false;
    };
    may_create(
        &app.chat.threads.enabled,
        &app.guilds,
        user.id,
        parent,
        kind,
    )
}

/// The kinds of `ThreadPermissionUtils.canCreateThread` this client starts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CreateKind {
    Public,
    /// Also needs `READ_MESSAGE_HISTORY`.
    FromMessage,
    /// A text channel only, with `CREATE_PRIVATE_THREADS` instead of the public bit.
    Private,
}

fn may_create(
    enabled: &HashSet<Snowflake>,
    guilds: &Guilds,
    me: Snowflake,
    parent: &Channel,
    kind: CreateKind,
) -> bool {
    let Some(guild) = parent.guild_id else {
        return false;
    };
    if !enabled.contains(&guild)
        || !matches!(
            parent.r#type,
            ChannelType::GuildText | ChannelType::GuildAnnouncement
        )
    {
        return false;
    }
    if kind == CreateKind::Private && parent.r#type != ChannelType::GuildText {
        return false;
    }
    let needed = Permissions::VIEW_CHANNEL
        | match kind {
            CreateKind::Public => Permissions::CREATE_PUBLIC_THREADS,
            CreateKind::FromMessage => {
                Permissions::CREATE_PUBLIC_THREADS | Permissions::READ_MESSAGE_HISTORY
            }
            CreateKind::Private => Permissions::CREATE_PRIVATE_THREADS,
        };
    guilds.permissions_in(me, parent).contains(needed)
}

/// `publicThreadTypeFor` (`ThreadConstants.ts:26-28`).
fn public_thread_type(parent: ChannelType) -> ChannelType {
    if parent == ChannelType::GuildAnnouncement {
        ChannelType::AnnouncementThread
    } else {
        ChannelType::PublicThread
    }
}

/// Thread channel kinds (`THREAD_CHANNEL_TYPES`).
#[must_use]
pub fn is_thread(kind: ChannelType) -> bool {
    matches!(
        kind,
        ChannelType::AnnouncementThread | ChannelType::PublicThread | ChannelType::PrivateThread
    )
}

/// The thread has been archived.
#[must_use]
pub fn is_archived(thread: &Channel) -> bool {
    thread
        .thread_metadata
        .as_ref()
        .is_some_and(|metadata| metadata.archived)
}

/// A message's `thread` as the channel it is.
fn channel_of(thread: &MessageThread) -> Channel {
    Channel {
        id: thread.id,
        guild_id: thread.guild_id,
        name: thread.name.clone(),
        topic: None,
        r#type: thread.r#type,
        position: None,
        parent_id: thread.parent_id,
        last_message_id: thread.last_message_id,
        last_pin_timestamp: thread.last_pin_timestamp,
        permission_overwrites: Vec::new(),
        recipients: Vec::new(),
        nsfw: false,
        moderators_see_anonymous_votes: false,
        rate_limit_per_user: thread.rate_limit_per_user,
        owner_id: thread.owner_id,
        icon: None,
        bitrate: None,
        user_limit: None,
        voice_connection_limit: None,
        rtc_region: None,
        thread_metadata: thread.thread_metadata.clone(),
        message_count: thread.message_count,
        total_message_sent: thread.total_message_sent,
        member_count: thread.member_count,
        member: thread.member.clone(),
        nicks: BTreeMap::new(),
        url: None,
        flags: thread.flags.unwrap_or(0),
        applied_tags: Vec::new(),
        member_ids_preview: Vec::new(),
        available_tags: Vec::new(),
        default_reaction_emoji: None,
        default_sort_order: None,
        default_forum_layout: None,
        default_tag_setting: None,
        default_auto_archive_duration: None,
        default_thread_rate_limit_per_user: None,
        newly_created: false,
    }
}
