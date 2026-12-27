//! What the guild rail and the channel sidebar show: the guild order, a guild's channel
//! tree, the DM list and its rows, the DM welcome sections, the friend picker, whether
//! the user may view a channel, and each row's icon and click (Text chat 38, spec §18.2).

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashSet};

use fluxer_proto::models::RelationshipType;
use fluxer_proto::models::settings::GuildFolder;
use fluxer_proto::{Channel, ChannelType, Permissions, Snowflake, UserPartial, UserStatus};

use crate::App;
use crate::admin::MoveTarget;
use crate::chat::threads::is_archived;
use crate::event::MuteTarget;
use crate::guilds::GuildRecord;
use crate::media_urls::{Avatar, MediaImage, channel_icon, default_avatar_index, user_avatar};
use crate::presence::CustomStatusView;
use crate::selectors::members::{UNKNOWN_USER_NAME, status_of};
use crate::social::FriendButton;

/// One block of the channel sidebar: a category header and the channels under it.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarSection {
    /// The category, or `None` for the channels that are in no category.
    pub category: Option<Channel>,
    /// The channels the user may view, in display order.
    pub channels: Vec<Channel>,
    /// The category is muted by its own override: its header is dimmed.
    pub category_muted: bool,
    /// The listed channels muted by their own override: their rows are dimmed.
    pub muted: BTreeSet<Snowflake>,
    /// The category header can be dragged (Server administration 18).
    pub category_draggable: bool,
    /// The listed channels that can be dragged (Server administration 18).
    pub draggable: BTreeSet<Snowflake>,
}

/// Flatten saved folders for the rail, switcher and keyboard navigation.
/// Older accounts without folders retain positions followed by join order.
#[must_use]
pub fn guild_order(app: &App) -> Vec<Snowflake> {
    guild_sections(app).into_iter().flat_map(|run| run.guild_ids).collect()
}

/// The same deduplicated order as keyboard navigation, with folder boundaries intact.
#[must_use]
pub fn guild_sections(app: &App) -> Vec<GuildFolder> {
    let guilds = &app.guilds.by_id;
    let mut seen = HashSet::new();
    let settings = app
        .user_settings
        .queue
        .settings()
        .or(app.session.user_settings.as_ref());
    if let Some(folders) = settings.and_then(fluxer_proto::UserSettings::guild_folder_runs) {
        // GuildList.ts::computeOrganizedGuildList and sortGuildArrayInPlace.
        let mut emitted = HashSet::new();
        let mut placed = Vec::new();
        for mut run in folders {
            if run.id.is_some_and(|id| emitted.contains(&id)) {
                continue;
            }
            run.guild_ids.retain(|id| {
                guilds.get(id).is_some_and(|g| !g.unavailable || !g.guild.name.is_empty())
                    && seen.insert(*id)
            });
            if !run.guild_ids.is_empty() {
                emitted.extend(run.id);
                placed.push(run);
            }
        }
        // Upstream prepends unplaced available guilds in reverse name order.
        // Lowercase ordering approximates localeCompare without a collation library.
        let mut rest: Vec<_> = guilds
            .values()
            .filter(|g| !g.unavailable && !seen.contains(&g.guild.id))
            .collect();
        rest.sort_by_cached_key(|g| (Reverse(g.guild.name.to_lowercase()), g.guild.id));
        if !rest.is_empty() {
            placed.insert(0, GuildFolder {
                guild_ids: rest.into_iter().map(|g| g.guild.id).collect(),
                ..GuildFolder::default()
            });
        }
        return placed;
    }
    let mut order: Vec<Snowflake> = settings
        .map(fluxer_proto::UserSettings::guild_positions)
        .unwrap_or_default()
        .into_iter()
        .filter(|id| guilds.contains_key(id) && seen.insert(*id))
        .collect();

    let mut rest: Vec<&GuildRecord> = guilds
        .values()
        .filter(|record| !seen.contains(&record.guild.id))
        .collect();
    rest.sort_by_key(|record| {
        let joined_at = record.guild.joined_at.map(|at| at.unix_millis());
        (joined_at.is_none(), joined_at, record.guild.id)
    });
    order.extend(rest.into_iter().map(|record| record.guild.id));
    vec![GuildFolder { guild_ids: order, ..GuildFolder::default() }]
}

/// The channel sidebar of `guild`: the channels without a category first (when there are
/// any), then one section per category.
///
/// Categories and the channels inside a section are sorted by `position`, then id; inside a
/// section text-like channels (text, announcement, forum, ...) come before voice channels.
/// Only channels the user may view ([`can_view`]) are listed. A category is listed when the
/// user may view it or when it contains a channel they may view. Threads are not sidebar
/// rows: [`sidebar_threads`] lists them under their parent. A channel whose category is
/// unknown is listed with the channels without a category. An unknown guild has an empty
/// tree.
///
/// Mutes (Daily use 13, `ChannelListContent.tsx:381-500`): each section says which of its
/// rows, and whether its category, are muted by their own override (dimmed). When the guild
/// hides muted channels ([`hides_muted_channels`]), a channel muted by its own override or
/// its category's is left out unless it is selected, connected or has a mention, and a
/// category whose channels are all left out is left out with them.
///
/// Reorder (Server administration 18): while a drop is pending
/// ([`PendingMove`](crate::admin::PendingMove)) the channels are listed where it puts them;
/// each section says which of its rows, and whether its header, the user may drag
/// ([`reorder::draggable`](crate::admin::reorder::draggable)).
///
/// [`hides_muted_channels`]: crate::notif_settings::hides_muted_channels
#[must_use]
pub fn channel_tree(app: &App, guild: Snowflake) -> Vec<SidebarSection> {
    let Some(record) = app.guilds.by_id.get(&guild) else {
        return Vec::new();
    };
    // A pending drop (Server administration 18) shows the new order before the server
    // confirms it: each channel with the parent and position it will have.
    let pending = crate::admin::reorder::pending_layout(app, guild);
    let owned: Vec<Cow<'_, Channel>> = record
        .channels
        .iter()
        .filter_map(|id| app.channels.by_id.get(id))
        .map(
            |channel| match pending.as_ref().and_then(|layout| layout.get(&channel.id)) {
                Some(&(parent, position)) => {
                    let mut moved = channel.clone();
                    moved.parent_id = parent;
                    moved.position = Some(position);
                    Cow::Owned(moved)
                }
                None => Cow::Borrowed(channel),
            },
        )
        .collect();
    let channels: Vec<&Channel> = owned.iter().map(AsRef::as_ref).collect();

    let mut categories: Vec<&Channel> = channels
        .iter()
        .copied()
        .filter(|channel| channel.r#type == ChannelType::GuildCategory)
        .collect();
    categories.sort_by_key(|category| (category.position.unwrap_or(0), category.id));

    let mut rows: Vec<&Channel> = channels
        .iter()
        .copied()
        .filter(|channel| is_sidebar_row(channel.r#type) && can_view(app, channel))
        .collect();
    rows.sort_by_key(|channel| {
        (
            channel.r#type == ChannelType::GuildVoice,
            channel.position.unwrap_or(0),
            channel.id,
        )
    });

    let section_of = |channel: &Channel| {
        channel
            .parent_id
            .filter(|parent| categories.iter().any(|category| category.id == *parent))
    };
    let directly_muted = |channel: Snowflake| {
        crate::notif_settings::muted_until(app, MuteTarget::Channel(channel)).is_some()
    };
    let hide_muted = crate::notif_settings::hides_muted_channels(app, guild);
    let selected = app.ui.selected_channel;
    let connected = app
        .voice
        .connection
        .target()
        .map(|target| target.channel_id);
    // `shouldShowChannelWhenHidingMutedChannels`: a channel muted by its own override or its
    // category's stays when it is selected, connected, or has a visible unread (for a muted
    // channel: a mention).
    let shown = |channel: &Channel, category_muted: bool| {
        !hide_muted
            || !(category_muted || directly_muted(channel.id))
            || selected == Some(channel.id)
            || connected == Some(channel.id)
            || crate::read_state::unread(app, channel.id)
            || crate::read_state::mention_count(app, channel.id) > 0
    };
    let rows_of = |parent: Option<Snowflake>| -> Vec<&Channel> {
        rows.iter()
            .copied()
            .filter(|channel| section_of(channel) == parent)
            .collect()
    };
    let section = |category: Option<&Channel>, all: &[&Channel]| {
        let category_muted = category.is_some_and(|category| directly_muted(category.id));
        let channels: Vec<Channel> = all
            .iter()
            .copied()
            .filter(|channel| shown(channel, category_muted))
            .cloned()
            .collect();
        let muted = channels
            .iter()
            .map(|channel| channel.id)
            .filter(|id| directly_muted(*id))
            .collect();
        let draggable = channels
            .iter()
            .map(|channel| channel.id)
            .filter(|id| crate::admin::reorder::draggable(app, *id))
            .collect();
        SidebarSection {
            category: category.cloned(),
            channels,
            category_muted,
            muted,
            category_draggable: category
                .is_some_and(|category| crate::admin::reorder::draggable(app, category.id)),
            draggable,
        }
    };

    let mut sections = Vec::with_capacity(categories.len() + 1);
    let uncategorised = section(None, &rows_of(None));
    if !uncategorised.channels.is_empty() {
        sections.push(uncategorised);
    }
    for category in &categories {
        let all = rows_of(Some(category.id));
        let listed = section(Some(category), &all);
        // `shouldShowCategoryWhenHidingMutedChannels`: a category whose channels are all
        // hidden is hidden too.
        let all_hidden = !all.is_empty() && listed.channels.is_empty();
        if !all_hidden && (!listed.channels.is_empty() || can_view(app, category)) {
            sections.push(listed);
        }
    }
    sections
}

/// Whether the sidebar takes a drop of `dragged` on `target` (Server administration 18;
/// [`reorder::accepts`](crate::admin::reorder::accepts)).
#[must_use]
pub fn drop_accepted(app: &App, dragged: Snowflake, target: MoveTarget) -> bool {
    crate::admin::reorder::accepts(app, dragged, target)
}

/// The threads the sidebar lists under `parent` (`ChannelThreads.getSidebarThreads`): the
/// active ones the user has joined and the one open in the side panel, oldest first. None
/// when the user may not view the parent.
#[must_use]
pub fn sidebar_threads(app: &App, parent: Snowflake) -> Vec<Channel> {
    let threads = &app.chat.threads;
    let Some(ids) = threads.by_parent.get(&parent) else {
        return Vec::new();
    };
    if !app
        .channels
        .by_id
        .get(&parent)
        .is_some_and(|parent| can_view(app, parent))
    {
        return Vec::new();
    }
    ids.iter()
        .filter_map(|id| threads.by_id.get(id))
        .filter(|thread| {
            threads.open_panel == Some(thread.id)
                || (thread.member.is_some() && !is_archived(thread))
        })
        .cloned()
        .collect()
}

/// Whether the logged-in user has `VIEW_CHANNEL` in `channel`.
///
/// DMs and group DMs are always visible. For a guild channel this is the fork's
/// `computePermissions` (`fluxer_app/src/features/permissions/utils/PermissionUtils.ts`):
/// the guild owner sees everything; otherwise the `@everyone` role's permissions and those
/// of the member's roles are combined (`ADMINISTRATOR` sees everything), then the channel's
/// overwrites apply in order: `@everyone`, the member's roles together (an allow wins over a
/// deny among them), and the member. A channel of a guild the client does not know, or one
/// seen while logged out, is not visible.
#[must_use]
pub fn can_view(app: &App, channel: &Channel) -> bool {
    match app.session.user() {
        Some(user) => app
            .guilds
            .permissions_in(user.id, channel)
            .contains(Permissions::VIEW_CHANNEL),
        None => channel.guild_id.is_none(),
    }
}

/// The DMs and group DMs, most recently active first: by `last_message_id`, newest first; a
/// conversation without messages counts from its creation (its own id). Personal notes are
/// not among them: they are the fixed first entry ([`personal_notes`]).
#[must_use]
pub fn dm_list(app: &App) -> Vec<Channel> {
    let mut dms: Vec<&Channel> = app
        .channels
        .by_id
        .values()
        .filter(|channel| channel.guild_id.is_none() && is_dm(channel.r#type))
        .collect();
    dms.sort_by_key(|channel| Reverse((channel.last_message_id.unwrap_or(channel.id), channel.id)));
    dms.into_iter().cloned().collect()
}

/// The DMs and group DMs the guild rail lists between the DM button and the communities
/// (#783; `GuildsLayout.tsx` `getUnreadDMChannels`, `GuildListDMItem.tsx`): each one with a
/// message newer than the user's read marker ([`has_unread_messages`], muted ones too: their
/// entry is dimmed), in the DM list's order ([`dm_list`]: most recently active first). A DM
/// whose other user is blocked is left out (`ReadStateEntry.hasBlockedDirectMessageRecipient`
/// makes it untracked); personal notes are never listed. An entry goes as soon as its
/// conversation is read. Its badge is the row's `mention_count` (in a DM every message of
/// someone else counts, `ReadStateMentionMachine.ts`), its unread pill the row's `unread`
/// (not for a muted one, `ChannelUnreadState.ts`).
///
/// [`has_unread_messages`]: crate::read_state::has_unread_messages
#[must_use]
pub fn rail_dms(app: &App) -> Vec<DmRowModel> {
    dm_list(app)
        .iter()
        .filter(|channel| crate::read_state::has_unread_messages(app, channel.id))
        .filter(|channel| {
            channel.r#type != ChannelType::Dm
                || !channel
                    .recipients
                    .first()
                    .is_some_and(|other| crate::notif_settings::is_blocked(app, other.id))
        })
        .filter_map(|channel| dm_row(app, channel.id))
        .collect()
}

fn is_dm(kind: ChannelType) -> bool {
    matches!(kind, ChannelType::Dm | ChannelType::GroupDm)
}

/// DMs, group DMs and personal notes.
fn is_private(kind: ChannelType) -> bool {
    is_dm(kind) || kind == ChannelType::DmPersonalNotes
}

/// Channel kinds that are rows of the guild sidebar. Categories are section headers, threads
/// hang off their parent channel, and DM kinds do not belong to a guild. Kinds this client
/// does not know are listed, so a channel added by a newer server is at least visible.
fn is_sidebar_row(kind: ChannelType) -> bool {
    !matches!(
        kind,
        ChannelType::GuildCategory
            | ChannelType::AnnouncementThread
            | ChannelType::PublicThread
            | ChannelType::PrivateThread
            | ChannelType::Dm
            | ChannelType::GroupDm
            | ChannelType::DmPersonalNotes
    )
}

/// The edge, in pixels, of the avatars of a DM list row (32 px, Text chat spec §3.7).
pub const DM_AVATAR_SIZE: u16 = 32;

/// The DM list's "Personal notes" row (`PERSONAL_NOTES_DESCRIPTOR`).
pub const PERSONAL_NOTES_NAME: &str = "Personal notes";

/// A group DM without a name or anyone to name it after (`UNNAMED_GROUP_DESCRIPTOR`).
pub const UNNAMED_GROUP_NAME: &str = "Unnamed group";

/// What a DM list row shows as its picture.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DmAvatar {
    /// The other user (a DM), or the user (personal notes).
    User(Avatar),
    /// The group's own icon.
    GroupIcon(MediaImage),
    /// A group without an icon (#207, `GroupDMAvatar.tsx`): its first three members, or the
    /// one other member and the user; empty for a group with nobody else (the default group
    /// icon).
    Cluster(Vec<Avatar>),
}

/// One row of the DM list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmRowModel {
    pub channel_id: Snowflake,
    /// `getDMDisplayName`.
    pub name: String,
    pub avatar: DmAvatar,
    /// The other user's status (a DM), or the group's: the most present of its members
    /// (online, then idle, then do not disturb); `None` when everyone is offline or for
    /// personal notes.
    pub status: Option<UserStatus>,
    /// Under the name: "{n} members" for a group (the user counted). Custom statuses and
    /// message previews are not modelled yet.
    pub subtext: Option<String>,
    pub unread: bool,
    pub mention_count: u32,
    /// The conversation is muted (its `@me` override, Daily use 13): the row is dimmed.
    pub muted: bool,
    /// The other user's custom status (a DM only; Daily use 14).
    pub custom_status: Option<CustomStatusView>,
    /// Somebody is in the conversation's call: the guild rail's voice badge on its entry
    /// ([`dm_voice_badge`](crate::selectors::dm_voice_badge), #1579).
    pub voice: Option<crate::selectors::VoiceBadge>,
    /// Someone else in the conversation is typing (`TypingIndicator.isTyping` for the
    /// recipient, or any recipient of a group, `DMListItem.tsx:130`): the status dot becomes
    /// the typing pill (#383). Never for personal notes.
    pub typing: bool,
}

/// The top of a DM's message list (`DMWelcomeSection.tsx`, `GroupDMWelcomeSection.tsx`,
/// `PersonalNotesWelcomeSection.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DmWelcome {
    /// "Your DM starts here." under the other user's 80 px avatar and name, with the
    /// friend request buttons for what the relationship is (none for bots).
    Dm {
        user_id: Snowflake,
        name: String,
        username: String,
        avatar: Avatar,
        bot: bool,
        relationship: Option<RelationshipType>,
        /// The friend request buttons for the relationship
        /// ([`welcome_buttons`](crate::social::welcome_buttons), Daily use 15).
        friend_buttons: Vec<FriendButton>,
    },
    /// "Welcome to **{name}**. Add friends to get the group going." with "Edit group" and,
    /// while there is room, "Add friends to group".
    Group {
        name: String,
        avatar: DmAvatar,
        can_add: bool,
    },
    PersonalNotes,
}

/// One friend in the "Select friends" modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendRow {
    pub user_id: Snowflake,
    /// `getNickname(user, null)`: the nickname given to the friend, else their display name.
    pub name: String,
    pub username: String,
    pub avatar: Avatar,
    pub selected: bool,
}

/// The "Select friends" modal (`FriendSelector.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendPickerModel {
    /// The friends whose name contains the query (ignoring case), by name; the members of
    /// the group being added to are left out.
    pub friends: Vec<FriendRow>,
    /// In the order they were picked.
    pub selected: Vec<Snowflake>,
    /// How many may be picked: the cap less the user for a new group, the free places of
    /// the group being added to.
    pub max: u32,
}

/// The DM list row of `channel_id`; `None` for a channel that is not a DM, a group DM or
/// personal notes.
#[must_use]
pub fn dm_row(app: &App, channel_id: Snowflake) -> Option<DmRowModel> {
    let channel = app
        .channels
        .by_id
        .get(&channel_id)
        .filter(|channel| channel.guild_id.is_none() && is_private(channel.r#type))?;
    let custom_status = match channel.r#type {
        ChannelType::Dm => channel
            .recipients
            .first()
            .and_then(|user| crate::presence::custom_status(app, user.id)),
        _ => None,
    };
    let (avatar, status, subtext) = match channel.r#type {
        ChannelType::GroupDm => {
            let members = channel.recipients.len() + 1;
            let subtext = if members == 1 {
                "1 member".to_owned()
            } else {
                format!("{members} members")
            };
            (
                group_avatar(app, channel),
                group_status(app, channel),
                Some(subtext),
            )
        }
        ChannelType::Dm => {
            let other = channel.recipients.first().map(|user| user.id);
            let avatar = other.map_or(Avatar::Default(0), |id| user_avatar_of(app, channel, id));
            (
                DmAvatar::User(avatar),
                other.map(|id| status_of(app, id)),
                None,
            )
        }
        _ => (DmAvatar::User(own_avatar(app)), None, None),
    };
    Some(DmRowModel {
        channel_id,
        name: dm_name(app, channel),
        avatar,
        status,
        subtext,
        unread: crate::read_state::unread(app, channel_id),
        mention_count: crate::read_state::mention_count(app, channel_id),
        muted: crate::notif_settings::is_muted(app, channel_id),
        custom_status,
        voice: crate::selectors::dm_voice_badge(app, channel_id),
        typing: dm_typing(app, channel),
    })
}

/// Whether a recipient of the DM or group `channel` is typing in it (#383).
fn dm_typing(app: &App, channel: &Channel) -> bool {
    if !matches!(channel.r#type, ChannelType::Dm | ChannelType::GroupDm) {
        return false;
    }
    app.typing.by_channel.get(&channel.id).is_some_and(|users| {
        channel
            .recipients
            .iter()
            .any(|recipient| users.contains_key(&recipient.id))
    })
}

/// The welcome section of `channel_id`; `None` for a channel that is not a DM, a group DM
/// or personal notes.
#[must_use]
pub fn dm_welcome(app: &App, channel_id: Snowflake) -> Option<DmWelcome> {
    let channel = app
        .channels
        .by_id
        .get(&channel_id)
        .filter(|channel| channel.guild_id.is_none() && is_private(channel.r#type))?;
    match channel.r#type {
        ChannelType::GroupDm => {
            let cap = crate::chat::dms::group_cap(&app.session);
            Some(DmWelcome::Group {
                name: dm_name(app, channel),
                avatar: group_avatar(app, channel),
                can_add: crate::chat::dms::remaining_slots(cap, Some(channel)) > 0,
            })
        }
        ChannelType::Dm => {
            let recipient = channel.recipients.first()?;
            let user = app.users.get(recipient.id).unwrap_or(recipient);
            Some(DmWelcome::Dm {
                user_id: user.id,
                name: dm_name(app, channel),
                username: user.username.clone(),
                avatar: user_avatar_of(app, channel, user.id),
                bot: user.bot,
                relationship: crate::social::relationship(app, user.id)
                    .map(|relationship| relationship.r#type),
                friend_buttons: crate::social::welcome_buttons(app, user.id, user.bot),
            })
        }
        _ => Some(DmWelcome::PersonalNotes),
    }
}

/// The "Select friends" modal for `query`, for the picker that is open
/// (`app.chat.dms.picker`; with none, a new group and nobody selected).
#[must_use]
pub fn friend_picker(app: &App, query: &str) -> FriendPickerModel {
    let picker = app.chat.dms.picker.as_ref();
    let channel = picker
        .and_then(|picker| picker.channel_id)
        .and_then(|channel_id| app.channels.by_id.get(&channel_id));
    let members: HashSet<Snowflake> = channel
        .map(|channel| channel.recipients.iter().map(|user| user.id).collect())
        .unwrap_or_default();
    let selected: Vec<Snowflake> = picker
        .map(|picker| picker.selected.clone())
        .unwrap_or_default();
    let query = query.trim().to_lowercase();
    let mut friends: Vec<FriendRow> = app
        .social
        .relationships
        .values()
        .filter(|relationship| {
            relationship.r#type == RelationshipType::Friend && !members.contains(&relationship.id)
        })
        .filter_map(|relationship| {
            let user = app
                .users
                .get(relationship.id)
                .or(relationship.user.as_ref())?;
            let name = relationship
                .nickname
                .as_deref()
                .filter(|nickname| !nickname.is_empty())
                .map_or_else(|| user_display_name(user), str::to_owned);
            Some(FriendRow {
                user_id: user.id,
                name,
                username: user.username.clone(),
                avatar: avatar_for(app, user),
                selected: selected.contains(&user.id),
            })
        })
        .filter(|row| query.is_empty() || row.name.to_lowercase().contains(&query))
        .collect();
    friends.sort_by_cached_key(|row| (row.name.to_lowercase(), row.user_id));
    let cap = crate::chat::dms::group_cap(&app.session);
    FriendPickerModel {
        friends,
        selected,
        max: crate::chat::dms::remaining_slots(cap, channel),
    }
}

/// `getDMDisplayName`: personal notes, the other user's name in a DM (their channel
/// nickname, else the nickname the user gave them, else their display name), a group's own
/// name or one made from its members (`ChannelDisplayName.computeGroupDMDisplayName`).
#[must_use]
pub fn dm_name(app: &App, channel: &Channel) -> String {
    match channel.r#type {
        ChannelType::DmPersonalNotes => PERSONAL_NOTES_NAME.to_owned(),
        ChannelType::GroupDm => {
            if let Some(name) = channel
                .name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
            {
                return name.to_owned();
            }
            group_name(app, channel)
        }
        _ => {
            let Some(recipient) = channel.recipients.first() else {
                return UNKNOWN_USER_NAME.to_owned();
            };
            let user = app.users.get(recipient.id).unwrap_or(recipient);
            if let Some(nick) = channel.nicks.get(&user.id).filter(|nick| !nick.is_empty()) {
                return nick.clone();
            }
            crate::social::relationship(app, user.id)
                .and_then(|relationship| relationship.nickname.clone())
                .filter(|nickname| !nickname.is_empty())
                .unwrap_or_else(|| user_display_name(user))
        }
    }
}

/// The name of a group without one: the other member's name, or up to four names, newest
/// account first, or "{name}'s Group" for a group with nobody else.
fn group_name(app: &App, channel: &Channel) -> String {
    let me = app.session.user().map(|user| user.id);
    let member_name = |id: Snowflake| -> Option<String> {
        if let Some(nick) = channel.nicks.get(&id).filter(|nick| !nick.is_empty()) {
            return Some(nick.clone());
        }
        let user = app
            .users
            .get(id)
            .or_else(|| channel.recipients.iter().find(|user| user.id == id))?;
        Some(user_display_name(user)).filter(|name| !name.is_empty())
    };
    let mut others: Vec<Snowflake> = channel
        .recipients
        .iter()
        .map(|user| user.id)
        .filter(|id| Some(*id) != me)
        .collect();
    match others.len() {
        0 => me.and_then(&member_name).map_or_else(
            || UNNAMED_GROUP_NAME.to_owned(),
            |name| format!("{name}'s Group"),
        ),
        1 => member_name(others[0]).unwrap_or_else(|| UNNAMED_GROUP_NAME.to_owned()),
        2..=4 => {
            // The original sorts the id strings in reverse; ids of one length sort as
            // numbers.
            others.sort_by_key(|id| Reverse(*id));
            let names: Vec<String> = others.into_iter().filter_map(member_name).collect();
            if names.is_empty() {
                UNNAMED_GROUP_NAME.to_owned()
            } else {
                names.join(", ")
            }
        }
        _ => UNNAMED_GROUP_NAME.to_owned(),
    }
}

/// A user's display name: the name they chose, else their username.
fn user_display_name(user: &UserPartial) -> String {
    user.global_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&user.username)
        .to_owned()
}

fn avatar_for(app: &App, user: &UserPartial) -> Avatar {
    match &app.session.endpoints {
        Some(endpoints) => user_avatar(endpoints, user, DM_AVATAR_SIZE),
        None => Avatar::Default(default_avatar_index(user.id)),
    }
}

/// The avatar of `user_id`, a member of `channel`.
fn user_avatar_of(app: &App, channel: &Channel, user_id: Snowflake) -> Avatar {
    let user = app
        .users
        .get(user_id)
        .or_else(|| channel.recipients.iter().find(|user| user.id == user_id));
    match user {
        Some(user) => avatar_for(app, user),
        None => Avatar::Default(default_avatar_index(user_id)),
    }
}

fn own_avatar(app: &App) -> Avatar {
    match app.session.user() {
        Some(me) => avatar_for(app, &me.partial()),
        None => Avatar::Default(0),
    }
}

fn group_avatar(app: &App, channel: &Channel) -> DmAvatar {
    let icon = app.session.endpoints.as_ref().and_then(|endpoints| {
        channel_icon(
            endpoints,
            channel.id,
            channel.icon.as_deref(),
            DM_AVATAR_SIZE,
        )
    });
    if let Some(icon) = icon {
        return DmAvatar::GroupIcon(icon);
    }
    let avatars = match channel.recipients.as_slice() {
        [] => Vec::new(),
        [only] => vec![user_avatar_of(app, channel, only.id), own_avatar(app)],
        recipients => recipients
            .iter()
            .take(3)
            .map(|user| user_avatar_of(app, channel, user.id))
            .collect(),
    };
    DmAvatar::Cluster(avatars)
}

/// `computeGroupStatus`: the most present status among the members.
fn group_status(app: &App, channel: &Channel) -> Option<UserStatus> {
    let rank = |status: &UserStatus| match status {
        UserStatus::Online => Some(0),
        UserStatus::Idle => Some(1),
        UserStatus::Dnd => Some(2),
        _ => None,
    };
    channel
        .recipients
        .iter()
        .map(|user| status_of(app, user.id))
        .filter_map(|status| rank(&status).map(|rank| (rank, status)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, status)| status)
}

/// The icon of a channel row, a header or a chip (spec §18.2 table; `getIcon`,
/// `feat/channel/utils/ChannelUtils.tsx:109-189`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChannelIcon {
    Text,
    TextLocked,
    TextMature,
    Announcement,
    AnnouncementLocked,
    AnnouncementMature,
    Voice,
    VoiceLocked,
    VoiceMature,
    /// The user may not connect (`NoConnectChannelIcon`).
    VoiceNoConnect,
    /// The call this client is in is end-to-end encrypted.
    VoiceEncrypted,
    Link,
    LinkLocked,
    LinkMature,
    Forum,
    ForumLocked,
    Media,
    Thread,
    Notes,
    Category,
}

/// What a click on a sidebar row does (`ChannelItem.tsx:415-428`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowClick {
    /// Select the channel.
    Select,
    /// Join (or move to) the voice channel.
    JoinVoice,
    /// Open the link channel's URL, through the external-link check
    /// ([`UserAction::OpenExternal`](crate::UserAction::OpenExternal)).
    OpenLink(String),
    /// Collapse or expand the category.
    ToggleCategory,
}

/// `isChannelRoleRequired`: the `@everyone` overwrite (the role whose id is the guild's)
/// denies `VIEW_CHANNEL`, or `CONNECT` for a voice channel.
fn role_required(channel: &Channel) -> bool {
    let Some(guild) = channel.guild_id else {
        return false;
    };
    let Some(overwrite) = channel
        .permission_overwrites
        .iter()
        .find(|overwrite| overwrite.id == guild)
    else {
        return false;
    };
    let needed = match channel.r#type {
        ChannelType::GuildVoice => Permissions::CONNECT,
        ChannelType::GuildText
        | ChannelType::GuildAnnouncement
        | ChannelType::GuildForum
        | ChannelType::GuildLink => Permissions::VIEW_CHANNEL,
        _ => return false,
    };
    overwrite.deny.contains(needed)
}

/// Whether the logged-in user may connect to `channel`.
fn can_connect(app: &App, channel: &Channel) -> bool {
    app.session.user().is_some_and(|user| {
        app.guilds
            .permissions_in(user.id, channel)
            .contains(Permissions::CONNECT)
    })
}

/// This client is in the call of `channel` (`isVoiceSelected`).
fn in_call(app: &App, channel: &Channel) -> bool {
    app.voice.connection.is_live()
        && app
            .voice
            .connection
            .target()
            .is_some_and(|target| target.channel_id == channel.id)
}

/// `computeChannelE2EEStatus(...) === 'encrypted'`: the guild has `VOICE_E2EE` and every
/// connection in the channel announced it can take part.
fn e2ee_encrypted(app: &App, channel: &Channel) -> bool {
    if let Some(guild) = channel.guild_id
        && !app
            .guilds
            .by_id
            .get(&guild)
            .is_some_and(|record| record.guild.features.iter().any(|f| f == "VOICE_E2EE"))
    {
        return false;
    }
    let mut states = app.voice.states.in_channel(channel.id).peekable();
    states.peek().is_some() && states.all(|state| state.e2ee_capable)
}

/// The icon of `channel`: mature first, then locked, then the plain icon; for a voice
/// channel the one the user cannot connect to, or the end-to-end encrypted call this client
/// is in, as `ChannelItem.tsx:636-641` passes them.
#[must_use]
pub fn row_icon(app: &App, channel: &Channel) -> ChannelIcon {
    let mature = channel.nsfw;
    let locked = role_required(channel);
    let pick = |mature_icon, locked_icon, plain| {
        if mature {
            mature_icon
        } else if locked {
            locked_icon
        } else {
            plain
        }
    };
    match channel.r#type {
        ChannelType::GuildText => pick(
            ChannelIcon::TextMature,
            ChannelIcon::TextLocked,
            ChannelIcon::Text,
        ),
        ChannelType::GuildAnnouncement => pick(
            ChannelIcon::AnnouncementMature,
            ChannelIcon::AnnouncementLocked,
            ChannelIcon::Announcement,
        ),
        ChannelType::GuildVoice => {
            let no_connect = !can_connect(app, channel);
            if !no_connect && in_call(app, channel) && e2ee_encrypted(app, channel) {
                ChannelIcon::VoiceEncrypted
            } else if mature {
                ChannelIcon::VoiceMature
            } else if no_connect {
                ChannelIcon::VoiceNoConnect
            } else if locked {
                ChannelIcon::VoiceLocked
            } else {
                ChannelIcon::Voice
            }
        }
        ChannelType::GuildLink => pick(
            ChannelIcon::LinkMature,
            ChannelIcon::LinkLocked,
            ChannelIcon::Link,
        ),
        ChannelType::GuildCategory => ChannelIcon::Category,
        ChannelType::DmPersonalNotes => ChannelIcon::Notes,
        ChannelType::AnnouncementThread
        | ChannelType::PublicThread
        | ChannelType::PrivateThread => ChannelIcon::Thread,
        ChannelType::GuildForum => {
            if locked {
                ChannelIcon::ForumLocked
            } else {
                ChannelIcon::Forum
            }
        }
        ChannelType::GuildMedia => ChannelIcon::Media,
        ChannelType::Dm | ChannelType::GroupDm | ChannelType::Unknown(_) => ChannelIcon::Text,
    }
}

/// What a click on `channel`'s sidebar row does (`ChannelItem.handleSelect`): a category
/// toggles, a link channel with a URL opens it, a voice channel the user may connect to and
/// is not in joins it (the original's default single-click join); everything else selects.
#[must_use]
pub fn row_click(app: &App, channel: &Channel) -> RowClick {
    match channel.r#type {
        ChannelType::GuildCategory => RowClick::ToggleCategory,
        ChannelType::GuildLink => match channel.url.as_deref().map(str::trim) {
            Some(url) if !url.is_empty() => RowClick::OpenLink(url.to_owned()),
            _ => RowClick::Select,
        },
        ChannelType::GuildVoice if can_connect(app, channel) && !in_call(app, channel) => {
            RowClick::JoinVoice
        }
        _ => RowClick::Select,
    }
}

/// The user's personal notes channel, where the instance has them
/// ([`Session::personal_notes_enabled`](crate::Session::personal_notes_enabled)): the fixed
/// first entry of the DM list.
#[must_use]
pub fn personal_notes(app: &App) -> Option<Channel> {
    app.channels
        .by_id
        .values()
        .filter(|channel| {
            channel.guild_id.is_none() && channel.r#type == ChannelType::DmPersonalNotes
        })
        .min_by_key(|channel| channel.id)
        .cloned()
}
