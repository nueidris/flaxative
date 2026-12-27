//! [`Profiles`]: the user profile popout and the profiles it fetched.
//!
//! The web app's rules (`fork:fluxer_app/src/features/user`):
//!
//! - A profile is fetched with `GET /users/{id}/profile?guild_id=..&with_mutual_friends=true&with_mutual_guilds=true`,
//!   `guild_id` only in a guild (`commands/UserProfileCommands.tsx:37-43`); a request already
//!   on its way is not sent again (:45-57).
//! - The answer is cached per user and guild (`@me` without one) for 60 s
//!   (`state/UserProfile.ts:13,25-27,137-151`); the store has no clock, so the expiry is a
//!   timer. `READY`, joining or leaving a guild and a member of it joining or leaving forget
//!   what they concern (:29-54). Flaxative also forgets a member's profile in a guild when
//!   the member changes (`GUILD_MEMBER_UPDATE`) and when the own community profile is saved
//!   (Community profiles spec §5.7, Q13).
//! - The popout opens on what is cached, fetching only what is not; it shows a skeleton
//!   only while nothing is cached, and after a failure the user object with a warning
//!   (`hooks/useUserProfileSurfaceState.ts:78-101`).
//! - "Message" opens the DM with the user: the existing one, else `POST /users/@me/channels`
//!   (`channel/commands/PrivateChannelCommands.ts:83-106`).
//!
//! Daily use 23 (spec §3.10) adds the full profile modal ([`ProfileModal`], opened with
//! `UserAction::OpenProfileModal`, its profile fetched like the popout's), the user's notes
//! (`GET /users/@me/notes/{id}` when the modal first shows someone, `USER_NOTE_UPDATE`, and
//! `SaveNote`, written on blur only when the text changed, at most
//! [`NOTE_MAX_LENGTH`] characters, `null` when emptied: `UserNoteEditor.tsx`), the local
//! time's 30 s refresh ([`LOCAL_TIME_REFRESH`], `UserProfileShared.tsx:213-226`) and
//! [`user_click`], Shift+click inserting a mention instead of opening the popout
//! (`PreloadableUserPopout.tsx:83-90`).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use fluxer_proto::models::UserNote;
use fluxer_proto::{Channel, ChannelType, GatewayEvent, Snowflake, UserProfileResponse};

use crate::channels::Channels;
use crate::effect::{ApiRequest, Effects};
use crate::event::{ApiResult, CoreEvent, ProfileTab, UserAction};
use crate::ids::{EffectId, TimerId};

/// `PROFILE_TIMEOUT_MS` of `state/UserProfile.ts`.
pub const PROFILE_TTL: Duration = Duration::from_secs(60);

/// How often the local time of an open profile is redrawn (`UserProfileShared.tsx:220`).
pub const LOCAL_TIME_REFRESH: Duration = Duration::from_secs(30);

/// The note field's `maxLength` (`UserNoteEditor.tsx`).
pub const NOTE_MAX_LENGTH: usize = 256;

/// Where the popout opens from: the bounds of what was clicked, in window coordinates
/// (logical pixels). Plain numbers: the store knows nothing of the UI toolkit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProfileAnchor {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Whose profile, seen from where: the guild of the surface it was opened on, or `None`
/// (a DM, the DM list).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProfileKey {
    pub user_id: Snowflake,
    pub guild_id: Option<Snowflake>,
}

/// The open popout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpenProfile {
    pub key: ProfileKey,
    pub anchor: ProfileAnchor,
}

/// What is known of one profile.
#[derive(Clone, Debug, PartialEq)]
pub enum ProfileEntry {
    /// Asked for; nothing cached.
    Loading,
    Loaded(Box<UserProfileResponse>),
    /// The request failed; opening the popout again asks again.
    Failed,
}

/// How long the pointer rests on a profile trigger before its profile is fetched
/// (`useUserProfileHoverPreload.ts:6`, `USER_PROFILE_HOVER_PRELOAD_DELAY_MS = 220`; #218).
pub const PROFILE_HOVER_PRELOAD: std::time::Duration = std::time::Duration::from_millis(220);

/// The popout and the profile cache.
#[derive(Clone, Debug, Default)]
pub struct Profiles {
    /// The popout that is open, if any.
    pub open: Option<OpenProfile>,
    entries: HashMap<ProfileKey, ProfileEntry>,
    /// Requests on their way, by the id their failure would come back with.
    in_flight: HashMap<EffectId, ProfileKey>,
    /// The timer that ends the cached answer of each key; an older timer means nothing.
    expiry: HashMap<ProfileKey, TimerId>,
    /// A `MessageUser` waiting for its DM to be created.
    pending_dm: Option<(EffectId, Snowflake)>,
    /// The user's notes on other users, by user id (`GET /users/@me/notes`,
    /// `USER_NOTE_UPDATE`). Filled by Daily use 23.
    pub notes: HashMap<Snowflake, String>,
    /// The full profile modal, when open (Daily use 23).
    pub modal: Option<ProfileModal>,
    /// The profile trigger the pointer rests on and the timer that fetches its profile
    /// ([`PROFILE_HOVER_PRELOAD`], #218).
    hover: Option<(ProfileKey, TimerId)>,
    /// The users whose note was asked for this session (or is on its way).
    notes_fetched: HashSet<Snowflake>,
    /// Note fetches on their way, by the id their failure would come back with.
    note_fetches: HashMap<EffectId, Snowflake>,
    /// Note writes on their way: the user and the note shown before, put back on failure.
    note_saves: HashMap<EffectId, (Snowflake, Option<String>)>,
    /// The local time's refresh timer, while one is pending.
    tick: Option<TimerId>,
}

/// The full profile modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileModal {
    pub user_id: Snowflake,
    /// The guild it was opened from, if any.
    pub guild_id: Option<Snowflake>,
    pub tab: ProfileTab,
    /// Opened by "Add note" (`openUserProfile(id, undefined, true)`, `autoFocusNote`): the
    /// note takes the keyboard (#629).
    pub focus_note: bool,
    /// "View global profile" was chosen (#629): the profile shows without its community's
    /// (when it has one, `selectors::profile::has_guild_profile`). Kept across the tabs.
    pub global: bool,
}

impl Profiles {
    /// Whether the note on `user_id` is still being fetched (the modal's "Add note" waits for
    /// it before the note takes the keyboard, #629).
    #[must_use]
    pub fn note_loading(&self, user_id: Snowflake) -> bool {
        self.note_fetches.values().any(|user| *user == user_id)
    }

    /// What is known of the profile of `key`.
    #[must_use]
    pub fn entry(&self, key: ProfileKey) -> Option<&ProfileEntry> {
        self.entries.get(&key)
    }

    /// The profiles cached now, in no particular order.
    pub(crate) fn loaded(&self) -> impl Iterator<Item = &UserProfileResponse> {
        self.entries.values().filter_map(|entry| match entry {
            ProfileEntry::Loaded(profile) => Some(profile.as_ref()),
            ProfileEntry::Loading | ProfileEntry::Failed => None,
        })
    }

    /// Whether a request for `key` is on its way.
    #[must_use]
    pub fn is_fetching(&self, key: ProfileKey) -> bool {
        self.in_flight.values().any(|pending| *pending == key)
    }

    /// A success is current only for the exact request id and profile context.
    pub(crate) fn accepts_fetch(&self, id: EffectId, key: ProfileKey) -> bool {
        self.in_flight.get(&id) == Some(&key)
    }

    /// Forgets everything, when the account logs out.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Reduces `event`. Returns the events to apply after it: selecting a DM that "Message"
    /// found or created.
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) -> Vec<CoreEvent> {
        let follow_ups = self.reduce_event(event, channels, effects);
        self.keep_ticking(effects);
        follow_ups
    }

    fn reduce_event(
        &mut self,
        event: &CoreEvent,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) -> Vec<CoreEvent> {
        match event {
            CoreEvent::User(action) => return self.on_user(action, channels, effects),
            CoreEvent::Api(result) => return self.on_api(result, effects),
            CoreEvent::EffectFailed { id, .. } => {
                if let Some(user) = self.note_fetches.remove(id) {
                    // Asked again the next time the modal shows them.
                    self.notes_fetched.remove(&user);
                }
                if let Some((user, previous)) = self.note_saves.remove(id) {
                    // The note shown goes back, unless a later write is on its way.
                    if !self.note_saves.values().any(|(other, _)| *other == user) {
                        set_note(&mut self.notes, user, previous.unwrap_or_default());
                    }
                }
                if let Some(key) = self.in_flight.remove(id) {
                    match self.entries.get(&key) {
                        // A cached answer stays; only a first fetch fails.
                        Some(ProfileEntry::Loaded(_)) => {}
                        _ => {
                            self.entries.insert(key, ProfileEntry::Failed);
                        }
                    }
                }
                if self.pending_dm.is_some_and(|(pending, _)| pending == *id) {
                    self.pending_dm = None;
                }
            }
            CoreEvent::Timer(timer) => {
                if self.tick == Some(*timer) {
                    self.tick = None;
                }
                // The pointer rested on a trigger: its profile is fetched (#218).
                if let Some((key, _)) = self.hover.filter(|(_, id)| id == timer) {
                    self.hover = None;
                    self.fetch(key, effects);
                }
                let expired: Vec<ProfileKey> = self
                    .expiry
                    .iter()
                    .filter(|(_, id)| *id == timer)
                    .map(|(key, _)| *key)
                    .collect();
                for key in expired {
                    self.expiry.remove(&key);
                    if matches!(self.entries.get(&key), Some(ProfileEntry::Loaded(_))) {
                        self.entries.remove(&key);
                    }
                }
            }
            // The own user changed on another device (or after this client's save, which
            // `on_api` sees): the cached profiles of it are stale.
            CoreEvent::Gateway(GatewayEvent::UserUpdate(user)) => {
                self.forget_user(user.id, effects);
            }
            // A member changed (their nickname, pictures, colour or community profile): their
            // cached profile in that guild is stale (Community profiles spec §5.7, Q13; the
            // original keeps it until it expires).
            CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate { guild_id, member }) => {
                self.forget_member(member.user.id(), *guild_id, effects);
            }
            CoreEvent::Gateway(event) => self.on_gateway(event),
            _ => {}
        }
        Vec::new()
    }

    /// Forgets every cached profile of `user_id`; one the popout or the modal shows is
    /// asked for again.
    fn forget_user(&mut self, user_id: Snowflake, effects: &mut Effects<'_>) {
        self.entries.retain(|key, _| key.user_id != user_id);
        self.expiry.retain(|key, _| key.user_id != user_id);
        self.in_flight.retain(|_, key| key.user_id != user_id);
        let popout = self.open.map(|open| open.key);
        let modal = self.modal.map(|modal| ProfileKey {
            user_id: modal.user_id,
            guild_id: modal.guild_id,
        });
        for key in [popout, modal].into_iter().flatten() {
            if key.user_id == user_id {
                self.fetch(key, effects);
            }
        }
    }

    fn on_user(
        &mut self,
        action: &UserAction,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) -> Vec<CoreEvent> {
        match action {
            UserAction::OpenProfile {
                user_id,
                guild_id,
                anchor,
            } => {
                let key = ProfileKey {
                    user_id: *user_id,
                    guild_id: *guild_id,
                };
                // Explicit navigation supersedes any pending trigger, even on another row.
                self.hover = None;
                // Clicking what opened it closes it (`PopoverPopout.tsx:454-465`).
                if self.open.is_some_and(|open| open.key == key) {
                    self.open = None;
                    return Vec::new();
                }
                self.open = Some(OpenProfile {
                    key,
                    anchor: *anchor,
                });
                self.fetch(key, effects);
            }
            UserAction::CloseProfile => self.open = None,
            UserAction::OpenSettings(_) => {
                self.open = None;
                self.modal = None;
            }
            UserAction::OpenProfileModal {
                user_id,
                guild_id,
                tab,
            } => {
                // The modal replaces the popout it was opened from; a tab of the same profile
                // keeps its global/community choice.
                self.open = None;
                let global = self.modal.is_some_and(|modal| {
                    modal.global && modal.user_id == *user_id && modal.guild_id == *guild_id
                });
                self.modal = Some(ProfileModal {
                    user_id: *user_id,
                    guild_id: *guild_id,
                    tab: *tab,
                    focus_note: false,
                    global,
                });
                self.fetch(
                    ProfileKey {
                        user_id: *user_id,
                        guild_id: *guild_id,
                    },
                    effects,
                );
                if self.notes_fetched.insert(*user_id) {
                    let id = effects.api(ApiRequest::FetchUserNote { user_id: *user_id });
                    self.note_fetches.insert(id, *user_id);
                }
            }
            // "Add note": the profile on its Overview, the note taking the keyboard (#629).
            UserAction::AddNote { user_id } => {
                let open = UserAction::OpenProfileModal {
                    user_id: *user_id,
                    guild_id: None,
                    tab: ProfileTab::Overview,
                };
                let events = self.on_user(&open, channels, effects);
                if let Some(modal) = self.modal.as_mut() {
                    modal.focus_note = true;
                }
                return events;
            }
            UserAction::CloseProfileModal => self.modal = None,
            // `useUserProfileHoverPreload`: resting on a trigger fetches its profile; leaving
            // it before then fetches nothing (an older timer means nothing).
            UserAction::HoverProfile {
                user_id,
                guild_id,
                hovered,
            } => {
                let key = ProfileKey {
                    user_id: *user_id,
                    guild_id: *guild_id,
                };
                if *hovered {
                    if self.hover.is_some_and(|(pending, _)| pending == key) {
                        return Vec::new();
                    }
                    let cached = matches!(self.entries.get(&key), Some(ProfileEntry::Loaded(_)))
                        || self.is_fetching(key);
                    self.hover = (!cached).then(|| (key, effects.schedule(PROFILE_HOVER_PRELOAD)));
                } else if self.hover.is_some_and(|(hovered, _)| hovered == key) {
                    self.hover = None;
                }
            }
            UserAction::ShowGlobalProfile(global) => {
                if let Some(modal) = self.modal.as_mut() {
                    modal.global = *global;
                }
            }
            UserAction::FetchProfile { user_id, guild_id } => self.fetch(
                ProfileKey {
                    user_id: *user_id,
                    guild_id: *guild_id,
                },
                effects,
            ),
            UserAction::SaveNote { user_id, note } => self.save_note(*user_id, note, effects),
            UserAction::MessageUser { user_id, .. } => {
                self.open = None;
                self.modal = None;
                if let Some(dm) = existing_dm(channels, *user_id) {
                    return select_dm(dm);
                }
                if self.pending_dm.is_none_or(|(_, user)| user != *user_id) {
                    let id = effects.api(ApiRequest::OpenDm {
                        recipient_id: *user_id,
                    });
                    self.pending_dm = Some((id, *user_id));
                }
            }
            _ => {}
        }
        Vec::new()
    }

    /// `SaveNote`: writes the note when it differs from the one shown, and shows it at once.
    fn save_note(&mut self, user_id: Snowflake, note: &str, effects: &mut Effects<'_>) {
        let note: String = note.chars().take(NOTE_MAX_LENGTH).collect();
        let previous = self.notes.get(&user_id).cloned();
        if previous.as_deref().unwrap_or_default() == note {
            return;
        }
        set_note(&mut self.notes, user_id, note.clone());
        let id = effects.api(ApiRequest::PutUserNote {
            user_id,
            note: UserNote {
                note: (!note.is_empty()).then_some(note),
            },
        });
        self.note_saves.insert(id, (user_id, previous));
    }

    /// The timezone offset of the profile the popout or the modal shows, once loaded.
    fn shown_timezone_offset(&self) -> Option<i32> {
        let popout = self.open.map(|open| open.key);
        let modal = self.modal.map(|modal| ProfileKey {
            user_id: modal.user_id,
            guild_id: modal.guild_id,
        });
        [popout, modal]
            .into_iter()
            .flatten()
            .find_map(|key| match self.entries.get(&key) {
                Some(ProfileEntry::Loaded(profile)) => profile.timezone_offset,
                _ => None,
            })
    }

    /// Keeps a refresh timer pending while a shown profile has a local time.
    fn keep_ticking(&mut self, effects: &mut Effects<'_>) {
        if self.tick.is_none() && self.shown_timezone_offset().is_some() {
            self.tick = Some(effects.schedule(LOCAL_TIME_REFRESH));
        }
    }

    /// Asks for the profile of `key` unless it is cached or already on its way.
    fn fetch(&mut self, key: ProfileKey, effects: &mut Effects<'_>) {
        if matches!(self.entries.get(&key), Some(ProfileEntry::Loaded(_))) || self.is_fetching(key)
        {
            return;
        }
        self.entries.insert(key, ProfileEntry::Loading);
        self.request(key, effects);
    }

    /// Starts the cache's request; callers have either checked or retired the previous one.
    fn request(&mut self, key: ProfileKey, effects: &mut Effects<'_>) {
        let id = effects.api(ApiRequest::FetchCachedProfile {
            user_id: key.user_id,
            guild_id: key.guild_id,
        });
        self.in_flight.insert(id, key);
    }

    fn on_api(&mut self, result: &ApiResult, effects: &mut Effects<'_>) -> Vec<CoreEvent> {
        match result {
            ApiResult::Profile {
                user_id,
                guild_id,
                profile,
            } => {
                let key = ProfileKey {
                    user_id: *user_id,
                    guild_id: *guild_id,
                };
                self.in_flight.retain(|_, pending| *pending != key);
                self.entries
                    .insert(key, ProfileEntry::Loaded(profile.clone()));
                let timer = effects.schedule(PROFILE_TTL);
                self.expiry.insert(key, timer);
            }
            ApiResult::UserNote { user_id, note } => {
                // Its fetch answered: no longer on its way (`note_loading`).
                self.note_fetches.retain(|_, user| user != user_id);
                set_note(
                    &mut self.notes,
                    *user_id,
                    note.note.clone().unwrap_or_default(),
                );
            }
            ApiResult::UserNotes(notes) => {
                self.notes = notes
                    .iter()
                    .filter(|(_, note)| !note.is_empty())
                    .map(|(user, note)| (*user, note.clone()))
                    .collect();
                self.notes_fetched.extend(notes.keys().copied());
            }
            ApiResult::NoteSaved { user_id } => {
                if let Some(id) = self
                    .note_saves
                    .iter()
                    .filter(|(_, (user, _))| user == user_id)
                    .map(|(id, _)| *id)
                    .min()
                {
                    self.note_saves.remove(&id);
                }
            }
            // The own profile was saved: its cached profiles are stale
            // (`clearCurrentUserProfiles`, `MyProfileTab.tsx:578`; Profile spec §5.4 gap 3).
            ApiResult::ProfileSaved(user) => self.forget_user(user.id, effects),
            // The own community profile was saved: its cached profile in that guild is stale
            // (Community profiles spec §5.6).
            ApiResult::OwnMemberProfileSaved { guild_id, member } => {
                self.forget_member(member.user.id(), *guild_id, effects);
            }
            ApiResult::DmOpened(channel) => {
                let wanted = self.pending_dm.take();
                // The channel is the store's like any other; select it only if this
                // client asked for it.
                let mut follow = vec![CoreEvent::Gateway(GatewayEvent::ChannelCreate(
                    channel.clone(),
                ))];
                if wanted.is_some() {
                    follow.extend(select_dm(channel.id));
                }
                return follow;
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_gateway(&mut self, event: &GatewayEvent) {
        match event {
            // A new session: everything may have changed.
            GatewayEvent::Ready(_) => {
                self.hover = None;
                self.entries.clear();
                self.expiry.clear();
                self.in_flight.clear();
                // Notes are asked for again as people are shown.
                self.notes_fetched.clear();
            }
            GatewayEvent::UserNoteUpdate { id, note } => {
                set_note(&mut self.notes, *id, note.clone());
            }
            GatewayEvent::GuildCreate(guild) => self.forget_guild(guild.id),
            GatewayEvent::GuildDelete { id, .. } => self.forget_guild(*id),
            GatewayEvent::GuildMemberAdd { guild_id, member } => {
                self.forget(member.user.id(), *guild_id);
            }
            GatewayEvent::GuildMemberRemove { guild_id, user } => {
                self.forget(user.id(), *guild_id);
            }
            _ => {}
        }
    }

    fn forget_guild(&mut self, guild_id: Snowflake) {
        self.entries.retain(|key, _| key.guild_id != Some(guild_id));
        self.expiry.retain(|key, _| key.guild_id != Some(guild_id));
        self.in_flight.retain(|_, key| key.guild_id != Some(guild_id));
        if self.hover.is_some_and(|(key, _)| key.guild_id == Some(guild_id)) {
            self.hover = None;
        }
    }

    /// Retires the old answer and any request that could restore it.
    fn retire(&mut self, key: ProfileKey) {
        self.expiry.remove(&key);
        self.in_flight.retain(|_, pending| *pending != key);
    }

    /// Forgets the cached profile of `user_id` in `guild_id`. A popout or a modal that shows
    /// it keeps showing it (no skeleton for a role change) and asks for it again; the answer
    /// replaces it.
    fn forget_member(
        &mut self,
        user_id: Snowflake,
        guild_id: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        let key = ProfileKey {
            user_id,
            guild_id: Some(guild_id),
        };
        let popout = self.open.map(|open| open.key);
        let modal = self.modal.map(|modal| ProfileKey {
            user_id: modal.user_id,
            guild_id: modal.guild_id,
        });
        if popout != Some(key) && modal != Some(key) {
            self.forget(user_id, guild_id);
        } else {
            self.retire(key);
            if !matches!(self.entries.get(&key), Some(ProfileEntry::Loaded(_))) {
                self.entries.insert(key, ProfileEntry::Loading);
            }
            self.request(key, effects);
        }
    }

    fn forget(&mut self, user_id: Snowflake, guild_id: Snowflake) {
        let key = ProfileKey {
            user_id,
            guild_id: Some(guild_id),
        };
        self.retire(key);
        self.entries.remove(&key);
        if self.hover.is_some_and(|(pending, _)| pending == key) {
            self.hover = None;
        }
    }
}

/// What a click on a user (message author and avatar, reply author, mention, member list
/// row, voice participant, avatar stack, stream spectator) does: with Shift alone,
/// `MentionUser`; otherwise it opens their popout next to `anchor`
/// (`PreloadableUserPopout.tsx:83-90,155-158`).
#[must_use]
pub fn user_click(
    user_id: Snowflake,
    guild_id: Option<Snowflake>,
    anchor: ProfileAnchor,
    shift_only: bool,
) -> UserAction {
    if shift_only {
        UserAction::MentionUser {
            user_id,
            channel_id: None,
        }
    } else {
        UserAction::OpenProfile {
            user_id,
            guild_id,
            anchor,
        }
    }
}

/// `UserNote.updateUserNote`: an empty note removes the entry.
fn set_note(notes: &mut HashMap<Snowflake, String>, user_id: Snowflake, note: String) {
    if note.is_empty() {
        notes.remove(&user_id);
    } else {
        notes.insert(user_id, note);
    }
}

/// The one-to-one DM with `user_id`, if the client has it.
#[must_use]
pub fn existing_dm(channels: &Channels, user_id: Snowflake) -> Option<Snowflake> {
    channels
        .by_id
        .values()
        .filter(|channel: &&Channel| channel.r#type == ChannelType::Dm)
        .find(|channel| channel.recipients.len() == 1 && channel.recipients[0].id == user_id)
        .map(|channel| channel.id)
}

/// The DM list, then the DM: what navigating to `@me/{channel}` does.
fn select_dm(channel_id: Snowflake) -> Vec<CoreEvent> {
    vec![
        CoreEvent::User(UserAction::SelectGuild(None)),
        CoreEvent::User(UserAction::SelectChannel(channel_id)),
    ]
}
