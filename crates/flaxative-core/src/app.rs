//! [`App`], the single store, and [`App::apply`], its only entry point.

use std::sync::Arc;

use fluxer_proto::{GatewayEvent, Snowflake};
use time::UtcOffset;
use url::Url;

use crate::admin::{self, Admin, AdminCtx};
use crate::channel_create::{ChannelCreate, CreateCtx};
use crate::channels::Channels;
use crate::chat::{self, Chat, ChatCtx};
use crate::client::{AccountKey, ClientView};
use crate::effect::{Effect, Effects, PersistOp};
use crate::event::{ApiResult, CoreEvent, PersistResult, UserAction};
use crate::games;
use crate::guilds::Guilds;
use crate::identify::{IdentifyAction, IdentifyStep};
use crate::invites::{InviteCtx, Invites};
use crate::keynav::KeyNav;
use crate::machine::settings::{AccountLocal, MachineSettings};
use crate::machine::{Machine, MachineRequest, MachineUi};
use crate::member_list::MemberLists;
use crate::messages::Messages;
use crate::notif_settings::NotifSettings;
use crate::notifications;
use crate::overlay;
use crate::persist;
use crate::presence::PresenceState;
use crate::profile_edit::{self, ProfileEdit};
use crate::profiles::Profiles;
use crate::read_state::ReadStates;
use crate::report::{self, ReportFlowState};
use crate::session::Session;
use crate::settings::UserSettingsState;
use crate::shell;
use crate::social::Social;
use crate::start_place;
use crate::switcher::Switcher;
use crate::typing::TypingState;
use crate::ui::UiState;
use crate::users::Users;
use crate::voice::stream::QualityEntitlement;
use crate::voice::{Voice, VoiceTarget};

/// The instance of an account nobody has named one for yet (#1556): a fresh install has no
/// default instance, so its login screen starts here, with an empty instance field. Under
/// the reserved `.invalid` top-level domain (RFC 2606), so it can never be reached, and
/// nothing is sent to it anyway: the store asks no instance anything while its session is on
/// it ([`Session::has_instance`](crate::session::Session::has_instance)), the runtime sends
/// it no request, and the settings never store it. Test it with [`is_no_instance`].
pub const NO_INSTANCE: &str = "https://no-instance.invalid/";

/// [`NO_INSTANCE`] as a URL.
///
/// # Panics
///
/// Never: it is a constant URL (`no_instance_is_a_url` tests it).
#[must_use]
pub fn no_instance() -> Url {
    Url::parse(NO_INSTANCE).expect("NO_INSTANCE is a URL")
}

/// Whether `instance` is [`NO_INSTANCE`]: no instance has been named.
#[must_use]
pub fn is_no_instance(instance: &Url) -> bool {
    instance.as_str() == NO_INSTANCE
}

/// Whether `a` and `b` are one installation: the same base URL, as the REST client joins its
/// paths to it (a trailing slash aside). Two paths of one origin can be two installations.
pub(crate) fn same_installation(a: &Url, b: &Url) -> bool {
    a.as_str().trim_end_matches('/') == b.as_str().trim_end_matches('/')
}

/// What the store needs to know before the first event.
#[derive(Clone, Debug)]
pub struct CoreConfig {
    /// Base URL of the instance, e.g. `https://fluxer.example`; [`NO_INSTANCE`] when none
    /// is named yet ([`CoreConfig::without_instance`]).
    pub instance: Url,
}

impl CoreConfig {
    #[must_use]
    pub fn new(instance: Url) -> Self {
        Self { instance }
    }

    /// No instance named yet (#1556): the login screen asks for one.
    #[must_use]
    pub fn without_instance() -> Self {
        Self::new(no_instance())
    }
}

/// The whole client state. The UI reads it; only [`App::apply`] changes it.
#[derive(Clone, Debug)]
pub struct App {
    pub session: Session,
    pub guilds: Guilds,
    /// The member list of each guild as the server sends it, and the op 14 subscription.
    pub member_lists: MemberLists,
    pub channels: Channels,
    pub messages: Messages,
    /// Who is typing where. Not in the plan's list of fields; the spec files typing
    /// indicators under the channel state.
    pub typing: TypingState,
    pub users: Users,
    pub presence: PresenceState,
    pub read_state: ReadStates,
    /// How many messages are unread per community channel (unread counts spec §7.1); empty
    /// without [`unread_counts_supported`](Self::unread_counts_supported).
    pub unread_counts: crate::unread_counts::UnreadCounts,
    pub ui: UiState,
    /// Voice: who is in which voice channel, and this client's own connection.
    pub voice: Voice,
    /// The profile popout and the profiles it fetched.
    pub profiles: Profiles,
    /// Text chat: composers, uploads, reactions, expressions, pins, search, threads, DMs.
    pub chat: Chat,
    /// This account's half of the local settings ([`AccountLocal`]: the instance, the
    /// drafts, the navigation, what is keyed by a server id); `None` until the runtime has
    /// sent the startup load. The machine's half is
    /// [`Machine::settings`](crate::Machine::settings) (multi-instance plan, Task 5).
    pub local: Option<AccountLocal>,
    /// The machine-wide state: update, shell, overlay, games, streamer, the UTC offset and
    /// the rejoin (multi-instance spec §5.2). A read-only copy: under a
    /// [`Client`](crate::Client) only the client writes the machine and replaces this `Arc`
    /// ([`App::apply_account`], [`App::machine_changed`]); [`App::apply`], the store on its
    /// own, is its own client.
    pub machine: Arc<Machine>,
    /// Notification settings and mutes, by guild and `@me` (Daily use 12).
    pub notif_settings: NotifSettings,
    /// Relationships and the friends page (Daily use 15).
    pub social: Social,
    /// Invites and guild membership (Daily use 16a, 16b).
    pub invites: Invites,
    /// The create-channel and create-category modals (#663).
    pub channel_create: ChannelCreate,
    /// The quick switcher (Daily use 19).
    pub switcher: Switcher,
    /// Keyboard navigation (Daily use 20).
    pub keynav: KeyNav,
    /// The report being made, if any (Daily use 23).
    pub report: Option<ReportFlowState>,
    /// The open developer-mode "Debug …" dialog, if any (#1243).
    pub record_debug: Option<crate::record_debug::RecordDebug>,
    /// Server administration: settings screens, moderation, the identity check (Server
    /// administration 9a).
    pub admin: Admin,
    /// The guilds, channels, users, presences and read markers are those of the last
    /// session, from the cache, and the live `READY` has not replaced them yet. The UI may
    /// show them but should make clear that the client is still connecting.
    pub stale: bool,
    /// Whose data the stale store holds.
    stale_user: Option<Snowflake>,
    /// What the open gateway connection said about end-to-end encrypted voice in
    /// `IDENTIFY`; `None` when no connection was asked for since the last disconnect.
    identified_e2ee_capable: Option<bool>,
    next_effect_id: u64,
    /// Settings → Profile: the form, the bar's flash, the save out, the username modal
    /// (Profile plan, Task 3).
    pub profile_edit: ProfileEdit,
    /// The user settings: the account's settings through the write queue, and the identity
    /// check's account outcomes (Settings plan, Task 5). Its local tables are in
    /// [`LocalSettings`](crate::LocalSettings).
    pub user_settings: UserSettingsState,
    /// The settings answers and echoes not paired yet (#1169).
    settings_echoes: crate::settings::echoes::Echoes,
    /// The member cosmetics: the instance catalogue and the community banner lists (Member
    /// cosmetics plan, Task 20). Empty while the server has none.
    pub cosmetics: crate::cosmetics::Cosmetics,
    /// The own game's icon lookups (game icons client plan Task 3, spec §6.7): app id → what
    /// the instance answered. Empty while the server has no game icons and after a logout.
    pub own_game_icons: games::icons::OwnIcons,
    /// Community tags (#1530): the tag cards fetched this session and the tag requests on
    /// their way. Empty while the server has none.
    pub guild_tags: crate::guild_tags::GuildTags,
    /// The key of the account this store is ([`AccountKey::FIRST`] on its own).
    key: AccountKey,
    /// How many events [`App::apply_account`] took, for the tests that check what reaches
    /// it.
    account_events: u64,
    /// What read aloud's rules made of the last event, for the machine-wide speaker (read
    /// aloud plan Task 12): taken as [`MachineRequest::ReadAloud`]s.
    pub(crate) read_aloud_requests: Vec<crate::read_aloud::machine::ReadAloudRequest>,
}

/// What an account's reducers leave to do (multi-instance plan, Task 10).
#[derive(Debug, Default)]
pub struct AccountOutput {
    /// The effects, in order.
    pub effects: Vec<Effect>,
    /// The changes of the machine the account asks for, in order.
    pub requests: Vec<MachineRequest>,
    /// The events this one leads to, applied after it, each sorted by its
    /// [`scope`](crate::machine::scope()).
    pub follow_ups: Vec<CoreEvent>,
}

impl App {
    /// A logged-out store. Creating it emits no effects; the runtime starts things off with
    /// events.
    #[must_use]
    pub fn new(config: CoreConfig) -> Self {
        Self {
            session: Session::new(config.instance),
            guilds: Guilds::default(),
            member_lists: MemberLists::default(),
            channels: Channels::default(),
            messages: Messages::default(),
            typing: TypingState::default(),
            users: Users::default(),
            presence: PresenceState::default(),
            read_state: ReadStates::default(),
            unread_counts: crate::unread_counts::UnreadCounts::default(),
            ui: UiState::default(),
            voice: Voice::default(),
            profiles: Profiles::default(),
            chat: Chat::default(),
            local: None,
            machine: Arc::new(Machine::default()),
            notif_settings: NotifSettings::default(),
            social: Social::default(),
            invites: Invites::default(),
            channel_create: ChannelCreate::default(),
            switcher: Switcher::default(),
            keynav: KeyNav::default(),
            report: None,
            record_debug: None,
            admin: Admin::default(),
            stale: false,
            stale_user: None,
            identified_e2ee_capable: None,
            next_effect_id: 1,
            profile_edit: ProfileEdit::default(),
            user_settings: UserSettingsState::default(),
            settings_echoes: crate::settings::echoes::Echoes::default(),
            cosmetics: crate::cosmetics::Cosmetics::default(),
            own_game_icons: games::icons::OwnIcons::default(),
            guild_tags: crate::guild_tags::GuildTags::default(),
            key: AccountKey::FIRST,
            account_events: 0,
            read_aloud_requests: Vec::new(),
        }
    }

    /// "DM message previews" is not "Never" (#1259).
    fn dm_previews_shown(settings: &UserSettingsState) -> bool {
        crate::settings::accessibility::values(
            settings.queue.prefs().map(|prefs| &prefs.accessibility),
        )
        .dm_message_preview_mode
            != fluxer_proto::prefs::DmPreview::Never
    }

    /// Reduces one event into the state and returns what the runtime has to do about it, in
    /// order. Never panics and never performs I/O, whatever the event carries.
    ///
    /// The store on its own (one account, "solo"): effect and timer ids come from its own
    /// counter. Under a [`Client`](crate::Client) they come from the client's
    /// ([`App::apply_with_ids`]).
    pub fn apply(&mut self, event: CoreEvent) -> Vec<Effect> {
        let mut next_id = self.next_effect_id;
        let effects = self.apply_with_ids(event, &mut next_id);
        self.next_effect_id = next_id;
        effects
    }

    /// [`App::apply`] with effect and timer ids taken from `next_id` (multi-instance plan,
    /// Task 9): the store on its own, composed as [`Client::apply`](crate::Client::apply)
    /// composes one account (plan decision 2). The account's reducers and the machine's run
    /// in their order of old on the store's own machine (the store is its own `MachineStep`),
    /// then the requests about the call apply, then the follow-ups.
    pub(crate) fn apply_with_ids(&mut self, event: CoreEvent, next_id: &mut u64) -> Vec<Effect> {
        let call_before = overlay::current_call(&self.voice.connection);
        let (mut effects, mut follow_ups) = self.run(event, next_id);
        let mut requests = self.call_requests(call_before);
        requests.extend(self.switcher.take_request());
        requests.extend(self.take_read_aloud_requests());
        // An appearance pick: the store on its own is its own appearance account.
        requests.extend(self.user_settings.take_appearance_requests());
        if !requests.is_empty() {
            let mut machine = Arc::clone(&self.machine);
            for request in requests {
                let output = crate::machine::apply_request(
                    Arc::make_mut(&mut machine),
                    self.key,
                    request,
                    &ClientView::solo(self),
                    next_id,
                );
                effects.extend(output.effects);
                follow_ups.extend(output.follow_ups);
            }
            self.machine = machine;
        }
        for follow_up in follow_ups {
            let more = self.apply_with_ids(follow_up, next_id);
            effects.extend(more);
        }
        effects
    }

    /// Reduces one event of this account's (multi-instance plan, Task 10). Never writes
    /// [`App::machine`]: the reducers that still change machine state in the middle of the
    /// account's run on a copy, which comes back as [`MachineRequest::Write`], and joining or
    /// leaving a call comes back as [`MachineRequest::CallJoined`] or
    /// [`MachineRequest::CallLeft`], a quick switcher "Switch to" row as
    /// [`MachineRequest::BringToFront`], and an appearance pick as
    /// [`MachineRequest::AppearanceWrite`]. The [`Client`](crate::Client) applies them and hands
    /// the store the new machine. Follow-ups are returned, not applied. Never panics and never
    /// performs I/O, whatever the event carries.
    pub fn apply_account(&mut self, event: CoreEvent, next_id: &mut u64) -> AccountOutput {
        self.account_events = self.account_events.wrapping_add(1);
        let before = Arc::clone(&self.machine);
        let call_before = overlay::current_call(&self.voice.connection);
        let (effects, follow_ups) = self.run(event, next_id);
        let written = std::mem::replace(&mut self.machine, before);
        let mut requests = Vec::new();
        // Most events change nothing machine-wide: a copy equal to the machine is dropped, so
        // the client keeps its machine and no other account is told (finding 2 of the branch
        // review). The copy itself goes with #1345.
        if !Arc::ptr_eq(&written, &self.machine) && *written != *self.machine {
            requests.push(MachineRequest::Write(written));
        }
        requests.extend(self.call_requests(call_before));
        // A quick switcher "Switch to" row (plan Task 17).
        requests.extend(self.switcher.take_request());
        // What read aloud's rules heard (read aloud plan Task 12).
        requests.extend(self.take_read_aloud_requests());
        // An appearance pick, for the appearance account (plan Task 23).
        requests.extend(self.user_settings.take_appearance_requests());
        AccountOutput {
            effects,
            requests,
            follow_ups,
        }
    }

    /// Read aloud's requests of the last event, as machine requests.
    pub(crate) fn take_read_aloud_requests(&mut self) -> Vec<MachineRequest> {
        std::mem::take(&mut self.read_aloud_requests)
            .into_iter()
            .map(MachineRequest::ReadAloud)
            .collect()
    }

    /// How many events [`App::apply_account`] took. For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn account_events_applied(&self) -> u64 {
        self.account_events
    }

    /// The key of the account this store is, set by the [`Client`](crate::Client).
    pub(crate) fn set_key(&mut self, key: AccountKey) {
        self.key = key;
    }

    /// The key of the account this store is; [`AccountKey::FIRST`] for a store on its own.
    pub(crate) fn key(&self) -> AccountKey {
        self.key
    }

    /// Whether the machine's half of voice (the microphone test, push-to-talk, the rejoin
    /// intent) answers to this account: it owns the call, or no account does and it is in
    /// front (or nothing is). Always so for a store on its own.
    pub(crate) fn owns_machine_voice(&self) -> bool {
        match self.machine.voice.owner {
            Some(owner) => owner == self.key,
            None => self.machine.front.is_none_or(|front| front == self.key),
        }
    }

    /// Whether this account's connection is the client's call (spec §8): it owns the call,
    /// or no account does and its connection is on its way into one. Mute, deafen and the
    /// microphone test reach only this account's connection.
    pub(crate) fn owns_call(&self) -> bool {
        match self.machine.voice.owner {
            Some(owner) => owner == self.key,
            None => self.voice.in_voice(),
        }
    }

    /// Whether this account's voice connection joined or left a call since `before`.
    pub(crate) fn call_requests(&self, before: Option<VoiceTarget>) -> Vec<MachineRequest> {
        match (before, overlay::current_call(&self.voice.connection)) {
            (None, Some(_)) => vec![MachineRequest::CallJoined],
            (Some(_), None) => vec![MachineRequest::CallLeft],
            _ => Vec::new(),
        }
    }

    /// Takes the machine `new` that replaces `old` and answers what concerns this account
    /// (multi-instance plan, Task 10): the call's owner sends its voice state (op 4) for a
    /// mute or deafen change, the presence follows idle and game activity, the gateway identifies
    /// again for the end-to-end encryption switch, the notification settings take the clock,
    /// an account that left the front closes its players, and the read markers follow the
    /// window's focus and whether the account is in front. The [`Client`](crate::Client) calls it on every account that did not
    /// make the change itself. Never panics and never performs I/O.
    pub fn machine_changed(
        &mut self,
        old: &Machine,
        new: Arc<Machine>,
        next_id: &mut u64,
    ) -> Vec<Effect> {
        self.machine = new;
        let machine = Arc::clone(&self.machine);
        let logged_in = self.session.user().is_some();
        let mut effects = Effects::new(next_id);
        // A microphone test started or ended on another account's settings page mutes or
        // gives back this account's call track too (#1353).
        // Only the call's owner has a connection to tell (spec §8, review of plan Task 10).
        if (old.voice.local != machine.voice.local
            || old.voice.mic_test != machine.voice.mic_test
            || old.voice.recording_hold != machine.voice.recording_hold)
            && self.owns_call()
        {
            self.voice.follow_local(&machine.voice, &mut effects);
        }
        let games_settings = |machine: &Machine| {
            machine
                .settings
                .as_ref()
                .map(|settings| (*settings.games).clone())
        };
        // Idle measured through another account: this account's own presence (spec §9).
        let idle = (logged_in && old.idle_for != machine.idle_for).then(|| {
            (
                CoreEvent::Idle(crate::event::IdleState {
                    idle_for: machine.idle_for,
                }),
                self.voice.transmitting_voice(&machine.voice),
            )
        });
        let activity_changed = logged_in
            && (old.games != machine.games
                || old.streamer != machine.streamer
                || games_settings(old) != games_settings(&machine)
                || old.settings.as_ref().map(|settings| &settings.streamer)
                    != machine.settings.as_ref().map(|settings| &settings.streamer));
        if activity_changed {
            let now = self.notif_settings.now();
            // A write that changed both idle and the game sends one op 3 that says both.
            let mono = self.notif_settings.monotonic();
            if let Some((event, transmitting)) = &idle {
                self.presence
                    .reduce_own_unsent(event, now, mono, *transmitting, &mut effects);
            }
            let (supported, wanted) = games::rules::frame_input(
                &self.session,
                machine.settings.as_ref().map(|settings| &*settings.games),
                &machine.games,
                crate::settings::streamer::active_in(machine.settings.as_ref(), &machine.streamer),
                now,
            );
            self.presence
                .sync_activity(supported, wanted, now, mono, &mut effects);
            // The own game's icon: another account's event changed the game this op 3 shows.
            games::icons::on_broadcast(self, &mut effects);
        }
        if old.clock != machine.clock {
            self.notif_settings.set_clock(machine.clock);
        }
        if !activity_changed && let Some((event, transmitting)) = &idle {
            self.presence.reduce_own(
                event,
                self.notif_settings.now(),
                self.notif_settings.monotonic(),
                *transmitting,
                &mut effects,
            );
        }
        if old.front == Some(self.key) && machine.front != Some(self.key) {
            self.chat.video.close_all(&mut effects);
            self.chat.media.close_all(&mut effects);
        }
        let reading = self.user_sees(&machine);
        let left_pane_hidden = self.split_hides_left_pane(&machine);
        let split_visibility_changed = self.split_hides_left_pane(old) != left_pane_hidden;
        if logged_in && (self.user_sees(old) != reading || split_visibility_changed) {
            self.read_state.follow_view(
                &mut self.chat.nav,
                (&self.ui, reading),
                &self.chat.media,
                &self.messages,
                &self.channels,
                !left_pane_hidden,
                &mut effects,
            );
        }
        let mut effects = effects.finish();
        if old.voice.settings.experimental_e2ee != machine.voice.settings.experimental_e2ee {
            self.sync_e2ee_capability(&mut effects);
        }
        effects
    }

    /// The account's reducers and, at their place among them, the machine's, on `self.machine`
    /// (the one store's interleaved order, plan decision 3). The caller decides whose machine
    /// that is: [`App::apply`]'s own, a copy ([`App::apply_account`]) or the client's
    /// ([`machine::reduce`](crate::machine::reduce)). Returns the effects and the follow-ups.
    ///
    /// A reducer puts up a toast by setting one of the store's toast fields
    /// ([`App::toast_slots`]): the reducers run with each taken, so one set during the event
    /// (the same text as before included) counts as a new toast in its field's count
    /// (#1551, #1552); else the field's last toast stays, unless the account logged out.
    pub(crate) fn run(
        &mut self,
        event: CoreEvent,
        next_id: &mut u64,
    ) -> (Vec<Effect>, Vec<CoreEvent>) {
        // Tabs, unread DMs and call returns can select a known private channel without
        // first leaving the guild. Use the same two selection events as keyboard navigation;
        // remember the destination before leaving so the home never opens an old DM first.
        if let CoreEvent::User(UserAction::SelectChannel(channel)) = &event
            && self.ui.selected_guild.is_some()
            && self.channels.by_id.get(channel).is_some_and(crate::chat::dms::is_private)
        {
            self.ui.head_to(None, *channel);
            let (mut effects, mut follow_ups) =
                self.run_one(CoreEvent::User(UserAction::SelectGuild(None)), next_id);
            let (selected, after) = self.run_one(event, next_id);
            effects.extend(selected);
            follow_ups.extend(after);
            return (effects, follow_ups);
        }
        self.run_one(event, next_id)
    }

    fn run_one(
        &mut self,
        event: CoreEvent,
        next_id: &mut u64,
    ) -> (Vec<Effect>, Vec<CoreEvent>) {
        // A retired cache request must not reach member/user hydration, admin, or profile
        // editing. Current successes use the same reducer path as a direct profile answer.
        let event = match event {
            CoreEvent::Api(ApiResult::CachedProfile {
                id,
                user_id,
                guild_id,
                profile,
            }) => {
                let key = crate::profiles::ProfileKey {
                    user_id,
                    guild_id,
                };
                if self.session.user().is_none() || !self.profiles.accepts_fetch(id, key) {
                    return (Vec::new(), Vec::new());
                }
                CoreEvent::Api(ApiResult::Profile {
                    user_id,
                    guild_id,
                    profile,
                })
            }
            other => other,
        };
        let before = self.toast_slots().map(|(toast, _)| toast.take());
        let read_aloud = crate::read_aloud::follow::before(self);
        let trigger = crate::read_aloud::follow::trigger(&event);
        let mut out = self.run_reducers(event, next_id);
        crate::read_aloud::follow::follow(self, read_aloud, trigger, &mut out.0);
        let logged_in = self.session.user().is_some();
        for ((toast, count), before) in self.toast_slots().into_iter().zip(before) {
            if toast.is_some() {
                *count = count.wrapping_add(1);
            } else if logged_in {
                *toast = before;
            }
        }
        out
    }

    /// The toast fields the reducers set, each with its count ([`App::run`]): the admin
    /// pages', the friends', the invites', the DMs', the announcements' and the thread
    /// actions'. The attachment toasts count themselves
    /// ([`AttachmentActions::toasts`](crate::chat::AttachmentActions)).
    fn toast_slots(&mut self) -> [(&mut Option<String>, &mut u64); 6] {
        [
            (&mut self.admin.toast, &mut self.admin.toasts),
            (&mut self.social.toast, &mut self.social.toasts),
            (&mut self.invites.toast, &mut self.invites.toasts),
            (&mut self.chat.dms.toast, &mut self.chat.dms.toasts),
            (
                &mut self.chat.announcements.toast,
                &mut self.chat.announcements.toasts,
            ),
            (
                &mut self.chat.thread_admin.toast,
                &mut self.chat.thread_admin.toasts,
            ),
        ]
    }

    /// Every toast of the store with its count, for the screen: it shows a field's toast
    /// when the count changed since it last looked (#1211, #1551, #1552). In
    /// [`App::toast_slots`]'s order, the attachment toast last.
    #[must_use]
    pub fn toasts(&self) -> [(u64, Option<&str>); 7] {
        [
            (self.admin.toasts, self.admin.toast.as_deref()),
            (self.social.toasts, self.social.toast.as_deref()),
            (self.invites.toasts, self.invites.toast.as_deref()),
            (self.chat.dms.toasts, self.chat.dms.toast.as_deref()),
            (
                self.chat.announcements.toasts,
                self.chat.announcements.toast.as_deref(),
            ),
            (
                self.chat.thread_admin.toasts,
                self.chat.thread_admin.toast.as_deref(),
            ),
            (
                self.chat.attachments.toasts,
                self.chat.attachments.toast.as_deref(),
            ),
        ]
    }

    /// [`App::run`] without the toasts' count.
    fn run_reducers(
        &mut self,
        event: CoreEvent,
        next_id: &mut u64,
    ) -> (Vec<Effect>, Vec<CoreEvent>) {
        // The echo of an own settings write that a later answer overtook is older than what
        // every domain holds: taking it would undo the later write until its own echo (#1169).
        if crate::settings::echoes::stale(&mut self.settings_echoes, &event) {
            tracing::debug!("a stale USER_SETTINGS_UPDATE is not taken");
            return (Vec::new(), Vec::new());
        }
        // The settings screen's guard (Profile plan, Task 5): with unsaved profile changes,
        // another tab or the close button only flashes the bar.
        if profile_edit::guard(&mut self.profile_edit, &event, &self.ui) {
            return (Vec::new(), Vec::new());
        }
        if let CoreEvent::User(UserAction::Settings(
            crate::settings::SettingsAction::EditFavoriteChannel(edit),
        )) = &event
            && !crate::settings::favorite_channel_allowed(self, edit)
        {
            return (Vec::new(), Vec::new());
        }
        if let CoreEvent::User(UserAction::Settings(
            crate::settings::SettingsAction::MoveFavoriteChannel(edit),
        )) = &event
            && crate::settings::favorite_channel(self, &edit.channel_id, &edit.guild_id).is_none()
        {
            return (Vec::new(), Vec::new());
        }
        if let CoreEvent::User(UserAction::Settings(
            crate::settings::SettingsAction::ReorderFavoriteChannel(edit),
        )) = &event
            && crate::settings::favorite_channel(self, &edit.channel_id, &edit.guild_id).is_none()
        {
            return (Vec::new(), Vec::new());
        }
        // The age block (below, #1352) covers a sign-up by emailed code too: the registration
        // form opens, which says so.
        let event = if self.signs_up_by_code(&event) && self.registration_age_blocked() {
            tracing::debug!("not signing up by code: registration is age-blocked here");
            CoreEvent::User(UserAction::OpenRegistration)
        } else {
            event
        };
        let in_call = self.in_call_or_streaming();
        // The overlay's hide lasts until the next call (Overlay spec §5.1).
        let call_before = overlay::current_call(&self.voice.connection);
        // Whether games were detected before the event: the games reducer tells the runtime
        // when that changes.
        let detect_before = games::detecting(
            self.machine
                .settings
                .as_ref()
                .map(|settings| &*settings.games),
        );
        // Whether streaming privacy's detector was wanted before the event (Settings plan,
        // Task 21).
        let streamer_auto_before =
            crate::settings::streamer::auto_enable(self.machine.settings.as_ref());
        // The quick switcher's keys and selection act on the rows shown before the event.
        let switcher_rows = crate::switcher::rows_for(self, &event);
        // So do the navigation keys (Daily use 20).
        let nav_step = crate::keynav::plan(self, &event);
        let selected_before = self.ui.selected_channel;
        // Whether the DM list shows previews before the event: turning them on preloads
        // them (#1259).
        let previews_before = Self::dm_previews_shown(&self.user_settings);
        // A live message changes a channel's unread count by what it was before the message
        // (unread counts spec §7.2).
        let unread_before = crate::unread_counts::before(self, &event);
        // "Mark as unread" counts the mentions after it on the store as it was (#303).
        let manual_ack = match &event {
            CoreEvent::User(UserAction::MarkUnread {
                channel_id,
                message_id,
            }) => crate::read_state::manual_ack(self, *channel_id, *message_id),
            _ => None,
        };
        // A mention from someone else, newer than the read marker, badges its channel, muted
        // or not (`ReadStates.ts:566-576`, `recordUnread`; #644). Decided on the store as it
        // was; a channel being read is acked back to no mention right after.
        let live_mention = match &event {
            CoreEvent::Gateway(GatewayEvent::MessageCreate(message))
                if self
                    .session
                    .user()
                    .is_some_and(|user| !crate::read_state::is_own(message, user.id))
                    && self.read_state.last_read(message.channel_id) < Some(message.id)
                    && crate::notif_settings::mentions_me(self, message) =>
            {
                Some(message.channel_id)
            }
            _ => None,
        };
        // "Stream <game>" starts with the game as it was offered before the event.
        let quick_share = match &event {
            CoreEvent::User(UserAction::QuickShareGame) => games::rules::quick_share_profile(self),
            _ => None,
        };
        // Registration is blocked on this machine for a day after an under-age date of birth
        // (#1352, `isAgeBlocked()` in `handleRegisterSubmit`): the form is not sent.
        if matches!(&event, CoreEvent::User(UserAction::SubmitRegistration(_)))
            && self.registration_age_blocked()
        {
            tracing::debug!("not sending a registration: registration is age-blocked here");
            return (Vec::new(), Vec::new());
        }
        let mut effects = Effects::new(next_id);
        // Events this one leads to (selecting the DM "Message" opened), applied after it.
        let mut follow_ups = Vec::new();

        // Each domain sees every event; domains added by later tasks are called here too.
        let was_logged_in = self.session.user().is_some();
        let was_joining_voice = self.voice.connection.target().is_some();
        let now = self.machine.clock.now();
        self.session.reduce(&event, now, &mut effects);
        let logged_in = self.session.user().is_some();
        // A sign-up's recovery kit, asked for below once the account's reducers run (#1352).
        let signup_kit = self.session.registration.take_signup_kit();
        // The instance refused the date of birth as under its minimum age: registration is
        // blocked on this machine for a day (#1352, `markAgeBlocked`).
        if self.session.registration.take_age_refusal() {
            let until = self.machine.clock.now().unix_millis().saturating_add(
                i64::try_from(crate::registration::AGE_BLOCK.as_millis()).unwrap_or(i64::MAX),
            );
            if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                settings.age_block_until = fluxer_proto::Timestamp::from_unix_millis(until);
                effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
                    settings.clone(),
                ))));
            }
        }

        if self.stale {
            // Cached data lives until the live `READY` (which replaces it below; clearing
            // first keeps the reducers that merge from mixing the two), until the attempt
            // to use the stored token ends, or until the token turns out to be another
            // account's.
            let live_ready =
                logged_in && matches!(&event, CoreEvent::Gateway(GatewayEvent::Ready(_)));
            let attempt_over = !logged_in && !self.session.is_restoring();
            let other_account = self
                .session
                .user()
                .is_some_and(|user| Some(user.id) != self.stale_user);
            if live_ready || attempt_over || other_account {
                self.guilds.clear();
                self.channels.clear();
                self.users.clear();
                self.presence.clear();
                self.read_state = ReadStates::default();
                if !live_ready {
                    self.session.user_settings = None;
                }
                self.stale = false;
                self.stale_user = None;
            }
        }

        if let CoreEvent::Persisted(PersistResult::Loaded {
            settings,
            cached_ready,
            ..
        }) = &event
        {
            let settings = persist::load(settings, &mut Arc::make_mut(&mut self.machine).ui);
            self.voice
                .load_settings(&mut Arc::make_mut(&mut self.machine).voice, &settings);
            self.switcher.load_visits(&settings.navigation);
            self.ui
                .load_last_channels(&settings.navigation.selected_channels);
            Arc::make_mut(&mut self.machine).utc_offset = settings.utc_offset();
            self.chat
                .load_local(&settings.chat, self.machine.utc_offset);
            self.chat.video.load_volume(settings.media);
            self.chat.media.load_rates(settings.media_rates);
            // The machine's half and this account's (multi-instance plan, Task 5).
            let (machine, local) = settings.split();
            Arc::make_mut(&mut self.machine).settings = Some(machine);
            self.local = Some(local);
            // Only with a token being checked: without one the cache is nobody's.
            if self.session.is_restoring()
                && let Some(ready) = cached_ready
            {
                let cached = CoreEvent::Gateway(GatewayEvent::Ready(ready.clone()));
                if let CoreEvent::Gateway(gateway_event) = &cached {
                    self.guilds.reduce(gateway_event);
                    self.channels.reduce(gateway_event);
                }
                self.users.reduce(&cached);
                self.presence.reduce(&cached);
                self.read_state
                    .reduce(&cached, ready.user.id, &self.channels, &mut effects);
                // The guild rail's order is part of the account's settings.
                self.session.user_settings = Some(ready.user_settings.clone());
                // The last session of the run before: its voice connections are this
                // client's leftovers, not another device (#1539).
                self.voice.remember_previous_session(&ready.session_id);
                self.stale = true;
                self.stale_user = Some(ready.user.id);
            }
        }

        if let CoreEvent::SystemUtcOffset { minutes } = event {
            // One no time zone has is UTC, as at load.
            Arc::make_mut(&mut self.machine).utc_offset =
                UtcOffset::from_whole_seconds(i32::from(minutes) * 60).unwrap_or(UtcOffset::UTC);
            self.chat.search.utc_offset = self.machine.utc_offset;
            if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                settings.utc_offset_minutes = minutes;
            }
        }

        if let CoreEvent::Gateway(gateway_event) = &event {
            // A dispatch that was on its way when the session ended must not repopulate it.
            if logged_in {
                self.guilds.reduce(gateway_event);
                self.member_lists.reduce(gateway_event);
                self.channels.reduce(gateway_event);
                // `PASSIVE_UPDATES` raises last message ids (Daily use 24).
                crate::read_state::apply_passive(&mut self.channels, gateway_event);
                self.voice.reduce(gateway_event);
            } else {
                tracing::debug!("dropping a gateway dispatch received while logged out");
            }
        }
        // A member fetched with a profile fills the member cache where it has a gap
        // (`GuildMembers.hydrateIfMissing`); member moderation fetches the member it acts on
        // this way (Server administration 13).
        if logged_in
            && let CoreEvent::Api(ApiResult::Profile {
                guild_id: Some(guild_id),
                profile,
                ..
            }) = &event
            && let Some(member) = &profile.guild_member
        {
            self.guilds.hydrate_member(*guild_id, member);
        }
        if logged_in
            && let CoreEvent::Api(ApiResult::SelfAssignableRoleSectionsUpdated {
                guild_id,
                sections,
            }) = &event
            && let Some(record) = self.guilds.by_id.get_mut(guild_id)
        {
            record.guild.self_assignable_role_sections.clone_from(sections);
        }
        // The voice settings, the devices and the push-to-talk key belong to the machine:
        // they are followed logged in or not, and before the connection reads them.
        self.voice.reduce_settings(
            &mut Arc::make_mut(&mut self.machine).voice,
            &event,
            &self.channels,
            &mut effects,
        );
        Arc::make_mut(&mut self.machine)
            .voice
            .reduce_transmit(&event, &mut effects);
        if was_logged_in && !logged_in {
            // Another account may log in next; nothing of this one may leak into it. The
            // machine's microphone test and push-to-talk are another account's to end when
            // that one owns the call or is in front (review of plan Task 10, #1345).
            let machine_voice = self.owns_machine_voice();
            self.guilds.clear();
            self.member_lists.clear();
            self.channels.clear();
            self.voice.clear_account(
                &mut Arc::make_mut(&mut self.machine).voice,
                machine_voice,
                &mut effects,
            );
        }
        // After a live READY, a cached one, or a policy that arrives once the cache is shown.
        if matches!(
            &event,
            CoreEvent::Gateway(GatewayEvent::Ready(_))
                | CoreEvent::Api(ApiResult::Discover(_) | ApiResult::Discovered { .. })
                | CoreEvent::Persisted(PersistResult::Loaded { .. })
        ) {
            self.channels
                .sync_personal_notes(self.session.personal_notes_enabled);
        }

        // Messages, typing and read markers belong to an account: they are reduced only
        // while one is logged in and forgotten as soon as it is not.
        if let Some(me) = self.session.user() {
            // A `SendDraft` with text in `ui.drafts` takes the Foundation path in `Messages`;
            // the composer handles the others (Text chat 11).
            let legacy_send = matches!(
                &event,
                CoreEvent::User(UserAction::SendDraft(channel))
                    if !self.ui.draft(*channel).trim().is_empty()
            );
            // The drafts of the last run are back once someone is logged in, also when the
            // settings file arrives after the login (#347): before the first save could
            // write over them. A draft typed meanwhile is kept.
            let loaded = matches!(&event, CoreEvent::Persisted(PersistResult::Loaded { .. }));
            if (!was_logged_in || loaded)
                && let Some(local) = &self.local
            {
                self.chat.composer.load_drafts(&local.drafts);
            }
            self.messages
                .reduce(&event, me, &mut self.channels, &mut self.ui, &mut effects);
            self.typing
                .reduce(&event, me.id, &self.channels, &mut effects);
            self.read_state
                .reduce(&event, me.id, &self.channels, &mut effects);
            if let Some(channel_id) = live_mention {
                self.read_state.add_mention(channel_id);
            }
            if let Some(ack) = manual_ack {
                let channel = ack.channel_id;
                let id = self.read_state.start_manual_ack(ack, &mut effects);
                // Its count is asked for once the server has the new marker (unread counts
                // spec §7.3).
                self.unread_counts.hold_for_ack(channel, id);
            }
            // After the read markers and `PASSIVE_UPDATES` (unread counts spec §7.2). Kept on
            // the READY's answer, which survives a disconnect, so the numbers do not flicker.
            self.unread_counts.reduce(
                &event,
                &crate::unread_counts::View {
                    me: me.id,
                    read_state: &self.read_state,
                    channels: &self.channels,
                    kept: self.session.unread_counts,
                    before: unread_before,
                },
            );
            // After the voice states took the event in: the connection reads its own state.
            self.voice.reduce_connection(
                &mut Arc::make_mut(&mut self.machine).voice,
                &event,
                me.id,
                &self.channels,
                &self.guilds,
                self.notif_settings.clock(),
                &mut effects,
            );
            // After the connection: what rings depends on where it is.
            self.voice.reduce_calls(
                &self.machine.voice,
                &event,
                me.id,
                &self.channels,
                &mut effects,
            );
            // After the connection and the live room: what plays depends on where it is.
            let entrance_enabled = crate::voice::entrance_sounds_enabled(&self.session);
            self.voice.reduce_soundboard(
                &self.machine.voice,
                &event,
                me.id,
                self.notif_settings.now(),
                (&self.guilds, &self.channels),
                self.session.soundboard.is_supported(),
                entrance_enabled,
                &mut effects,
            );
            self.voice
                .reduce_moderation(&event, &self.guilds, &self.channels, &mut effects);
            // After the connection and the live room: streams follow both.
            let quality =
                QualityEntitlement::resolve(&self.session, &self.ui, &self.guilds, &self.channels);
            // "Stream <game>" (Game activity plan Task 14): only while it was offered.
            if let Some(profile) = quick_share {
                self.voice.quick_share(
                    &self.machine.voice,
                    profile,
                    me.id,
                    &self.guilds,
                    &self.channels,
                    quality,
                    &mut effects,
                );
            }
            self.voice.reduce_streams(
                &mut Arc::make_mut(&mut self.machine).voice,
                &event,
                me.id,
                &self.guilds,
                &self.channels,
                quality,
                &mut effects,
            );
            // After the connection and the live room: the camera follows both (Camera
            // plan, Task 5: a stub until Tasks 7 and 8).
            self.voice
                .reduce_camera(&self.machine.voice, &event, &mut effects);
            // The own camera (Camera plan, Task 7): after the connection, the live room and
            // the screen share, whose op 4s it keeps saying `self_video`.
            self.voice.reduce_own_camera(
                &mut Arc::make_mut(&mut self.machine).voice,
                &event,
                me.id,
                &self.guilds,
                &self.channels,
                quality,
                &mut effects,
            );
            // The stream details panel (#1166): after the share and the cameras, whose
            // publications it reads.
            self.voice.reduce_stream_details(&event, &mut effects);
            // "Open DM" with a blocked user asks first (Daily use 18): the profiles, which
            // open DMs, do not see it until it is confirmed.
            follow_ups = if crate::chat::dms::hold_blocked_dm(
                &event,
                &self.social,
                &mut self.chat.confirm,
            ) {
                Vec::new()
            } else {
                self.profiles.reduce(&event, &self.channels, &mut effects)
            };
            // The daily-use domains (Daily use 11b); before text chat, which reads the
            // relationships.
            self.notif_settings
                .reduce(&event, &self.channels, &mut effects);
            // The user's own status (Daily use 14), on the store's one clock; after the voice
            // domains, whose transmitted voice counts as activity (#1008). Its op 3 goes out
            // once, after the games reducer (below): sent from here it carried the game as the
            // store stood before this event (#1488).
            let transmitting = self.voice.transmitting_voice(&self.machine.voice);
            self.presence.reduce_own_unsent(
                &event,
                self.notif_settings.now(),
                self.notif_settings.monotonic(),
                transmitting,
                &mut effects,
            );
            // After the own status, which keeps the inactive time: the move to the server's
            // AFK channel (#1554).
            self.voice.reduce_afk(
                &self.machine.voice,
                &event,
                &crate::voice::afk::AfkInput {
                    guilds: &self.guilds,
                    inactive: self.presence.inactive_for(self.notif_settings.now()),
                    transmitting,
                },
                &mut effects,
            );
            // The menus' copy rows (Daily use 17).
            crate::menus::channel::reduce(&event, &self.session, &self.channels, &mut effects);
            // "Copy username" of the full profile (#629).
            if let CoreEvent::User(UserAction::CopyUsername(user_id)) = &event
                && let Some(user) = self.users.get(*user_id)
            {
                effects.push(crate::effect::Effect::Clipboard(
                    crate::chat::port::ClipboardWrite::Text(crate::selectors::profile::user_tag(
                        user,
                        self.session.unique_usernames,
                    )),
                ));
            }
            // Relationship actions ask with the store's confirm (Daily use 15).
            self.social
                .reduce(&event, &self.session, &mut self.chat.confirm, &mut effects);
            // "Leave community" asks with the store's confirm (Daily use 16b).
            self.invites.reduce(
                &event,
                &InviteCtx {
                    session: &self.session,
                    guilds: &self.guilds,
                    channels: &self.channels,
                },
                &mut self.chat.confirm,
                &mut effects,
            );
            // An accepted invite opens its channel, a created guild its system channel, and
            // a guild left goes as its `GUILD_DELETE` would.
            follow_ups.extend(self.invites.take_follow_ups());
            // A created channel opens once its `CHANNEL_CREATE` is in (#663).
            self.channel_create.reduce(
                &event,
                &CreateCtx {
                    session: &self.session,
                    guilds: &self.guilds,
                    channels: &self.channels,
                    thread_guilds: &self.chat.threads.enabled,
                },
                &mut effects,
            );
            follow_ups.extend(self.channel_create.take_follow_ups());
            // Server administration (Server administration 9a); its confirms are the store's.
            admin::reduce(
                &mut self.admin,
                &event,
                &AdminCtx {
                    session: &self.session,
                    guilds: &self.guilds,
                    channels: &self.channels,
                    users: &self.users,
                    thread_guilds: &self.chat.threads.enabled,
                    now: self.notif_settings.now(),
                    selected_channel: self.ui.selected_channel,
                },
                &mut self.chat.confirm,
                &mut effects,
            );
            // A duplicated channel opens; a deleted open channel gives way to the guild's
            // first (Server administration 16).
            follow_ups.extend(self.admin.channel_admin.take_follow_ups());
            // Settings → Profile (Profile plan, Task 3): after the session, which took the
            // saved user, and after the identity check. The community form is told which
            // guilds the user is in and whether they may change their own nickname in the
            // scope's (the member menu's answer; Community profiles plan Decision 7).
            let may_change_nickname = match (self.profile_edit.scope, self.session.user()) {
                (profile_edit::community::ProfileScope::Community(guild_id), Some(me)) => {
                    admin::perms::moderation_caps(self, guild_id, me.id).nickname
                }
                _ => false,
            };
            let guilds = &self.guilds;
            let in_guild = |guild_id| guilds.by_id.contains_key(&guild_id);
            profile_edit::reduce(
                &mut self.profile_edit,
                &event,
                &self.session,
                &self.ui,
                &profile_edit::community::reduce::Inputs {
                    in_guild: &in_guild,
                    may_change_nickname,
                },
                &mut self.admin.toast,
                &mut effects,
            );
            // The username modal (Profile plan, Task 6): after the identity check, which
            // reports how its request fared.
            profile_edit::username::reduce(
                &mut self.profile_edit,
                &event,
                &self.session,
                &mut self.admin,
                &mut effects,
            );
            // The user settings (Settings plan, Task 5): after the identity check, whose
            // account outcomes it takes.
            crate::settings::reduce(
                &mut self.user_settings,
                &event,
                &mut self.admin,
                &mut effects,
            );
            follow_ups.extend(self.user_settings.take_follow_ups());
            // How the pickers' writes through the queue ended, before the text chat takes
            // the answer's snapshot (#1212).
            for outcome in self.user_settings.queue.take_picker_outcomes() {
                self.chat.expressions.picker_outcome(outcome);
            }
            // Settings → Privacy and the data requests (Settings plan, Task 17).
            crate::settings::reduce_privacy(
                &mut self.user_settings,
                &event,
                &self.guilds,
                self.session.user(),
                &self.ui,
                &mut self.admin,
                &mut effects,
            );
            follow_ups.extend(self.user_settings.take_follow_ups());
            // The account and security machines (Settings plan, Task 13): after the settings
            // reducer, which took the identity check's account outcomes.
            crate::settings::account::reduce(
                &mut self.user_settings,
                &event,
                &crate::settings::account::AccountCtx {
                    session: &self.session,
                    guilds: &self.guilds,
                    last_settings_tab: self.ui.last_settings_tab,
                },
                &mut self.admin,
                &mut effects,
            );
            // A sign-up on a username instance: the new account's recovery kit, made with its
            // password and shown at once (#1352, `offerRecoveryKit`).
            if let Some(password) = signup_kit {
                crate::settings::account::offer_signup_kit(
                    &mut self.user_settings.account,
                    password,
                    &mut self.admin,
                    &mut effects,
                );
            }
            follow_ups.extend(self.switcher.reduce(&event, switcher_rows.as_deref()));
            follow_ups.extend(KeyNav::reduce(nav_step, &mut self.ui, &mut self.chat.nav));
            let report_ctx = report::ReportCtx {
                me: me.id,
                session: &self.session,
                channels: &self.channels,
                messages: &self.messages,
                social: &self.social,
            };
            follow_ups.extend(report::reduce(
                &mut self.report,
                &event,
                &report_ctx,
                &mut effects,
            ));
            crate::record_debug::reduce(&mut self.record_debug, &event);
            // After the messages, the read markers and the profiles: text chat reads them.
            let ctx = ChatCtx {
                legacy_send,
                now: self.notif_settings.now(),
                me,
                session: &self.session,
                guilds: &self.guilds,
                channels: &self.channels,
                messages: &self.messages,
                read_state: &self.read_state,
                users: &self.users,
                ui: &self.ui,
                social: &self.social,
                soundboard_favourites: &self.voice.soundboard.favourites,
                soundboard_synced: self.voice.soundboard.favourites_synced,
                sequential_file_send: crate::settings::accessibility::values(
                    self.user_settings
                        .queue
                        .prefs()
                        .map(|prefs| &prefs.accessibility),
                )
                .sequential_file_send,
                tts_command: crate::settings::accessibility::values(
                    self.user_settings
                        .queue
                        .prefs()
                        .map(|prefs| &prefs.accessibility),
                )
                .enable_tts_command,
                voice_capture: self
                    .voice
                    .capture_config(&self.machine.voice, &self.channels),
                voice_note_busy: self.machine.voice.voice_note_busy && !self.chat.voice_note.busy(),
                monotonic_now: self.notif_settings.monotonic(),
            };
            chat::reduce(&mut self.chat, &event, &ctx, &mut effects);
            let owns_call = self.owns_call();
            sync_voice_note(
                &mut self.chat,
                &mut self.voice,
                &mut self.machine,
                owns_call,
                &mut effects,
            );
            // The pickers' synced members go out through the settings queue (#1212).
            if let Some((ticket, parts)) = self.chat.expressions.take_picker_write() {
                self.user_settings
                    .queue
                    .change_picker(ticket, parts, &mut effects);
            }
            // So does the chat settings' `sanitize_urls` (#1212).
            chat::settings::hand_prefs_writes(
                &mut self.chat.display,
                &mut self.user_settings.queue,
                &mut effects,
            );
            // After the profiles' (a DM they opened is in the store before it is selected).
            follow_ups.extend(self.chat.dms.take_follow_ups());
            // A thread fetched to be opened opens once it is in the store (Text chat 38).
            follow_ups.extend(self.chat.threads.take_follow_ups());
            // A forum post just created opens (Text chat 39).
            follow_ups.extend(self.chat.forums.take_follow_ups());
            // "Apply to all communities" sets every guild's "Hide muted channels" (Daily use 22c).
            follow_ups.extend(self.chat.display.take_follow_ups());
            // The synced soundboard favourites: the text chat's expressions decide (#92).
            // The local settings save both the list and, once, that it is in step.
            if let Some(favourites) = self.chat.expressions.take_soundboard_adopt() {
                self.voice.soundboard.favourites = favourites;
            }
            if !self.voice.soundboard.favourites_synced
                && self
                    .chat
                    .expressions
                    .soundboard_in_step(&self.voice.soundboard.favourites)
            {
                self.voice.soundboard.favourites_synced = true;
            }
            // Threads are channels: the rest of the store finds them there.
            if self.chat.threads.take_changed() {
                self.channels.sync_threads(&self.chat.threads);
            }
            // A send with files started by this event shows its message at once.
            for message in self.chat.uploads.take_started_messages() {
                self.messages.show_upload(message);
            }
            // The composer's sends become pending messages.
            for (channel_id, request, preview) in self.chat.composer.take_outbox() {
                self.messages.send_request(
                    channel_id,
                    request,
                    preview,
                    me,
                    &self.channels,
                    &mut effects,
                );
            }
            // The drafts are written 400 ms after the last change.
            if let Some(drafts) = self.chat.composer.take_due_drafts()
                && let Some(local) = &mut self.local
                && local.drafts != drafts
            {
                local.drafts = drafts;
                effects.push(Effect::Persist(PersistOp::SaveAccountLocal(Box::new(
                    local.clone(),
                ))));
            }
            // After the settings, which say whether the DM list shows previews: the hover
            // preload and the previews' preload (#1259).
            let previews = Self::dm_previews_shown(&self.user_settings);
            self.messages.reduce_preload(
                &event,
                &crate::messages::preload::PreloadCtx {
                    me: me.id,
                    guilds: &self.guilds,
                    channels: &self.channels,
                    connected: matches!(self.session.gateway, crate::GatewayState::Ready { .. }),
                    previews,
                    previews_before,
                },
                &mut effects,
            );
            // The member cosmetics (Member cosmetics plan, Task 20): after the session (the
            // capability) and the guilds (the rail order) took the event in.
            let rail = if matches!(&event, CoreEvent::User(UserAction::OpenCosmeticsPicker(_))) {
                crate::selectors::sidebar::guild_order(self)
            } else {
                Vec::new()
            };
            let cosmetics_ctx = crate::cosmetics::CosmeticsCtx {
                supported: self.cosmetics_supported(),
                clock: self.machine.clock,
                shown_clock: self.notif_settings.clock(),
                rail: &rail,
                guilds: &self.guilds,
                me: self.session.user().map(|user| user.id),
                banners_tab: self
                    .admin
                    .guild_settings
                    .as_ref()
                    .filter(|open| open.tab == crate::admin::guild::GuildTab::Banners)
                    .map(|open| open.guild_id),
                settings_guild: self.admin.guild_settings.as_ref().map(|open| open.guild_id),
                host: self.session.instance.host_str(),
                personal: self.session.personal_nameplates && self.cosmetics_supported(),
                personal_live: self.personal_nameplates_live(),
                flags_live: self.flag_banners_live(),
                flags: self.flag_banners_shown(),
                endpoints: match &self.session.auth {
                    crate::session::Auth::LoggedIn { endpoints, .. } => Some(endpoints),
                    _ => None,
                },
            };
            self.cosmetics.reduce(&event, &cosmetics_ctx, &mut effects);
            let tags_live = self.guild_tags_live();
            let opened_profile =
                crate::settings::account::opened_tab(&event, self.ui.last_settings_tab)
                    == Some(crate::SettingsTab::MyProfile);
            self.guild_tags
                .reduce(&event, tags_live, opened_profile, &mut effects);
        } else {
            self.cosmetics.forget();
            self.guild_tags.clear();
            self.profiles.clear();
            self.notif_settings = NotifSettings::default();
            // The reset must not drop the machine's clock (a fixed clock in tests and recordings).
            self.notif_settings.set_clock(self.machine.clock);
            self.social.clear();
            self.invites.clear();
            self.channel_create.clear();
            self.switcher.clear_account();
            self.report = None;
            self.admin = Admin::default();
            // A dirty draft and the username modal go with the account (spec §6.2).
            self.profile_edit = ProfileEdit::default();
            self.user_settings = UserSettingsState::default();
            // The playback runtime closes what the account had open.
            self.chat.video.close_all(&mut effects);
            self.chat.media.close_all(&mut effects);
            // A voice message's encoded file goes with its job (spec §9.2), and a recording
            // is discarded (spec §5.7).
            self.chat.uploads.delete_voice_files(&mut effects);
            self.chat.voice_note.logout(&mut effects);
            let owns_call = self.owns_call();
            sync_voice_note(
                &mut self.chat,
                &mut self.voice,
                &mut self.machine,
                owns_call,
                &mut effects,
            );
            self.chat.clear_account();
            self.messages = Messages::default();
            self.typing = TypingState::default();
            self.unread_counts.clear();
            // Cached read markers stay while the stored token is being checked.
            if !self.stale {
                self.read_state = ReadStates::default();
            }
        }
        if self.session.user().is_some() {
            // The probe's list is the picker's default sounds (#1407).
            if let Some(sounds) = self.session.take_probed_sounds() {
                self.voice.soundboard.load_defaults(&sounds);
            }
            // Joining voice (a channel or a call) asks again whether the instance has the
            // soundboard, while that is unknown (#1407).
            if !was_joining_voice && self.voice.connection.target().is_some() {
                self.session.joined_voice(&mut effects);
            }
        }

        // After the connection, which starts and stops the capture.
        self.voice.sync_capture(
            &mut Arc::make_mut(&mut self.machine).voice,
            &self.channels,
            &mut effects,
        );

        self.users.reduce(&event);
        // The own worn tag the wear answer names (#1530).
        if let CoreEvent::Api(ApiResult::GuildTagWorn { tag: Some(tag), .. }) = &event
            && let Some(me) = self.session.user().map(|user| user.id)
        {
            self.users.set_own_tag(me, tag);
        }
        self.presence.reduce(&event);
        // After the messages reducer, which reads the draft on `SendDraft`: this one
        // removes it.
        self.ui.reduce(&event);
        // The window's part: the sidebar's width, the focus, the reduced motion.
        let at = self.notif_settings.now();
        Arc::make_mut(&mut self.machine).ui.reduce(&event, at);
        // The time since the last input, which every account's presence reads (spec §9).
        if let CoreEvent::Idle(state) = &event
            && self.machine.idle_for != state.idle_for
        {
            Arc::make_mut(&mut self.machine).idle_for = state.idle_for;
        }
        // The members page is what the main area shows in place of a channel (Server
        // administration 15).
        self.ui.follow_members_page(&mut self.admin.members_page);
        // After the selection: a channel opened is a visit, kept for the quick switcher,
        // and a view, kept for Alt+←/→; the last channel per guild is kept in
        // `[navigation]` (Daily use 20). One write carries both.
        if self.session.user().is_some() {
            if !was_logged_in && let Some(settings) = &self.local {
                // A logout forgot them; the file did not.
                self.ui
                    .load_last_channels(&settings.navigation.selected_channels);
                start_place::begin(&mut self.ui, settings.navigation.last_location);
            }
            let live_ready =
                logged_in && matches!(&event, CoreEvent::Gateway(GatewayEvent::Ready(_)));
            if live_ready {
                self.ui.drop_gone_channels(&self.channels, &self.guilds);
            } else if self.stale && !was_logged_in {
                // Cached READY knows some private channels, but cannot prove unknown ones gone.
                self.ui.drop_private_guild_channels(&self.channels);
            }
            // The start goes back to the place of the last quit (#615); the place on screen
            // is kept once it has, and once the events that take it there are applied.
            let restoring = match self.session.user() {
                Some(me) => start_place::reduce(
                    &mut self.ui,
                    &start_place::StartCtx {
                        guilds: &self.guilds,
                        channels: &self.channels,
                        me: me.id,
                        stale: self.stale,
                        live_ready,
                    },
                ),
                None => Vec::new(),
            };
            let keep_place = start_place::keeps_place(&self.ui) && restoring.is_empty();
            follow_ups.extend(restoring);
            self.keynav.follow(&self.ui);
            if let Some(channel) = self.ui.selected_channel
                && self.ui.selected_channel != selected_before
            {
                self.chat
                    .nav
                    .history
                    .record(self.ui.selected_guild, channel);
            }
            let last_channels = self.ui.last_channels();
            let place = keep_place.then(|| self.ui.location());
            let selection_op = self.local.as_mut().and_then(|settings| {
                let last_location = place.or(settings.navigation.last_location);
                (settings.navigation.selected_channels != last_channels
                    || settings.navigation.last_location != last_location)
                    .then(|| {
                        settings.set_navigation(crate::persist::NavigationStored {
                            selected_channels: last_channels,
                            recent_visits: settings.navigation.recent_visits.clone(),
                            last_location,
                        })
                    })
                    .flatten()
            });
            let now = u64::try_from(self.notif_settings.now().unix_millis()).unwrap_or(0);
            if let Some(op) = self
                .switcher
                .follow_selection(
                    selected_before,
                    &self.ui,
                    &self.channels,
                    now,
                    self.local.as_mut(),
                )
                .or(selection_op)
            {
                effects.push(Effect::Persist(op));
            }
        }
        // After the selection and the window focus: the channel being read is acked (#60).
        if self.session.user().is_some() {
            let reading = self.user_sees(&self.machine);
            let left_pane_visible = !self.split_hides_left_pane(&self.machine);
            self.read_state.follow_view(
                &mut self.chat.nav,
                (&self.ui, reading),
                &self.chat.media,
                &self.messages,
                &self.channels,
                left_pane_visible,
                &mut effects,
            );
        }
        // After the selection, the window focus, the thread panel and the lightbox: the video
        // players follow what the window shows (Text chat 66).
        if self.session.user().is_some() {
            follow_video(
                &mut self.chat,
                (&self.ui, &self.machine.ui),
                &self.messages,
                (&self.user_settings, self.machine.settings.as_ref()),
                &mut effects,
            );
        }
        // After the selection and the voice states: the previews of the shown channel's
        // streams are fetched.
        if let Some(me) = self.session.user() {
            self.voice.reduce_previews(
                &self.machine.voice,
                &event,
                me.id,
                self.ui.selected_channel,
                &mut effects,
            );
        }
        // After the selection: it subscribes to what is shown.
        self.member_lists.subscribe(
            &event,
            self.session.user().is_some(),
            &self.ui,
            &self.guilds,
            &self.channels,
            &mut effects,
        );
        if was_logged_in && !logged_in {
            // The next account must not see anything of this one.
            self.users.clear();
            self.presence.clear();
            self.presence.clear_own();
            self.ui.clear_account();
        }

        if let CoreEvent::User(UserAction::OpenUrl(url)) = &event {
            open_url(url, &mut effects);
        }

        // The updater asks before restarting while the user is in a call or streams (as
        // the store stood before this event: a click does not change the call).
        Arc::make_mut(&mut self.machine)
            .update
            .reduce(&event, in_call, &mut effects);
        // The desktop shell (Desktop shell plan, Task 6): before `persist`, which writes the
        // settings it changed.
        shell::reduce(
            &mut Arc::make_mut(&mut self.machine).shell,
            &event,
            &mut self.admin.toast,
            &mut effects,
        );
        // The tray's rows and availability (Desktop shell plan, Task 8).
        let machine = Arc::make_mut(&mut self.machine);
        follow_ups.extend(shell::tray::reduce(
            &mut machine.shell,
            &machine.update,
            shell::window::in_front(&machine.ui, self.notif_settings.now()),
            &event,
            &mut effects,
        ));
        // Second launches, links and launcher tasks (Desktop shell plan, Task 10).
        follow_ups.extend(shell::instance::reduce(
            &mut Arc::make_mut(&mut self.machine).shell,
            &event,
            &shell::instance::InstanceCtx {
                was_logged_in,
                logged_in,
                now: self.notif_settings.now(),
                account: self.key,
                instance: self.session.instance.origin(),
            },
            &mut effects,
        ));

        // The keybinds, the matcher and the press actions (Desktop shell plan, Task 11):
        // after the voice reducers, whose transmit mode and key they read.
        let machine = Arc::make_mut(&mut self.machine);
        follow_ups.extend(shell::keybinds::reduce(
            &mut machine.shell,
            &machine.voice,
            &event,
        ));
        // The window rules (Task 9): they read and record the settings `persist` writes.
        let machine = Arc::make_mut(&mut self.machine);
        shell::window::reduce(
            &mut machine.shell,
            machine.settings.as_mut(),
            &event,
            &mut effects,
        );
        // A notification click raises the window and goes to its message (Daily use 24).
        follow_ups.extend(notifications::on_click(
            &event,
            &self.session,
            &self.channels,
            &self.ui,
            &mut effects,
        ));

        // The overlay (Overlay plan Task 3): after the connection, which says whether a call
        // was joined. Its settings are written by `persist`; the switch it reads is never
        // changed by the event it reduces.
        let machine = Arc::make_mut(&mut self.machine);
        overlay::reduce(
            &mut machine.overlay,
            machine.settings.as_ref().map(|settings| &*settings.overlay),
            &event,
            overlay::joined_call(call_before, &self.voice.connection),
            &mut effects,
        );

        // The media volume is written 500 ms after its last change (#427).
        if let Some(volume) = self.chat.video.take_due_volume()
            && let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut()
            && settings.media != volume
        {
            settings.media = volume;
            effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
                settings.clone(),
            ))));
        }
        // Last: it writes the state this event produced.
        let machine = Arc::make_mut(&mut self.machine);
        persist::reduce(
            &event,
            &mut machine.settings,
            &mut self.local,
            &self.session,
            &machine.ui,
            &self.voice,
            &machine.voice,
            &self.chat,
            &machine.shell.keybinds,
            logged_in,
            &mut effects,
        );
        // A machine-local motion switch is in the settings only now: the GIFVs follow it in
        // the same event (#1228).
        if self.session.user().is_some()
            && matches!(
                &event,
                CoreEvent::User(UserAction::Settings(
                    crate::settings::SettingsAction::Local(_)
                ))
            )
        {
            follow_video(
                &mut self.chat,
                (&self.ui, &self.machine.ui),
                &self.messages,
                (&self.user_settings, self.machine.settings.as_ref()),
                &mut effects,
            );
        }
        // Game activity (Game activity plan Task 5): after `persist`, whose settings hold the
        // switch this event flipped and the list it changed.
        let machine = Arc::make_mut(&mut self.machine);
        games::reduce(
            &mut machine.games,
            detect_before,
            machine.settings.as_ref().map(|settings| &*settings.games),
            &event,
            &mut effects,
        );
        // Streaming privacy (Settings plan, Task 21): after `persist`, whose settings hold the
        // switch this event flipped; before the game activity, which it masks.
        let machine = Arc::make_mut(&mut self.machine);
        crate::settings::streamer::reduce(
            &mut machine.streamer,
            streamer_auto_before,
            machine.settings.as_ref(),
            &event,
            &mut effects,
        );
        follow_ups.extend(crate::settings::streamer::follow_ups(&event));
        // The own presence's op 3 with its game activity (Game activity plan Task 6), the one
        // frame of the event: after the games reducer and `persist`, which hold the scan and
        // the switches this event changed (#1488).
        if self.session.user().is_some() {
            let now = self.notif_settings.now();
            let (supported, wanted) = games::rules::frame_input(
                &self.session,
                self.machine
                    .settings
                    .as_ref()
                    .map(|settings| &*settings.games),
                &self.machine.games,
                crate::settings::streamer::active_in(
                    self.machine.settings.as_ref(),
                    &self.machine.streamer,
                ),
                now,
            );
            self.presence.sync_activity(
                supported,
                wanted,
                now,
                self.notif_settings.monotonic(),
                &mut effects,
            );
        }
        // The own game's icon (game icons client plan Task 3): after the op 3, whose app id
        // it asks about; it forgets everything while logged out or without the capability.
        games::icons::reduce(self, &event, &mut effects);
        // Autostart (Desktop shell plan, Task 16): after `persist`, whose settings hold the
        // switch this event flipped.
        let machine = Arc::make_mut(&mut self.machine);
        shell::autostart::reduce(
            &mut machine.shell,
            machine.settings.as_ref(),
            &event,
            &mut effects,
        );
        // System-wide shortcuts (Desktop shell plan, Task 12): after `persist` (the direct
        // input switch) and the keybinds (the bindings and the recorder this event left).
        let machine = Arc::make_mut(&mut self.machine);
        follow_ups.extend(shell::system_shortcuts::reduce(
            &mut machine.shell,
            machine.settings.as_ref(),
            &event,
            &mut effects,
        ));
        // The update settings the user changed (Text chat 71).
        if matches!(&event, CoreEvent::User(UserAction::Update(_)))
            && self
                .machine
                .settings
                .as_ref()
                .is_some_and(|settings| settings.update != self.machine.update.settings_view)
        {
            let machine = Arc::make_mut(&mut self.machine);
            if let Some(settings) = machine.settings.as_mut() {
                settings.update = machine.update.settings_view;
                effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
                    settings.clone(),
                ))));
            }
        }
        // After every reducer, `follow_view` included (it moves a "Mark as unread"'s
        // marker): the unread counts that are not known are asked for (unread counts spec
        // §7.4).
        crate::unread_counts::plan(self, &mut effects);

        let mut effects = effects.finish();
        // The notification sounds' switches and master volume, and their preview (Desktop
        // shell plan, Task 14): every sound the reducers asked for passes them.
        shell::notif_prefs::follow(&ClientView::solo(self), &event, &mut effects);
        // The voice channel to go back to after the updater's restart (#784): written before
        // an install that relaunches, read at the next start's first live `READY`.
        self.follow_rejoin(
            &event,
            was_logged_in,
            logged_in,
            &mut effects,
            &mut follow_ups,
        );
        // After the session (which connects) and the voice settings (which say how).
        self.sync_e2ee_capability(&mut effects);
        // Reads the whole store as this event left it, so it comes after the reducers.
        // As the account it is: a store among several is not always the one in front.
        let notification =
            notifications::notification_for(&ClientView::of_account(self), self.key, &event);
        let notified = notification.is_some();
        if let Some(notification) = notification {
            effects.push(Effect::Notify(notification));
        }
        // The badge, the attention request and the system's sound state (Desktop shell plan,
        // Task 13), then the tray, which shows the store this event left, the badge included
        // (Desktop shell plan, Task 8). They read the client view and write the machine's
        // shell state (multi-instance plan, Task 11).
        self.follow_shell(&event, notified, &mut effects);
        // Last: nothing personal leaves without this connection's READY (personal name
        // banners client plan, Decision 1). A request held back is answered as failed.
        let live = self.personal_nameplates_live();
        follow_ups.extend(crate::effect::gate_personal(
            &mut effects,
            live,
            self.flag_banners_live(),
        ));
        // Nor any flag (#1528), under the same rule.
        let live = self.flag_banners_live();
        follow_ups.extend(crate::effect::gate_flags(&mut effects, live));
        // Nor any community tag request or switch (#1530).
        let live = self.guild_tags_live();
        follow_ups.extend(crate::effect::gate_tags(&mut effects, live));
        // Nor either community banner switch (#1541).
        let live = self.session.nameplate_switches_live();
        follow_ups.extend(crate::effect::gate_switches(&mut effects, live));
        (effects, follow_ups)
    }
}

impl App {
    /// The badge and the tray over the store's solo view, under its own key: they write a copy of the machine's
    /// shell state while the view reads the store, and the copy goes back only when it
    /// changed, so the machine is not copied for an event that changes neither.
    ///
    /// A store among several ([`App::aggregates_itself`] false) sees only itself: it keeps
    /// the sound state and the attention request, and leaves the badge and the tray to the
    /// [`Client`](crate::Client), which sums them over every account (multi-instance spec §7).
    fn follow_shell(&mut self, event: &CoreEvent, notified: bool, effects: &mut Vec<Effect>) {
        let mut shell = self.machine.shell.clone();
        {
            // [`ClientView::solo`] keyed by the store's own key: the only account left need
            // not be the first, and the tray lists it by its key (review of PR #1395).
            let key = self.key;
            let view = ClientView {
                machine: &self.machine,
                accounts: vec![(key, &*self)],
                front: Some(key),
            };
            if self.aggregates_itself() {
                shell::badge::follow(&view, &mut shell, event, Some(key), notified, effects);
                shell::tray::sync(&view, &mut shell, effects);
            } else {
                shell::badge::follow_window_only(&view, &mut shell, event, notified, effects);
            }
        }
        if shell != self.machine.shell {
            Arc::make_mut(&mut self.machine).shell = shell;
        }
    }

    /// Whether this store is the whole client, so its badge and tray are the client's: a
    /// store on its own, or the only account the machine lists. A store among several, or
    /// one being added next to a listed account, is not ([`Machine::accounts`] names another
    /// key).
    ///
    /// [`Machine::accounts`]: crate::Machine::accounts
    pub(crate) fn aggregates_itself(&self) -> bool {
        self.machine
            .accounts
            .iter()
            .all(|brief| brief.key == self.key)
            && self.machine.adding.is_none_or(|adding| adding == self.key)
    }

    /// Whether the user can see this account under `machine`: the window is focused and the
    /// account is shown: the one being added, else the one in front (or there is no front, a
    /// store on its own). Only then is the open channel being read and acked (#1372; finding
    /// 7 of the branch review: not behind "Add an account").
    fn user_sees(&self, machine: &Machine) -> bool {
        let shown = machine.adding.or(machine.front);
        machine.ui.window_focused && shown.is_none_or(|shown| shown == self.key)
    }

    /// Whether a narrow split currently hides this account's selected left location.
    fn split_hides_left_pane(&self, machine: &Machine) -> bool {
        let Some(settings) = machine.settings.as_ref() else {
            return false;
        };
        let tabs = &settings.desktop_tabs;
        let Some(split) = tabs.split else {
            return false;
        };
        tabs.enabled
            && tabs.split_narrow_right
            && tabs.active == Some(split.left)
            && tabs
                .tabs
                .iter()
                .find(|tab| tab.id == split.left)
                .is_some_and(|tab| {
                    tab.account == self.key && self.ui.selected_channel == Some(tab.channel)
                })
    }

    /// The rejoin after a restart of the app's own (#784, #1261, [`crate::rejoin`]).
    fn follow_rejoin(
        &mut self,
        event: &CoreEvent,
        was_logged_in: bool,
        logged_in: bool,
        effects: &mut Vec<Effect>,
        follow_ups: &mut Vec<CoreEvent>,
    ) {
        let now_ms = u64::try_from(self.notif_settings.now().unix_millis()).unwrap_or(0);
        let me = self.session.user().map(|user| user.id);
        let owns_machine_voice = self.owns_machine_voice();
        let key = self.key;
        // Whose an intent without a key is: the first account in rail order (spec §8).
        let first = self.machine.accounts.first().map_or(key, |brief| brief.key);
        let machine = Arc::make_mut(&mut self.machine);
        crate::rejoin::remember(
            machine.settings.as_mut(),
            (&self.voice, machine.voice.local),
            key,
            me,
            now_ms,
            effects,
        );
        machine.rejoin.note_restart(effects);
        if let Some(why) = machine.rejoin.forgets(event) {
            crate::rejoin::forget(machine.settings.as_mut(), why, effects);
        }
        // Another account's call keeps its intent (#1345).
        if was_logged_in && !logged_in && owns_machine_voice {
            crate::rejoin::forget(machine.settings.as_mut(), "logged out", effects);
        }
        let machine = Arc::make_mut(&mut self.machine);
        follow_ups.extend(machine.rejoin.reduce(
            event,
            key,
            logged_in,
            machine.settings.as_mut(),
            &mut machine.voice.local,
            now_ms,
            effects,
        ));
        if let Some(me) = me
            && logged_in
            && matches!(event, CoreEvent::Gateway(GatewayEvent::Ready(_)))
        {
            let machine = Arc::make_mut(&mut self.machine);
            follow_ups.extend(machine.rejoin.on_live_ready(
                machine.settings.as_mut(),
                (&self.voice, &mut machine.voice.local),
                &crate::rejoin::Ctx {
                    key,
                    first,
                    me,
                    guilds: &self.guilds,
                    channels: &self.channels,
                    now_ms,
                },
                effects,
            ));
        }
    }

    /// The rejoin intent this account would write before a restart of the app's own: where
    /// its connection is or is heading for (multi-instance spec §8). The
    /// [`Client`](crate::Client) asks the call's owner when another account's event restarts.
    pub(crate) fn rejoin_intent(&self) -> Option<crate::persist::VoiceRejoin> {
        let now_ms = u64::try_from(self.notif_settings.now().unix_millis()).unwrap_or(0);
        crate::rejoin::intent_of(
            (&self.voice, self.machine.voice.local),
            self.key,
            self.session.user().map(|user| user.id),
            now_ms,
        )
    }

    /// Whether the voice status reports a connected call or a stream of the user's own: an
    /// update then asks before restarting (update §4.5).
    fn in_call_or_streaming(&self) -> bool {
        let Some(me) = self.session.user() else {
            return false;
        };
        crate::selectors::voice_status(self)
            .is_some_and(|status| status.connected || status.self_stream)
            || crate::selectors::is_streaming(self, me.id)
    }
}

impl App {
    /// The local settings as one value, the machine's half and this account's joined
    /// ([`LocalSettings::join`](crate::LocalSettings::join)): what the settings file holds.
    /// `None` until the startup load.
    #[must_use]
    pub fn local_settings(&self) -> Option<crate::LocalSettings> {
        let machine = self.machine.settings.clone()?;
        let local = self.local.clone()?;
        Some(crate::LocalSettings::join(machine, local))
    }

    /// Registration is blocked on this machine now (#1352, the original's `isAgeBlocked`): an
    /// instance refused a date of birth under its minimum age less than
    /// [`AGE_BLOCK`](crate::registration::AGE_BLOCK) ago. The form shows "You need to be a
    /// little older to have an account." and is not sent.
    #[must_use]
    pub fn registration_age_blocked(&self) -> bool {
        self.machine
            .settings
            .as_ref()
            .and_then(|settings| settings.age_block_until)
            .is_some_and(|until| until > self.machine.clock.now())
    }

    /// Whether `event` asks to create an account with an emailed code: its first email, or the
    /// code itself.
    fn signs_up_by_code(&self, event: &CoreEvent) -> bool {
        let CoreEvent::User(UserAction::Identify(action)) = event else {
            return false;
        };
        match self.session.identify.step {
            IdentifyStep::NewAccount { .. } => matches!(action, IdentifyAction::SendCode),
            IdentifyStep::Code {
                purpose: fluxer_proto::EmailCodePurpose::SignUp,
            } => matches!(
                action,
                IdentifyAction::SendCode | IdentifyAction::SubmitCode { .. }
            ),
            _ => false,
        }
    }

    /// The system's offset from UTC now: every time and date the client shows is in it
    /// (#1001). The startup load reads it from the system
    /// ([`LocalSettings::utc_offset_minutes`](crate::LocalSettings::utc_offset_minutes)) and the runtime reports each change
    /// ([`CoreEvent::SystemUtcOffset`]); UTC until either, as in tests that set neither.
    #[must_use]
    pub fn utc_offset(&self) -> UtcOffset {
        self.machine.utc_offset()
    }

    /// `at` in the system's time zone ([`utc_offset`](Self::utc_offset)), for its calendar
    /// day and clock time; an instant the offset would push out of range stays in UTC
    /// (server data must never panic).
    #[must_use]
    pub fn local(&self, at: fluxer_proto::Timestamp) -> time::OffsetDateTime {
        self.machine.local(at)
    }

    /// Whether this account's server has member cosmetics:
    /// [`Session::member_cosmetics`](crate::Session::member_cosmetics), from discovery and
    /// every `READY`. Every cosmetics effect is gated on it; while it is `false` the account
    /// sends no [cosmetics request](crate::ApiRequest::is_cosmetics) and shows no cosmetics
    /// UI (Member cosmetics plan, the capability rule and Decision 8).
    #[must_use]
    pub fn cosmetics_supported(&self) -> bool {
        self.session.member_cosmetics
    }

    /// Whether this account may send a personal name banner request or field now:
    /// [`Session::personal_nameplates_live`](crate::Session::personal_nameplates_live) and
    /// member cosmetics. Every effect leaving the store is held to it.
    #[must_use]
    pub fn personal_nameplates_live(&self) -> bool {
        self.session.personal_nameplates_live() && self.cosmetics_supported()
    }

    /// The pictures of members' own banners this store still shows
    /// ([`Cosmetics::personal_urls_shown`](crate::cosmetics::Cosmetics::personal_urls_shown)
    /// at its instance's endpoints); none while signed out.
    #[must_use]
    pub fn personal_urls_shown(&self) -> std::collections::BTreeSet<url::Url> {
        match &self.session.auth {
            crate::session::Auth::LoggedIn { endpoints, .. } => {
                self.cosmetics.personal_urls_shown(endpoints)
            }
            _ => std::collections::BTreeSet::new(),
        }
    }

    /// Whether this account shows flag banners (#1528): the last live READY listed
    /// `flag_banners` ([`Session::flag_banners`](crate::Session::flag_banners)), on a server
    /// with member cosmetics. Without it no flag UI shows and no row draws a flag.
    #[must_use]
    pub fn flag_banners_shown(&self) -> bool {
        self.session.flag_banners && self.cosmetics_supported()
    }

    /// Whether this account may send a flag field or request now:
    /// [`Session::flag_banners_live`](crate::Session::flag_banners_live) and member
    /// cosmetics. Every effect leaving the store is held to it.
    #[must_use]
    pub fn flag_banners_live(&self) -> bool {
        self.session.flag_banners_live() && self.cosmetics_supported()
    }

    /// Whether this account shows community tags (#1530): the last live READY listed
    /// `guild_tags` ([`Session::guild_tags`](crate::Session::guild_tags)). Without it no tag
    /// UI shows and no chip is drawn, whatever a payload carries.
    #[must_use]
    pub fn guild_tags_shown(&self) -> bool {
        self.session.guild_tags
    }

    /// Whether this account counts unread messages (unread counts spec §5.1):
    /// [`Session::unread_counts_live`](crate::Session::unread_counts_live), the last live
    /// READY listed `unread_counts` and the gateway is live on its connection. Without it no
    /// number is drawn, no `unread_count` of a payload is used and no
    /// [`ApiRequest::UnreadCounts`](crate::ApiRequest::UnreadCounts) is sent.
    #[must_use]
    pub fn unread_counts_supported(&self) -> bool {
        self.session.unread_counts_live()
    }

    /// Sends an unread counts request for `channels` now, as the planner does (unread
    /// counts spec §7.4), and returns its effect; nothing without
    /// [`unread_counts_supported`](Self::unread_counts_supported) or while one is under way.
    /// For tests of the store (unread counts plan, Task 11), on a store used on its own (ids
    /// from [`App::apply`]'s counter).
    #[doc(hidden)]
    pub fn request_unread_counts(&mut self, channels: &[Snowflake]) -> Vec<Effect> {
        if !self.unread_counts_supported() {
            return Vec::new();
        }
        let mut next_id = self.next_effect_id;
        let mut effects = Effects::new(&mut next_id);
        self.unread_counts
            .start_request(channels.iter().copied(), &mut effects);
        let out = effects.finish();
        self.next_effect_id = next_id;
        out
    }

    /// Stops the unread count planner (unread counts spec §7.4) of this store for good: it
    /// sends nothing, and requests go out only through
    /// [`request_unread_counts`](Self::request_unread_counts). For the store's tests, which
    /// choose when to ask (unread counts plan, Task 11).
    #[doc(hidden)]
    pub fn pause_unread_count_planner(&mut self) {
        self.unread_counts.pause();
    }

    /// Whether this account may send a community tag request or switch now:
    /// [`Session::guild_tags_live`](crate::Session::guild_tags_live). Every effect leaving the
    /// store is held to it.
    #[must_use]
    pub fn guild_tags_live(&self) -> bool {
        self.session.guild_tags_live()
    }
}

/// Links come from message content, so only web links are handed to the system.
impl App {
    /// Keeps `e2ee_capable` of the gateway's `IDENTIFY` equal to the experimental voice
    /// setting (Voice spec §8). The session opens the gateway without knowing the voice
    /// settings: its connections get the setting here. A change of the setting while
    /// logged in identifies again, on a new connection; the server reads the capability
    /// only in `IDENTIFY`.
    fn sync_e2ee_capability(&mut self, effects: &mut Vec<Effect>) {
        let wanted = self.machine.voice.settings.experimental_e2ee;
        let mut identified = self.identified_e2ee_capable;
        for effect in effects.iter_mut() {
            match effect {
                Effect::ConnectGateway { e2ee_capable, .. } => {
                    *e2ee_capable = wanted;
                    identified = Some(wanted);
                }
                Effect::DisconnectGateway => identified = None,
                _ => {}
            }
        }
        if identified.is_some_and(|said| said != wanted)
            && let Some((url, token)) = self.session.gateway_login()
        {
            effects.push(Effect::ConnectGateway {
                url,
                token,
                e2ee_capable: wanted,
            });
            identified = Some(wanted);
        }
        self.identified_e2ee_capable = identified;
    }
}

/// The video players follow what the window shows (Text chat 66), the GIFVs by the motion
/// rule every animated image follows (#1228).
fn follow_video(
    chat: &mut Chat,
    (ui, machine_ui): (&UiState, &MachineUi),
    messages: &Messages,
    (user_settings, settings): (&UserSettingsState, Option<&MachineSettings>),
    effects: &mut Effects<'_>,
) {
    let gifv = crate::selectors::settings_pages::gifv_policy(
        &user_settings.queue,
        settings,
        machine_ui.system_reduced_motion,
    );
    chat.video.follow_view(
        (ui, machine_ui),
        chat.threads.open_panel,
        &chat.media,
        (
            messages,
            chat::known::Listed::new(&chat.pins, &chat.search, &chat.inbox),
        ),
        gifv,
        effects,
    );
}

fn open_url(url: &Url, effects: &mut Effects<'_>) {
    if matches!(url.scheme(), "http" | "https") {
        effects.push(Effect::OpenUrl(url.clone()));
    } else {
        tracing::debug!(scheme = url.scheme(), "not opening a non-web link");
    }
}

/// Writes an account's voice message recorder to the machine (voice messages spec §5.6,
/// §6.1): `voice_note_busy` while it is not idle, `recording_hold` while its tap is open;
/// only the account's own changes, so another account's recording stays. A change of the
/// hold brings the call this account owns in line at once (op 4 and the track), as a
/// push-to-talk change does; another account's call follows through `machine_changed`.
fn sync_voice_note(
    chat: &mut Chat,
    voice: &mut Voice,
    machine: &mut Arc<Machine>,
    owns_call: bool,
    effects: &mut Effects<'_>,
) {
    let state = &mut chat.voice_note;
    let busy = state.busy();
    if busy != state.wrote_busy {
        state.wrote_busy = busy;
        Arc::make_mut(machine).voice.voice_note_busy = busy;
    }
    let hold = state.tap_open();
    if hold != state.wrote_hold {
        state.wrote_hold = hold;
        let machine = Arc::make_mut(machine);
        if voice.set_recording_hold(&mut machine.voice, hold) && owns_call {
            voice.follow_local(&machine.voice, effects);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        App::new(CoreConfig::new(
            Url::parse("https://fluxer.example").expect("instance URL"),
        ))
    }

    #[test]
    fn no_instance_is_a_url() {
        let instance = no_instance();
        assert!(is_no_instance(&instance));
        assert_eq!(instance.host_str(), Some("no-instance.invalid"));
        assert!(!is_no_instance(
            &Url::parse("https://fluxer.example").expect("instance URL")
        ));
        assert!(is_no_instance(&CoreConfig::without_instance().instance));
    }

    fn open(link: &str) -> CoreEvent {
        CoreEvent::User(UserAction::OpenUrl(Url::parse(link).expect("link")))
    }

    #[test]
    fn open_url_passes_web_links_through() {
        let effects = app().apply(open("https://example.org/a?b=c"));
        assert!(
            matches!(effects.as_slice(), [Effect::OpenUrl(url)] if url.as_str() == "https://example.org/a?b=c")
        );
    }

    #[test]
    fn open_url_refuses_other_schemes() {
        for link in ["file:///etc/passwd", "javascript:alert(1)", "fluxer://x"] {
            assert!(app().apply(open(link)).is_empty(), "{link}");
        }
    }
}
