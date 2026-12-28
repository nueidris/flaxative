//! [`UiState`]: what is selected, what is being typed and how the window is laid out.

use std::collections::{BTreeMap, HashMap};

use fluxer_proto::{GatewayEvent, Snowflake};

use crate::admin::MembersPage;
use crate::channels::Channels;
use crate::event::{CoreEvent, SettingsTab, UserAction};
use crate::guilds::Guilds;
use crate::persist::LastLocation;
use crate::typing::SendEcho;

/// Width of the channel sidebar before the user resizes it, in logical pixels.
pub const SIDEBAR_WIDTH_DEFAULT: u16 = 320;
/// The narrowest the channel sidebar can be dragged.
pub const SIDEBAR_WIDTH_MIN: u16 = 200;
/// The widest the channel sidebar can be dragged.
pub const SIDEBAR_WIDTH_MAX: u16 = 480;

/// View state that is not server data. The UI renders it and changes it only by emitting
/// [`UserAction`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiState {
    /// The guild whose channels the sidebar shows; `None` is the DM list.
    pub selected_guild: Option<Snowflake>,
    /// The channel the message view shows.
    pub selected_channel: Option<Snowflake>,
    /// The channel that was last open in each guild (`None`: in the DM list), restored when
    /// the guild is selected again. Kept in the `[navigation]` table as the original's
    /// `selectedChannelIds` (Daily use 20): loaded at startup, written when it changes.
    pub last_channel_per_guild: HashMap<Option<Snowflake>, Snowflake>,
    /// Unsent composer text per channel. Empty drafts are not kept.
    pub drafts: HashMap<Snowflake, String>,
    /// The revealed group of messages from blocked users of each channel: the group that
    /// holds this message (Daily use 22b; the original's `unblurredMessageId`, one group of
    /// a channel at a time). Set by `RevealBlockedGroup` and by a jump to a message.
    pub revealed_blocked: HashMap<Snowflake, Snowflake>,
    /// The echo of a draft just sent on the Foundation path (Daily use 22b, #400).
    echo: SendEcho,
    pub member_list_open: bool,
    /// The open settings tab; `None` while the settings are closed.
    pub settings: Option<SettingsTab>,
    /// The tab `OpenSettings(None)` opens: the one that was open last.
    pub last_settings_tab: SettingsTab,
    /// Going back, at start, to the place that was on screen at the last quit (#615).
    pub(crate) start: StartPlace,
    /// The guild whose members page the main area shows (Server administration 15), as
    /// [`follow_members_page`](Self::follow_members_page) last saw `app.admin.members_page`.
    members_page: Option<Snowflake>,
}

/// What the main area shows (Server administration 15): a channel (`None`: the DM home or
/// a guild with nothing open), or a guild's members page (the original's route
/// `/channels/{guild}/members`), in place of a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MainArea {
    Channel(Option<Snowflake>),
    MembersPage(Snowflake),
}

/// Where the start's return to the last place stands (the original's `hasRestoredLocation`,
/// `RootComponent.tsx`): see `crate::start_place`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StartPlace {
    /// Logged out: nothing to go back to, and the place is not kept.
    #[default]
    Idle,
    /// Logged in, waiting for a `READY` that has the stored place (`None`: nothing stored).
    /// The place on screen is not kept yet: it would overwrite the stored one.
    Waiting(Option<LastLocation>),
    /// The cached `READY` does not have the stored place: waiting for the live one.
    WaitingLive(Option<LastLocation>),
    /// Gone back to it with the cached `READY`; the live one checks that it still exists.
    Checking,
    /// Done: the place on screen is kept.
    Done,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            selected_guild: None,
            selected_channel: None,
            last_channel_per_guild: HashMap::new(),
            drafts: HashMap::new(),
            revealed_blocked: HashMap::new(),
            echo: SendEcho::default(),
            member_list_open: true,
            settings: None,
            last_settings_tab: SettingsTab::MyProfile,
            start: StartPlace::Idle,
            members_page: None,
        }
    }
}

impl UiState {
    /// The draft of a channel; empty when there is none.
    #[must_use]
    pub fn draft(&self, channel_id: Snowflake) -> &str {
        self.drafts.get(&channel_id).map_or("", String::as_str)
    }

    /// What the main area shows.
    #[must_use]
    pub fn main_area(&self) -> MainArea {
        match self.members_page {
            Some(guild) => MainArea::MembersPage(guild),
            None => MainArea::Channel(self.selected_channel),
        }
    }

    /// Keeps the selection and the members page together, after every reducer of an event:
    /// a page opened selects its guild and no channel; a page closed brings back the
    /// guild's last channel when nothing else was opened; a channel or another guild
    /// selected by any other path closes the page.
    pub(crate) fn follow_members_page(&mut self, page: &mut Option<MembersPage>) {
        let open = page.as_ref().map(|page| page.guild_id);
        match (open, self.members_page) {
            (Some(guild), Some(shown))
                if guild == shown
                    && (self.selected_channel.is_some() || self.selected_guild != Some(guild)) =>
            {
                *page = None;
                self.members_page = None;
            }
            (Some(guild), shown) => {
                if shown != Some(guild) {
                    self.selected_guild = Some(guild);
                    self.selected_channel = None;
                    self.members_page = Some(guild);
                }
            }
            (None, Some(shown)) => {
                self.members_page = None;
                if self.selected_guild == Some(shown) && self.selected_channel.is_none() {
                    self.selected_channel = self.last_channel_per_guild.get(&Some(shown)).copied();
                }
            }
            (None, None) => {}
        }
    }

    /// Must run after every reducer that reads a draft on `SendDraft` (the messages reducer
    /// of Task 10): this one removes it.
    pub(crate) fn reduce(&mut self, event: &CoreEvent) {
        match event {
            CoreEvent::User(action) => self.on_user(action),
            CoreEvent::Gateway(event) => self.on_gateway(event),
            _ => {}
        }
    }

    /// Forgets what belongs to the account (selection, drafts, the settings overlay) when it
    /// logs out. The layout belongs to the machine and stays: the member list here, the rest
    /// in [`MachineUi`](crate::machine::MachineUi).
    pub(crate) fn clear_account(&mut self) {
        *self = Self {
            member_list_open: self.member_list_open,
            ..Self::default()
        };
    }

    /// The stored last channels (`[navigation] selected_channels`), at startup and at each
    /// login (a logout forgets them here, not in the file).
    pub(crate) fn load_last_channels(&mut self, stored: &BTreeMap<Option<Snowflake>, Snowflake>) {
        self.last_channel_per_guild = stored
            .iter()
            .map(|(guild, channel)| (*guild, *channel))
            .collect();
    }

    /// The place on screen, in its stored form.
    #[must_use]
    pub fn location(&self) -> LastLocation {
        LastLocation {
            guild_id: self.selected_guild,
            channel_id: self.selected_channel,
        }
    }

    /// The last channels in their stored form.
    pub(crate) fn last_channels(&self) -> BTreeMap<Option<Snowflake>, Snowflake> {
        self.last_channel_per_guild
            .iter()
            .map(|(guild, channel)| (*guild, *channel))
            .collect()
    }

    /// Old builds could remember a known private channel under a guild, never a valid visit.
    pub(crate) fn drop_private_guild_channels(&mut self, channels: &Channels) {
        self.last_channel_per_guild.retain(|guild, channel| {
            guild.is_none()
                || !channels.by_id.get(channel).is_some_and(crate::chat::dms::is_private)
        });
    }

    /// Drops the last channels that no longer exist, once the live `READY` says what does: a
    /// channel unknown is dropped, unless its guild is in an outage (it comes back).
    pub(crate) fn drop_gone_channels(&mut self, channels: &Channels, guilds: &Guilds) {
        self.drop_private_guild_channels(channels);
        self.last_channel_per_guild.retain(|guild, channel| {
            channels.by_id.contains_key(channel)
                || guild.is_some_and(|guild| {
                    guilds
                        .by_id
                        .get(&guild)
                        .is_some_and(|record| record.unavailable)
                })
        });
    }

    /// Makes `channel` the last one of `guild` before a keyboard switch to it (Daily use 20),
    /// so the guild switch lands on it at once.
    pub(crate) fn head_to(&mut self, guild: Option<Snowflake>, channel: Snowflake) {
        self.last_channel_per_guild.insert(guild, channel);
    }

    /// Goes to the DM home (the original's `deselectGuild`, which forgets the last DM).
    /// Returns whether a guild is shown, which a `SelectGuild(None)` then leaves.
    pub(crate) fn go_home(&mut self) -> bool {
        self.last_channel_per_guild.remove(&None);
        if self.selected_guild.is_some() {
            return true;
        }
        self.selected_channel = None;
        false
    }

    fn on_user(&mut self, action: &UserAction) {
        match action {
            UserAction::SelectGuild(guild) => {
                if *guild != self.selected_guild {
                    self.selected_guild = *guild;
                    self.selected_channel = self.last_channel_per_guild.get(guild).copied();
                }
            }
            UserAction::SelectChannel(channel_id) => {
                // The UI only offers the channels of the selected guild, so that is the
                // guild the channel is remembered under.
                self.selected_channel = Some(*channel_id);
                self.echo.end_guards();
                self.last_channel_per_guild
                    .insert(self.selected_guild, *channel_id);
            }
            UserAction::DraftChanged { channel_id, text } => {
                // A stale echo of the text just sent does not bring the draft back.
                if self.echo.changed(*channel_id, text) {
                    return;
                }
                if text.is_empty() {
                    self.drafts.remove(channel_id);
                } else {
                    self.drafts.insert(*channel_id, text.clone());
                }
            }
            UserAction::SendDraft(channel_id) => {
                self.drafts.remove(channel_id);
                self.echo.sent(*channel_id);
            }
            UserAction::RevealBlockedGroup {
                channel_id,
                message_id,
            } => match message_id {
                Some(message_id) => {
                    self.revealed_blocked.insert(*channel_id, *message_id);
                }
                None => {
                    self.revealed_blocked.remove(channel_id);
                }
            },
            // A jump opens the group of blocked messages it lands in (`message_list`).
            UserAction::JumpToMessage {
                channel_id,
                message_id,
            } => {
                self.revealed_blocked.insert(*channel_id, *message_id);
            }
            UserAction::ToggleMemberList => self.member_list_open = !self.member_list_open,
            UserAction::OpenSettings(tab) => {
                let tab = tab.unwrap_or(self.last_settings_tab);
                self.last_settings_tab = tab;
                self.settings = Some(tab);
            }
            // The community's profile is on the Profile tab (Community profiles, #1092).
            UserAction::OpenCommunityProfile(_) => {
                self.last_settings_tab = SettingsTab::MyProfile;
                self.settings = Some(SettingsTab::MyProfile);
            }
            UserAction::CloseSettings => self.settings = None,
            _ => {}
        }
    }

    fn on_gateway(&mut self, event: &GatewayEvent) {
        match event {
            GatewayEvent::ChannelDelete(channel) => self.forget_channel(channel.id),
            // `unavailable` is an outage: the guild comes back, so the selection stays.
            GatewayEvent::GuildDelete {
                id,
                unavailable: false,
            } => {
                self.last_channel_per_guild.remove(&Some(*id));
                if self.selected_guild == Some(*id) {
                    self.selected_guild = None;
                    self.selected_channel = self.last_channel_per_guild.get(&None).copied();
                }
            }
            _ => {}
        }
    }

    fn forget_channel(&mut self, channel_id: Snowflake) {
        if self.selected_channel == Some(channel_id) {
            self.selected_channel = None;
        }
        self.last_channel_per_guild
            .retain(|_, last| *last != channel_id);
        self.drafts.remove(&channel_id);
        self.revealed_blocked.remove(&channel_id);
        self.echo.forget(channel_id);
    }
}
