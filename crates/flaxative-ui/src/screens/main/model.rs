//! [`MainModel`]: everything the main screen shows, computed from the store.
//!
//! iced exposes no way to inspect an element tree, so this is the testable half of the
//! screen: [`model`] reads `&App` through the selectors of `flaxative-core`, and the views in
//! the sibling modules only draw what it returns.

use flaxative_core::chat::system_text::role_color;
use flaxative_core::selectors::DmRowModel;
use flaxative_core::selectors::cosmetics::RowCosmetics;
use flaxative_core::selectors::members::{
    MemberGroupKind, RowLines, WindowGroup, WindowMember, WindowRow, display_name, member_window,
    status_of,
};
use flaxative_core::selectors::sidebar::{ChannelIcon, RowClick, row_click, row_icon};
use flaxative_core::selectors::{VoiceBadge, channel_tree, dm_list, rail_dms};
use flaxative_core::settings::accessibility::{
    RowClick as VoiceClick, VoiceRowOutcome, voice_row_click,
};
use flaxative_core::{
    App, Auth, Avatar, MediaImage, MuteTarget, mention_count, notif_settings, unread,
};
use fluxer_proto::prefs::AccessibilityValues;
use fluxer_proto::{Channel, ChannelType, GuildMember, Snowflake, UserPartial, UserStatus};

use super::media::user_avatar;

/// Shown in place of an acronym for a guild whose name has no letters or is not known
/// (`GUILD_ACRONYM_FALLBACK` in `fork:fluxer_app/src/features/guild/utils/GuildAcronymUtils.ts`).
pub const ACRONYM_FALLBACK: &str = "?";
/// The longest acronym drawn in a guild icon.
pub const ACRONYM_MAX_CHARS: usize = 4;
/// The sidebar's title while the DM list is open.
pub const DM_LIST_TITLE: &str = "Direct Messages";
/// `getGroupDMAccentColor`'s colours (`fork:fluxer_app/src/features/channel/utils/GroupDMColorUtils.ts:3`).
const GROUP_DM_COLORS: [u32; 8] = [
    0x0025_63eb,
    0x007c_3aed,
    0x00c0_26d3,
    0x00e1_1d48,
    0x00ea_580c,
    0x0005_9669,
    0x000d_9488,
    0x000e_7490,
];

/// What the main screen shows.
#[derive(Clone, Debug, PartialEq)]
pub struct MainModel {
    /// The button above the guilds that opens the DM list.
    pub home: HomeItem,
    /// The DMs and group DMs with unread messages, between the DM button and the guilds
    /// (`rail_dms`, #783).
    pub rail_dms: Vec<DmRowModel>,
    /// The guild rail, in display order.
    pub guilds: Vec<GuildRailItem>,
    pub sidebar: SidebarModel,
    /// The logged-in user, at the bottom of the sidebar.
    pub user: UserAreaModel,
    pub header: HeaderModel,
    /// The member list of the selected guild (the rows near its viewport), or of the
    /// selected group DM; `None` when it is toggled off or there is none.
    pub members: Option<Members>,
    /// The call panel of a call on another account of the client (multi-instance spec §8,
    /// plan Task 30: [`voice_panel::elsewhere`](super::voice_panel::elsewhere)), drawn
    /// where the store's own panel goes when it has none. [`model`] leaves it `None`: one
    /// store knows no other account; the client's view sets it.
    pub call_elsewhere: Option<super::voice_panel::VoicePanelModel>,
}

/// The DM button of the guild rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomeItem {
    /// The DM list is open (no guild is selected).
    pub selected: bool,
    /// A DM has a message newer than its read marker.
    pub unread: bool,
    /// Unread mentions over all DMs.
    pub mentions: u32,
}

/// One guild of the rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildRailItem {
    pub id: Snowflake,
    /// Shared by consecutive members of one named folder.
    pub folder: Option<std::sync::Arc<fluxer_proto::models::settings::GuildFolder>>,
    /// Empty for a guild known only as an unavailable stub.
    pub name: String,
    /// The icon image (still and, for an `a_` hash, animated), when the guild has one.
    pub icon: Option<MediaImage>,
    /// Drawn when there is no icon, and while it loads.
    pub acronym: String,
    pub selected: bool,
    /// A channel the user may view has a message newer than its read marker.
    pub unread: bool,
    /// Unread mentions over the channels the user may view.
    pub mentions: u32,
    /// How many messages are unread over the channels that make [`unread`](Self::unread)
    /// (unread counts spec §7.5,
    /// [`guild_unread_count`](flaxative_core::guild_unread_count)), capped at 100 (drawn
    /// "99+"): drawn as the count tab in place of the pill. `None` (no capability, a count
    /// not known, or 0) draws the plain pill.
    pub unread_count: Option<u32>,
    /// The server cannot load the guild right now.
    pub unavailable: bool,
    /// The rail's voice badge on the guild's icon (`VoiceBadge.tsx`,
    /// [`guild_voice_badge`](flaxative_core::selectors::guild_voice_badge)): the screen share
    /// icon when somebody in one of its voice channels shares their screen, else the camera
    /// when somebody has a camera on (Camera spec §10.3), else the speaker when somebody is
    /// in voice (#1579); `None` while nobody is.
    pub voice: Option<VoiceBadge>,
    /// The guild is muted: its tooltip's line under the name, "Muted" or "Muted until
    /// {datetime}" (`GuildListItemTooltip.tsx:216-229`, Daily use 30). The icon is not
    /// dimmed.
    pub muted: Option<String>,
}

/// The channel sidebar: a guild's channel tree, or the DM list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarModel {
    /// The guild's name, or [`DM_LIST_TITLE`].
    pub title: String,
    /// Width in logical pixels (`UiState::sidebar_width`).
    pub width: u16,
    /// The selected guild's banner, shown at the top of the sidebar.
    pub banner: Option<MediaImage>,
    /// How the banner is laid out (#208).
    pub banner_layout: BannerLayout,
    pub sections: Vec<SidebarSectionModel>,
    /// Account-scoped Favorite channel shortcuts that still resolve to accessible channels.
    pub favorites: Vec<ChannelItem>,
    /// Account-synced categories and only their currently accessible favorites.
    pub favorite_categories: Vec<FavoriteCategoryModel>,
    /// The DM list's rows while no guild is selected (the sections are then empty).
    pub dms: Option<Vec<DmRowModel>>,
    /// The personal notes entry above them, when the server sent the notes channel.
    pub notes: Option<super::dms::notes::NotesEntry>,
}

/// A Favorite category uses the same channel rows as the rest of the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FavoriteCategoryModel {
    pub id: String,
    pub name: String,
    pub collapsed: bool,
    pub channels: Vec<ChannelItem>,
}

/// How the sidebar lays out the guild banner (`useGuildBannerPresentation.ts`,
/// `GuildDetachedBanner.tsx`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BannerLayout {
    /// Width over height: the banner's own (`banner_width` / `banner_height`) clamped to
    /// the wide-asset range (16:9 to 32:9, `clampWideAssetAspectRatio`), else 16:9; `None`
    /// for a detached banner without a known size.
    pub aspect: Option<f32>,
    /// `DETACHED_BANNER`: a block at the top of the channel list instead of under the
    /// header; it does not collapse.
    pub detached: bool,
    /// The banner's height in pixels, when known (a detached banner without an aspect is
    /// this high, 240 when unknown).
    pub height: Option<u32>,
}

impl Default for BannerLayout {
    fn default() -> Self {
        Self {
            aspect: Some(BANNER_DEFAULT_ASPECT),
            detached: false,
            height: None,
        }
    }
}

// The aspect is a finite ratio of two sizes (or the default), never NaN.
impl Eq for BannerLayout {}

/// `GUILD_BANNER_DEFAULT_ASPECT_RATIO` / `WIDE_ASSET_ASPECT_RATIO`.
pub const BANNER_DEFAULT_ASPECT: f32 = 16.0 / 9.0;

impl BannerLayout {
    /// The layout of `guild`'s banner.
    #[must_use]
    pub fn of(guild: &fluxer_proto::Guild) -> Self {
        #[expect(clippy::cast_precision_loss, reason = "picture sizes")]
        let own = match (guild.banner_width, guild.banner_height) {
            (Some(width), Some(height)) if width > 0 && height > 0 => Some(
                (width as f32 / height as f32)
                    .clamp(BANNER_DEFAULT_ASPECT, BANNER_DEFAULT_ASPECT / 0.5),
            ),
            _ => None,
        };
        let detached = guild.features.iter().any(|f| f == "DETACHED_BANNER");
        Self {
            aspect: if detached {
                own
            } else {
                Some(own.unwrap_or(BANNER_DEFAULT_ASPECT))
            },
            detached,
            height: guild.banner_height,
        }
    }
}

/// The logged-in user, as the bottom of the sidebar shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserAreaModel {
    /// Display name or username; empty while logged out.
    pub name: String,
    pub status: UserStatus,
    pub avatar: Avatar,
    /// The community tag the user wears (#1530), as the selected community shows it.
    pub tag: Option<flaxative_core::guild_tags::TagChip>,
}

/// A category and its channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarSectionModel {
    /// The category's name; `None` for channels outside a category and for the DM list.
    pub category: Option<String>,
    /// The category's id, by which the sidebar remembers that it is collapsed; `None`
    /// where [`category`](Self::category) is.
    pub category_id: Option<Snowflake>,
    /// The category is muted by its own override: its header is drawn dimmed (Daily use 30).
    pub category_muted: bool,
    pub channels: Vec<ChannelItem>,
}

/// One row of the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelItem {
    pub id: Snowflake,
    pub guild_id: Option<Snowflake>,
    pub name: String,
    /// The store's icon for the channel (spec §18.2 table).
    pub icon: ChannelIcon,
    /// What a click does.
    pub click: RowClick,
    pub selected: bool,
    pub unread: bool,
    pub mentions: u32,
    /// Typing on a nonselected guild channel; not the composer's or DM's indicator.
    pub typing: Option<super::channel_typing::Indicator>,
    /// The channel is muted by its own override (`isChannelDirectlyMuted`): the row is drawn
    /// at half opacity (`ChannelItem.module.css` `.channelItemMutedState`, Daily use 30).
    pub muted: bool,
    /// A voice channel's row: what a click and a double click do, as "Require double-click
    /// to join voice channels" and "Confirm before joining voice channels" say (Settings
    /// plan Task 20, `settings::accessibility::voice_row_click`). `None` for other rows.
    pub voice_clicks: Option<VoiceClicks>,
    /// The permitted hover controls on a guild voice channel.
    pub voice_actions: Option<VoiceRowActions>,
}

/// Each field is derived from current permissions and the existing accessibility setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceRowActions {
    pub chat: bool,
    pub invite: bool,
    pub edit: bool,
}

impl VoiceRowActions {
    pub(crate) fn any(self) -> bool {
        self.chat || self.invite || self.edit
    }
}

/// What a click and a double click on a voice channel's row do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceClicks {
    pub single: VoiceRowOutcome,
    pub double: VoiceRowOutcome,
}

impl VoiceClicks {
    /// The clicks of a voice channel the user may join (`joinable`: may connect and is not
    /// in it), under the account's accessibility values.
    #[must_use]
    pub fn of(values: &AccessibilityValues, joinable: bool) -> Self {
        let outcome = |click| voice_row_click(values, click, !joinable, joinable);
        Self {
            single: outcome(VoiceClick::Single),
            double: outcome(VoiceClick::Double),
        }
    }
}

/// `getGroupDMAccentColor(channelId)`: the Java-style string hash of the id, modulo 8.
#[must_use]
pub fn group_dm_color(channel_id: Snowflake) -> u32 {
    let hash = channel_id.0.to_string().bytes().fold(0i32, |hash, b| {
        hash.wrapping_shl(5)
            .wrapping_sub(hash)
            .wrapping_add(i32::from(b))
    });
    GROUP_DM_COLORS[usize::try_from(hash.unsigned_abs() % 8).unwrap_or(0)]
}

impl ChannelItem {
    /// A channel remains visible in a collapsed category, as in ChannelListContent.
    pub(crate) fn visible_when_collapsed(&self, connected: bool) -> bool {
        self.selected || self.unread || self.mentions > 0 || connected
    }

    /// What a click on the row asks for (`row_click`): select it, join the voice channel,
    /// open the link channel's URL through the external-link check, or fold the category.
    #[must_use]
    pub fn on_press(&self) -> super::Message {
        if let Some(clicks) = self.voice_clicks {
            return self.voice_message(clicks.single);
        }
        match &self.click {
            RowClick::JoinVoice => super::Message::JoinVoice {
                guild_id: self.guild_id,
                channel_id: self.id,
            },
            RowClick::OpenLink(url) => super::Message::OpenExternal(url.clone()),
            RowClick::ToggleCategory => super::Message::ToggleCategory(self.id),
            RowClick::Select => super::Message::SelectChannel(self.id),
        }
    }

    /// What a double click asks for, when it joins where a single click does not: "Require
    /// double-click to join voice channels" is on.
    #[must_use]
    pub fn on_double_press(&self) -> Option<super::Message> {
        let clicks = self.voice_clicks?;
        (clicks.double == VoiceRowOutcome::Join && clicks.single != VoiceRowOutcome::Join)
            .then(|| self.voice_message(clicks.double))
    }

    fn voice_message(&self, outcome: VoiceRowOutcome) -> super::Message {
        let (guild_id, channel_id) = (self.guild_id, self.id);
        match outcome {
            VoiceRowOutcome::Join => super::Message::JoinVoice {
                guild_id,
                channel_id,
            },
            VoiceRowOutcome::Confirm => super::Message::AskJoinVoice {
                guild_id,
                channel_id,
            },
            VoiceRowOutcome::Open
                if self
                    .voice_clicks
                    .is_some_and(|clicks| clicks.double == VoiceRowOutcome::Join) =>
            {
                super::Message::VoiceChannelAction {
                    channel_id,
                    action: super::VoiceChannelAction::OpenChat,
                }
            }
            VoiceRowOutcome::Open | VoiceRowOutcome::Nothing => {
                super::Message::SelectChannel(channel_id)
            }
        }
    }
}

/// The bar above the message view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeaderModel {
    /// The selected channel's name; `None` when no channel is open.
    pub channel_name: Option<String>,
    /// The selected channel's topic, when it has one.
    pub topic: Option<String>,
    /// The open channel's icon; `None` when no channel is open.
    pub icon: Option<ChannelIcon>,
    /// Messages of the open voice channel's chat newer than the read marker, for the chat
    /// button while the chat is hidden (`voiceTextUnreadCount`, `GuildChannelView.tsx:225`).
    pub chat_unread: u32,
    /// A guild or a group DM is selected, so there is a member list to toggle.
    pub has_members: bool,
    /// The member list is toggled on (`UiState::member_list_open`).
    pub members_open: bool,
}

/// One section of the member list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberGroupModel {
    /// The hoisted role's name, "Online" or "Offline".
    pub label: String,
    /// The number in the header: the group's members, also those not loaded.
    pub count: u64,
    pub members: Vec<MemberModel>,
    /// The hoisted role's icon, before the label (`MemberListGroupHeader.tsx`, 16 px, #210).
    pub icon: Option<flaxative_core::selectors::members::RoleIconModel>,
}

/// The member list the screen shows (member list ranges plan, Decision 4): a community's,
/// windowed, or a group DM's groups, every row of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Members {
    Community(MemberListModel),
    GroupDm(Vec<MemberGroupModel>),
}

impl Members {
    /// How the list is laid out: a community's in slots, a group DM's column.
    #[must_use]
    pub fn kind(&self) -> super::member_list::ListKind {
        match self {
            Self::Community(_) => super::member_list::ListKind::Community,
            Self::GroupDm(_) => super::member_list::ListKind::GroupDm,
        }
    }

    /// The groups of the rows built: a group DM's groups; a community's headers each with the
    /// member rows built under it (every row, for a list that fits the rows built), the groups
    /// none of whose rows is built left out. Placeholders are left out. For tests.
    #[must_use]
    pub fn groups(&self) -> Vec<MemberGroupModel> {
        match self {
            Self::GroupDm(groups) => groups.clone(),
            Self::Community(list) => list.groups(),
        }
    }

    /// The member rows built, in list order.
    pub fn members(&self) -> Box<dyn Iterator<Item = &MemberModel> + '_> {
        match self {
            Self::GroupDm(groups) => Box::new(groups.iter().flat_map(|group| &group.members)),
            Self::Community(list) => Box::new(list.members().map(|(_, member)| member)),
        }
    }
}

/// A community's member list, windowed (member list ranges spec §5.3–§5.6): what the virtual
/// list (`member_list::windowed`) draws and the image passes ask for. It holds every group's
/// header and count, the rows near the viewport (never the whole list) and the Activity
/// section's players.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemberListModel {
    /// Every group, in list order (groups of 0 included): what a [`RowModel::Header`] points
    /// at.
    pub headers: Vec<GroupHeaderModel>,
    /// Each group's member count, in list order, for `member_list::layout::Metrics`; a list
    /// without groups: its member count alone.
    pub counts: Vec<u64>,
    /// Whether the list has groups (spec §5.7: a list the server sent without groups is its
    /// member rows alone).
    pub grouped: bool,
    /// The row of `rows[0]`.
    pub first: u64,
    /// The rows near the viewport (`Metrics::built`), never the whole list.
    pub rows: Vec<RowModel>,
    /// The members of rows 0–99 who play a game, in row order: the Activity section's
    /// players (spec §5.5).
    pub players: Vec<MemberModel>,
}

/// A group's header in a [`MemberListModel`]: "Moderators — 2", after the role's icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupHeaderModel {
    /// The hoisted role's name, "Online" or "Offline".
    pub label: String,
    /// The group's members, also those not loaded.
    pub count: u64,
    /// The hoisted role's icon (#210).
    pub icon: Option<flaxative_core::selectors::members::RoleIconModel>,
}

/// One row of a [`MemberListModel`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowModel {
    /// The header of [`MemberListModel::headers`]`[i]`.
    Header(usize),
    /// A member row the client holds.
    Member(Box<MemberModel>),
    /// A member row the client does not hold yet: a placeholder (`widgets::skeleton`).
    Placeholder,
}

impl MemberListModel {
    /// The list's rows in pixels, the Activity section of its players (with `expansion`)
    /// above them.
    #[must_use]
    pub fn metrics<'e>(
        &self,
        expansion: impl Into<super::member_list::Expansion<'e>>,
    ) -> super::member_list::layout::Metrics<'_> {
        super::member_list::list_metrics(self, expansion.into())
    }

    /// The rows built: their row numbers.
    #[must_use]
    pub fn built(&self) -> std::ops::Range<u64> {
        self.first..self.first + self.rows.len() as u64
    }

    /// Row `row`, if it is built.
    #[must_use]
    pub fn row(&self, row: u64) -> Option<&RowModel> {
        let index = usize::try_from(row.checked_sub(self.first)?).ok()?;
        self.rows.get(index)
    }

    /// The member rows built, with their row numbers, in list order.
    pub fn members(&self) -> impl Iterator<Item = (u64, &MemberModel)> {
        (self.first..)
            .zip(&self.rows)
            .filter_map(|(row, model)| match model {
                RowModel::Member(member) => Some((row, member.as_ref())),
                RowModel::Header(_) | RowModel::Placeholder => None,
            })
    }

    /// See [`Members::groups`].
    #[must_use]
    pub fn groups(&self) -> Vec<MemberGroupModel> {
        let metrics = self.metrics(false);
        let mut groups: Vec<(usize, MemberGroupModel)> = Vec::new();
        for (row, model) in (self.first..).zip(&self.rows) {
            let RowModel::Member(member) = model else {
                continue;
            };
            let group = metrics.group_of(row).unwrap_or(0);
            if groups.last().is_none_or(|(at, _)| *at != group) {
                let header = self.headers.get(group);
                groups.push((
                    group,
                    MemberGroupModel {
                        label: header.map_or_else(|| "Online".to_owned(), |h| h.label.clone()),
                        count: header
                            .map_or(self.counts.first().copied().unwrap_or(0), |h| h.count),
                        members: Vec::new(),
                        icon: header.and_then(|h| h.icon.clone()),
                    },
                ));
            }
            if let Some((_, last)) = groups.last_mut() {
                last.members.push(member.as_ref().clone());
            }
        }
        groups.into_iter().map(|(_, group)| group).collect()
    }

    /// The windowed list of `groups`, every row held, at `viewport` with `expansion`: the
    /// Activity section's players are those of rows 0–99 who play. For tests and scenes that
    /// lay a community's list out from groups (`member_list::view_groups`).
    #[must_use]
    pub fn of_groups<'e>(
        groups: &[MemberGroupModel],
        viewport: super::member_list::MemberViewport,
        expansion: impl Into<super::member_list::Expansion<'e>>,
    ) -> Self {
        let mut rows = Vec::new();
        for (index, group) in groups.iter().enumerate() {
            // A group of 0 takes no row (`layout::Metrics`).
            if group.members.is_empty() {
                continue;
            }
            rows.push(RowModel::Header(index));
            rows.extend(
                group
                    .members
                    .iter()
                    .map(|member| RowModel::Member(Box::new(member.clone()))),
            );
        }
        let players = rows
            .iter()
            .take(usize::try_from(RESIDENT_ROWS.end).unwrap_or(usize::MAX))
            .filter_map(|row| match row {
                RowModel::Member(member) if member.game.is_some() => Some(member.as_ref().clone()),
                _ => None,
            })
            .collect();
        let mut list = Self {
            headers: groups
                .iter()
                .map(|group| GroupHeaderModel {
                    label: group.label.clone(),
                    count: group.count,
                    icon: group.icon.clone(),
                })
                .collect(),
            counts: groups
                .iter()
                .map(|group| group.members.len() as u64)
                .collect(),
            grouped: true,
            first: 0,
            rows,
            players,
        };
        let built = list.metrics(expansion).built(viewport);
        let start = usize::try_from(built.start).unwrap_or(usize::MAX);
        let end = usize::try_from(built.end).unwrap_or(usize::MAX);
        list.rows = list.rows.drain(..).take(end).skip(start).collect();
        list.first = built.start;
        list
    }
}

/// One row of the member list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberModel {
    pub user_id: Snowflake,
    /// Nickname, display name or username, in that order.
    pub name: String,
    pub status: UserStatus,
    /// The member owns the guild.
    pub owner: bool,
    /// The colour (`0xRRGGBB`) of their highest role that has one, as in the messages.
    pub role_color: Option<u32>,
    /// The account is a bot's.
    pub bot: bool,
    /// The member's avatar for the guild, else the user's.
    pub avatar: Avatar,
    /// The custom status line under the name; `None` without one. In a community's list it
    /// is the one the row's own list entry carried (#1537), so it never contradicts the row's
    /// section.
    pub custom_status: Option<flaxative_core::presence::CustomStatusView>,
    /// The game they play (#1413), at the store's clock: one more line in the row
    /// ([`member_list::row_height`](super::member_list::row_height); in a community's list only
    /// without a custom status) and a card in the
    /// Activity section (game icons spec §7.8).
    pub game: Option<super::member_list::GameBlock>,
    /// The member's banner and name font (Member cosmetics plan, Task 26; spec §5.9):
    /// `None` when they wear nothing usable, while "Show member name styles" is off, and on a
    /// server without member cosmetics (`selectors::cosmetics::row_cosmetics`). A group DM's
    /// rows have none.
    pub cosmetics: Option<RowCosmetics>,
}

impl MemberModel {
    /// The row lines of `user_id` in `app` from the account-wide store
    /// ([`MemberModel::custom_status`] and [`MemberModel::game`]): a group DM's list, which
    /// has no list of the server's.
    #[must_use]
    pub fn lines(
        app: &App,
        user_id: Snowflake,
    ) -> (
        Option<flaxative_core::presence::CustomStatusView>,
        Option<super::member_list::GameBlock>,
    ) {
        let custom = super::status_popout::line(app, user_id);
        let game = super::member_list::game_block(app, user_id, app.notif_settings.now());
        (custom, game)
    }

    /// The row lines of a community list's row (#1537): `lines` as the row's own presence
    /// carried them, for a row showing `status`. The user's own row shows the own broadcast
    /// (`status_popout::activity`) while it is not offline.
    #[must_use]
    pub fn listed_lines(
        app: &App,
        user_id: Snowflake,
        status: &UserStatus,
        lines: &RowLines,
    ) -> (
        Option<flaxative_core::presence::CustomStatusView>,
        Option<super::member_list::GameBlock>,
    ) {
        let now = app.notif_settings.now();
        let own = app.session.user().is_some_and(|me| me.id == user_id);
        let offline = matches!(status, UserStatus::Offline | UserStatus::Invisible);
        let game = if own {
            (!offline)
                .then(|| super::status_popout::activity(app, user_id))
                .flatten()
        } else {
            lines.activity.clone()
        };
        (
            lines.custom_status.clone(),
            game.map(|game| super::member_list::block_of(app, game, now)),
        )
    }
}

/// Accessible, sorted Favorites rows, in the same order as the sidebar renders them.
pub(super) fn favorite_sidebar(app: &App) -> (Vec<ChannelItem>, Vec<FavoriteCategoryModel>) {
    app.user_settings.queue.prefs().map_or_else(
        || (Vec::new(), Vec::new()),
        |prefs| {
            let state = &prefs.favorites;
            let mut entries = state.channels.iter().collect::<Vec<_>>();
            entries.sort_by_key(|favorite| favorite.position);
            let row = |favorite: &fluxer_proto::prefs::FavoriteChannel| {
                let channel = flaxative_core::settings::favorite_channel(
                    app,
                    &favorite.channel_id,
                    &favorite.guild_id,
                )?;
                if state.hide_muted_channels
                    && channel.guild_id.is_some()
                    && flaxative_core::notif_settings::is_category_or_channel_muted(
                        app, channel.id,
                    )
                {
                    return None;
                }
                Some(channel_item(
                    app,
                    channel,
                    flaxative_core::notif_settings::muted_until(
                        app,
                        MuteTarget::Channel(channel.id),
                    )
                    .is_some(),
                ))
            };
            let mut categories = state.categories.iter().collect::<Vec<_>>();
            categories.sort_by_key(|category| category.position);
            let nested = categories
                .iter()
                .map(|category| FavoriteCategoryModel {
                    id: category.id.clone(),
                    name: category.name.clone(),
                    collapsed: state.collapsed_category_ids.contains(&category.id),
                    channels: entries
                        .iter()
                        .filter(|favorite| favorite.parent_id.as_ref() == Some(&category.id))
                        .filter_map(|favorite| row(favorite))
                        .collect(),
                })
                .collect();
            // A removed or unknown parent never hides an otherwise accessible shortcut.
            let ungrouped = entries
                .iter()
                .filter(|favorite| {
                    favorite
                        .parent_id
                        .as_ref()
                        .is_none_or(|id| !categories.iter().any(|category| &category.id == id))
                })
                .filter_map(|favorite| row(favorite))
                .collect();
            (ungrouped, nested)
        },
    )
}

/// What the main screen shows for `app`, its member list at the first screen with the
/// Activity section collapsed ([`model_with`] with a fresh `member_list::State`). A
/// logged-out store gives an empty screen.
#[must_use]
pub fn model(app: &App) -> MainModel {
    model_with(app, &super::member_list::State::default())
}

/// What the main screen shows for `app`, its member list built for where `list` (the list's
/// view-local state) says it is scrolled and what of its Activity section is expanded: a
/// community's list holds only the rows near its viewport (member list ranges spec §5.6).
#[must_use]
pub fn model_with(app: &App, list: &super::member_list::State) -> MainModel {
    let selected_guild = app
        .ui
        .selected_guild
        .filter(|id| app.guilds.by_id.contains_key(id));
    let selected_channel = app
        .ui
        .selected_channel
        .and_then(|id| app.channels.by_id.get(&id));

    let (home, rail_dms, guilds) = rail_parts(app);

    let sections = match selected_guild {
        Some(guild) => channel_tree(app, guild)
            .into_iter()
            .map(|section| SidebarSectionModel {
                category_id: section.category.as_ref().map(|category| category.id),
                category_muted: section.category_muted,
                channels: section
                    .channels
                    .iter()
                    .map(|channel| channel_item(app, channel, section.muted.contains(&channel.id)))
                    .collect(),
                category: section
                    .category
                    .map(|category| category.name.unwrap_or_default()),
            })
            .collect(),
        None => Vec::new(),
    };
    let (favorites, favorite_categories) = favorite_sidebar(app);
    let dm_rows = selected_guild.is_none().then(|| super::dms::rows(app));
    let title = selected_guild
        .and_then(|id| app.guilds.by_id.get(&id))
        .map_or_else(|| DM_LIST_TITLE.to_owned(), |r| r.guild.name.clone());
    let banner = selected_guild
        .and_then(|id| app.guilds.by_id.get(&id))
        .and_then(|record| {
            let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
                return None;
            };
            flaxative_core::guild_banner(endpoints, record.guild.id, record.guild.banner.as_deref())
        });

    let group_dm = selected_channel
        .filter(|channel| channel.guild_id.is_none() && channel.r#type == ChannelType::GroupDm)
        .map(|channel| channel.id);
    let header = HeaderModel {
        channel_name: selected_channel.map(|channel| channel_name(app, channel)),
        topic: selected_channel
            .and_then(|channel| channel.topic.clone())
            .filter(|topic| !topic.trim().is_empty()),
        icon: selected_channel.map(|channel| row_icon(app, channel)),
        chat_unread: selected_channel
            .filter(|channel| channel.r#type == ChannelType::GuildVoice)
            .map_or(0, |channel| chat_unread(app, channel.id)),
        // A forum or media channel has no members toggle (`showMembersToggle={false}`).
        has_members: (selected_guild.is_some() || group_dm.is_some())
            && !selected_channel.is_some_and(|channel| super::forum::is_forum(app, channel.id)),
        members_open: app.ui.member_list_open,
    };

    let members = members_of(app, list, selected_guild, group_dm);

    let user = app.session.user().map_or(
        UserAreaModel {
            name: String::new(),
            status: UserStatus::Offline,
            avatar: Avatar::Default(0),
            tag: None,
        },
        |me| UserAreaModel {
            name: display_name(app, me.id, None),
            status: status_of(app, me.id),
            avatar: user_avatar(app, me.id, None),
            tag: flaxative_core::guild_tags::tag_chip(app, me.id, None, selected_guild),
        },
    );

    MainModel {
        home,
        rail_dms,
        guilds,
        user,
        sidebar: SidebarModel {
            title,
            width: app.machine.ui.sidebar_width,
            banner,
            banner_layout: selected_guild
                .and_then(|id| app.guilds.by_id.get(&id))
                .map(|record| BannerLayout::of(&record.guild))
                .unwrap_or_default(),
            sections,
            favorites,
            favorite_categories,
            dms: dm_rows,
            notes: selected_guild
                .is_none()
                .then(|| super::dms::notes::entry(app))
                .flatten(),
        },
        header,
        members,
        call_elsewhere: None,
    }
}

/// The guild rail of `app`: the DM button, the DMs with unread messages under it, the guilds
/// in display order. [`model`] and `RailModel::solo` both take it from here.
pub(crate) fn rail_parts(app: &App) -> (HomeItem, Vec<DmRowModel>, Vec<GuildRailItem>) {
    let selected_guild = app
        .ui
        .selected_guild
        .filter(|id| app.guilds.by_id.contains_key(id));
    let dms = dm_list(app);
    let home = HomeItem {
        selected: selected_guild.is_none(),
        unread: dms.iter().any(|channel| unread(app, channel.id)),
        mentions: dms.iter().fold(0, |sum, channel| {
            sum.saturating_add(mention_count(app, channel.id))
        }),
    };
    let mut guilds = Vec::new();
    for run in flaxative_core::selectors::sidebar::guild_sections(app) {
        let folder = std::sync::Arc::new(run);
        for &id in &folder.guild_ids {
            if let Some(mut item) = guild_item(app, id, selected_guild == Some(id)) {
                if folder.id.is_some() {
                    item.folder = Some(std::sync::Arc::clone(&folder));
                }
                guilds.push(item);
            }
        }
    }
    (home, rail_dms(app), guilds)
}

/// Loaded messages of `channel` newer than the user's read marker, written by others.
fn chat_unread(app: &App, channel: Snowflake) -> u32 {
    let last_read = app
        .read_state
        .by_channel
        .get(&channel)
        .and_then(|state| state.last_message_id);
    let me = app.session.user().map(|user| user.id);
    app.messages.by_channel.get(&channel).map_or(0, |messages| {
        let count = messages
            .items
            .iter()
            .filter(|(id, record)| Some(**id) > last_read && Some(record.message.author.id) != me)
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    })
}

fn guild_item(app: &App, id: Snowflake, selected: bool) -> Option<GuildRailItem> {
    let record = app.guilds.by_id.get(&id)?;
    let channels: Vec<Snowflake> = channel_tree(app, id)
        .into_iter()
        .flat_map(|section| section.channels)
        .map(|channel| channel.id)
        .collect();
    Some(GuildRailItem {
        id,
        folder: None,
        name: record.guild.name.clone(),
        icon: match &app.session.auth {
            Auth::LoggedIn { endpoints, .. } => {
                flaxative_core::guild_icon(endpoints, id, record.guild.icon.as_deref())
            }
            _ => None,
        },
        acronym: acronym(&record.guild.name),
        selected,
        unread: channels.iter().any(|channel| unread(app, *channel)),
        mentions: channels.iter().fold(0, |sum, channel| {
            sum.saturating_add(mention_count(app, *channel))
        }),
        unread_count: flaxative_core::guild_unread_count(app, id),
        unavailable: record.unavailable,
        voice: flaxative_core::selectors::guild_voice_badge(app, id),
        muted: notif_settings::muted_until(app, MuteTarget::Guild(id))
            .map(|state| notif_settings::muted_text(app, state)),
    })
}

fn channel_item(app: &App, channel: &Channel, muted: bool) -> ChannelItem {
    ChannelItem {
        id: channel.id,
        name: channel_name(app, channel),
        guild_id: channel.guild_id,
        icon: row_icon(app, channel),
        click: row_click(app, channel),
        selected: app.ui.selected_channel == Some(channel.id),
        unread: unread(app, channel.id),
        mentions: mention_count(app, channel.id),
        typing: super::channel_typing::model(
            app,
            channel.id,
            channel.guild_id,
            app.ui.selected_channel == Some(channel.id),
        ),
        muted,
        voice_actions: (channel.r#type == ChannelType::GuildVoice).then(|| VoiceRowActions {
            chat: !flaxative_core::selectors::settings_pages::accessibility(app)
                .voice_channel_join_requires_double_click,
            invite: flaxative_core::invites::can_invite(app, channel.id),
            edit: flaxative_core::menus::can_edit_channel(app, channel.id),
        }),
        voice_clicks: (channel.r#type == ChannelType::GuildVoice).then(|| {
            VoiceClicks::of(
                &flaxative_core::selectors::settings_pages::accessibility(app),
                row_click(app, channel) == RowClick::JoinVoice,
            )
        }),
    }
}

/// A channel's own name; a community channel without one is named after its type ("Text",
/// "Voice", …, `ChannelUtils.getName`, #479), a DM without one after the other users in it.
pub(crate) fn channel_name(app: &App, channel: &Channel) -> String {
    if channel.r#type == ChannelType::DmPersonalNotes {
        return super::dms::notes::PERSONAL_NOTES.to_owned();
    }
    if let Some(name) = channel.name.as_deref().filter(|name| !name.is_empty()) {
        return name.to_owned();
    }
    if channel.guild_id.is_some() {
        return flaxative_core::channels::type_label(channel).to_owned();
    }
    let me = app.session.user().map(|user| user.id);
    let names: Vec<String> = channel
        .recipients
        .iter()
        .filter(|user| Some(user.id) != me)
        .map(|user| display_name(app, user.id, None))
        .collect();
    if names.is_empty() {
        // A DM with nobody else in it: the user's own notes.
        return me.map_or_else(String::new, |me| display_name(app, me, None));
    }
    names.join(", ")
}

/// The member list while it is open: the selected guild's rows near `list`'s viewport, or the
/// selected group DM's groups; `None` while it is closed or there is none.
fn members_of(
    app: &App,
    list: &super::member_list::State,
    guild: Option<Snowflake>,
    group_dm: Option<Snowflake>,
) -> Option<Members> {
    if !app.ui.member_list_open {
        return None;
    }
    match (guild, group_dm) {
        (Some(guild), _) => Some(Members::Community(community_list(
            app,
            guild,
            list.viewport(),
            list.expansion(),
        ))),
        (None, Some(group)) => Some(Members::GroupDm(super::dms::member_groups(app, group))),
        (None, None) => None,
    }
}

/// Whether `user_id` has a row in the member list the screen shows, without building the
/// list's model (`member_list::in_shown_list`): `None` while the list is closed or there is
/// none. A community's list: a row the client holds of the subscribed list (the rows of its
/// ranges, never the whole list), else of the list built from every member the client has;
/// a group DM's: the user and the recipients.
pub(crate) fn shown_list_has(app: &App, user_id: Snowflake) -> Option<bool> {
    if !app.ui.member_list_open {
        return None;
    }
    let me = app.session.user().map(|me| me.id);
    if let Some(guild) = app
        .ui
        .selected_guild
        .filter(|id| app.guilds.by_id.contains_key(id))
    {
        let record = app.guilds.by_id.get(&guild)?;
        if record.unavailable {
            return Some(false);
        }
        return Some(match app.member_lists.get(guild) {
            Some(list) => list.rows_in(0..list.total_rows()).any(|(_, row)| {
                matches!(
                    row,
                    flaxative_core::member_list::MemberListRow::Member(listed)
                        if listed.member.user.id() == user_id
                )
            }),
            None => record.members.contains_key(&user_id),
        });
    }
    let channel = app
        .ui
        .selected_channel
        .and_then(|id| app.channels.by_id.get(&id))
        .filter(|channel| channel.guild_id.is_none() && channel.r#type == ChannelType::GroupDm)?;
    Some(me == Some(user_id) || channel.recipients.iter().any(|user| user.id == user_id))
}

/// The rows the Activity section draws on (member list ranges spec §5.5): rows 0–99, the
/// range that is always subscribed.
const RESIDENT_ROWS: std::ops::Range<u64> = 0..100;

/// The community list of `guild` at `viewport` (member list ranges spec §5.3–§5.6): every
/// group's header, its counts, the Activity section's players from rows 0–99, and the rows
/// [`Metrics::built`](super::member_list::layout::Metrics::built) finds near the viewport,
/// each a member, a header or a placeholder for a row the client does not hold. Costs the
/// rows built and the 100 resident rows, never the list's length (but the list the client
/// builds from its members before the server's first answer, which is all held). Empty for
/// an unknown or unavailable guild.
fn community_list(
    app: &App,
    guild: Snowflake,
    viewport: super::member_list::MemberViewport,
    expansion: super::member_list::Expansion<'_>,
) -> MemberListModel {
    let Some(resident) = member_window(app, guild, RESIDENT_ROWS) else {
        return MemberListModel::default();
    };
    let owner = app.guilds.by_id.get(&guild).map(|r| r.guild.owner_id);
    let grouped = !resident.groups.is_empty();
    let counts: Vec<u64> = if grouped {
        resident.groups.iter().map(|group| group.count).collect()
    } else {
        vec![resident.total_rows]
    };
    let headers = resident
        .groups
        .iter()
        .map(|group| header_model(app, group))
        .collect();
    // The players of rows 0–99, the own row among them (`resident_players` leaves it out:
    // its game is the own broadcast, which `listed_lines` reads).
    let players = resident
        .rows
        .iter()
        .filter_map(|row| match row {
            WindowRow::Member(member) => member_model(app, guild, owner, member, true),
            WindowRow::Header(_) | WindowRow::Missing => None,
        })
        .collect();
    let mut list = MemberListModel {
        headers,
        counts,
        grouped,
        first: 0,
        rows: Vec::new(),
        players,
    };
    let range = list.metrics(expansion).built(viewport);
    // The resident window again when the rows built lie in it (the top of the list).
    let (first, rows) = if range.end <= resident.first + resident.rows.len() as u64 {
        let skip = usize::try_from(range.start - resident.first).unwrap_or(usize::MAX);
        let take = usize::try_from(range.end - range.start).unwrap_or(0);
        (
            range.start,
            resident.rows.into_iter().skip(skip).take(take).collect(),
        )
    } else {
        let start = range.start;
        member_window(app, guild, range)
            .map_or((start, Vec::new()), |window| (window.first, window.rows))
    };
    list.first = first;
    list.rows = rows
        .iter()
        .map(|row| match row {
            WindowRow::Header(group) => RowModel::Header(*group),
            WindowRow::Member(member) => member_model(app, guild, owner, member, false)
                .map_or(RowModel::Placeholder, |member| {
                    RowModel::Member(Box::new(member))
                }),
            WindowRow::Missing => RowModel::Placeholder,
        })
        .collect();
    list
}

/// A group's header: its label, its count and its role's icon.
fn header_model(app: &App, group: &WindowGroup) -> GroupHeaderModel {
    GroupHeaderModel {
        label: group_label(group.kind, group.role.as_ref()),
        count: group.count,
        icon: group
            .role
            .as_ref()
            .filter(|_| group.kind == MemberGroupKind::Role)
            .and_then(|role| flaxative_core::selectors::members::role_icon(app, role, 2 * 16)),
    }
}

/// "Moderators", "Online" or "Offline".
fn group_label(kind: MemberGroupKind, role: Option<&fluxer_proto::Role>) -> String {
    match (kind, role) {
        (MemberGroupKind::Role, Some(role)) => role.name.clone(),
        (MemberGroupKind::Offline, _) => "Offline".to_owned(),
        (MemberGroupKind::Online | MemberGroupKind::Role, _) => "Online".to_owned(),
    }
}

/// The row of `member` in `guild`'s list; with `players_only`, `None` unless its row shows a
/// game (the Activity section's players). The row's lines come from its own presence (#1537),
/// the own row's game from the own broadcast.
fn member_model(
    app: &App,
    guild: Snowflake,
    owner: Option<Snowflake>,
    member: &WindowMember,
    players_only: bool,
) -> Option<MemberModel> {
    let user_id = member.member.user.id();
    let (custom_status, game) =
        MemberModel::listed_lines(app, user_id, &member.status, &member.lines);
    if players_only && game.is_none() {
        return None;
    }
    // The row's member is the copy the member list brought; the member cache and the user
    // store are refreshed by `GUILD_MEMBER_UPDATE` and `USER_UPDATE`, so both are preferred
    // (#1103), as `display_name` does.
    let record = app.guilds.by_id.get(&guild);
    let current = record
        .and_then(|record| record.members.get(&user_id))
        .unwrap_or(&member.member);
    let user = app.users.get(user_id).or_else(|| current.user.full());
    Some(MemberModel {
        user_id,
        name: display_name(app, user_id, Some(guild)),
        status: member.status.clone(),
        owner: owner == Some(user_id),
        role_color: record.and_then(|record| role_color(record, &current.roles)),
        bot: user.is_some_and(|user| user.bot),
        avatar: member_avatar(app, guild, current, user),
        custom_status,
        game,
        cosmetics: member.cosmetics.clone(),
    })
}

/// The avatar of a member-list row: the own avatar of `member` for the guild, else that of
/// `user`.
fn member_avatar(
    app: &App,
    guild: Snowflake,
    member: &GuildMember,
    user: Option<&UserPartial>,
) -> Avatar {
    let user_id = member.user.id();
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Avatar::Default(flaxative_core::media_urls::default_avatar_index(user_id));
    };
    match user {
        Some(user) => flaxative_core::member_avatar(
            endpoints,
            guild,
            user,
            member.avatar.as_deref(),
            flaxative_core::media_urls::AVATAR_SIZE_DEFAULT,
        ),
        None => Avatar::Default(flaxative_core::media_urls::default_avatar_index(user_id)),
    }
}

/// The initials drawn in the icon of a guild without an image: the first character of every
/// word of `name`, at most [`ACRONYM_MAX_CHARS`]; [`ACRONYM_FALLBACK`] when nothing is left.
///
/// The rule is `getGuildAcronym` of the web app: a word is a run of letters, digits and
/// underscores; a possessive `'s` before a space is dropped ("Bob's Burgers" is "BB");
/// punctuation between words is kept ("rust-lang" is "r-l"); spaces are not. The web app
/// does not cap the length (it shrinks the font instead); the cap is this client's.
///
/// Combining marks are not recognised (the standard library has no table for them): a name
/// written with decomposed accents keeps those marks as if they were punctuation.
#[must_use]
pub fn acronym(name: &str) -> String {
    /// Zero-width joiner and non-joiner: part of a word, never drawn on their own.
    const JOINERS: [char; 2] = ['\u{200C}', '\u{200D}'];

    let chars: Vec<char> = name.chars().collect();
    let mut acronym = String::new();
    let mut taken = 0;
    let mut in_word = false;
    let mut index = 0;
    while index < chars.len() && taken < ACRONYM_MAX_CHARS {
        let c = chars[index];
        let possessive = matches!(c, '\'' | '’')
            && chars.get(index + 1) == Some(&'s')
            && chars
                .get(index + 2)
                .is_some_and(|next| next.is_whitespace());
        if possessive {
            index += 2;
            continue;
        }
        index += 1;
        if c.is_alphanumeric() || c == '_' {
            if !in_word {
                acronym.push(c);
                taken += 1;
            }
            in_word = true;
        } else if c.is_whitespace() {
            in_word = false;
        } else if !(in_word && JOINERS.contains(&c)) {
            acronym.push(c);
            taken += 1;
            in_word = false;
        }
    }
    if acronym.is_empty() {
        ACRONYM_FALLBACK.to_owned()
    } else {
        acronym
    }
}
