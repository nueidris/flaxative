//! The profile popout's view model ([`popout`]): what the web app's `UserProfilePopout`
//! shows (`fork:fluxer_app/src/features/user/components/popouts/UserProfilePopout.tsx`), from
//! the cached profile and the store.
//!
//! - Per-guild overrides: bio, pronouns, banner and accent colour of the member profile win
//!   over the user's; the member's `BANNER_UNSET` flag removes the banner
//!   (`user/models/Profile.ts:104-120`); `AVATAR_UNSET` shows the default avatar
//!   (`user/utils/AvatarUtils.ts:427-453`).
//! - The accent colour (card border and banner fill): the profile's `accent_color`, else the
//!   user's `avatar_color`, else the default avatar's colour for a user without an avatar,
//!   else `#4641D9` (`theme/utils/AccentColorUtils.ts:17-37`). `banner_color` is not used.
//! - The name is the member's nickname, else the display name, else the username; the tag is
//!   `username#discriminator` unless the instance has unique usernames and the discriminator
//!   is zeros (`user/utils/UserTagUtils.ts:13-23`).
//! - Dates are `Mar 4, 2024` (`getFormattedShortDate`).
//!
//! Daily use 23 (spec §3.10) adds the popout's badges, voice activity, local time and
//! connections, and the full profile modal's model ([`profile_modal`]):
//!
//! - Badges (`UserProfileBadges.tsx`, `ProfileUtils.ts:56-64`): the image is
//!   `{static_cdn}/badges/{asset}.webp`, else `{asset_url}?size=96`, else the caption is drawn;
//!   the label is the tooltip; `href` makes it a link.
//! - Local time (`UserProfileShared.tsx:213-262`): `timezone_offset` minutes east of UTC,
//!   written by `time::format::time` with the account's time settings (Auto is 12 h, spec
//!   §15 D5), and "Same time as you" / "{duration} ahead of you"
//!   / "{duration} behind you" against the system's offset.
//! - Tabs (`ProfileBody.tsx:106-125`): "Overview", "Mutual friends ({count})" except for bots,
//!   and "Mutual communities ({count})", "Mutual groups ({count})" or "Mutual places
//!   ({count})" by what is shared (`MutualItemsDescriptors.ts`); the mutual guilds are those of
//!   the profile the client knows, the groups the group DMs with the user
//!   (`MutualItemsUtils.ts`).
//! - Overview (`ProfileContent.tsx:35-69`): voice activity, local time, member since, roles,
//!   connections, and the note ("Note", "Click to add a note").

use fluxer_proto::{
    ChannelType, GuildMember, Permissions, ProfileBadge, Snowflake, Timestamp, UserPartial,
    UserProfileResponse, UserStatus,
};
use time::OffsetDateTime;
use url::Url;

use crate::App;
use crate::event::{ProfileTab, UserAction};
use crate::media_urls::{
    self, AVATAR_SIZE_DEFAULT, Avatar, MediaImage, PROFILE_BANNER_SIZE_POPOUT,
    default_avatar_index, default_avatar_primary_color,
};
use crate::presence::CustomStatusView;
use crate::profiles::{ProfileAnchor, ProfileEntry, ProfileKey};
use crate::selectors::members::{display_name, status_of};
use crate::session::Auth;

/// `DEFAULT_ACCENT_COLOR` (`packages/constants/src/AppConstants.ts:8`).
pub const DEFAULT_ACCENT_COLOR: u32 = 0x0046_41d9;
/// `GuildMemberProfileFlags.AVATAR_UNSET` / `BANNER_UNSET` (`GuildConstants.ts:69-71`).
/// Re-exported from `fluxer-proto` (Community profiles plan, Decision 8).
pub use fluxer_proto::{MEMBER_AVATAR_UNSET as AVATAR_UNSET, MEMBER_BANNER_UNSET as BANNER_UNSET};
/// `UserProfileDataWarning.tsx:10`.
pub const LOAD_FAILED_WARNING: &str = "Unable to load profile banner, badges, and bio.";
/// `LimitedProfileNotice.tsx:10`.
pub const LIMITED_NOTICE: &str = "This user has limited their profile. Some details are hidden from people who aren't their friends.";
/// `RuntimeConfig.productName`.
pub const PRODUCT_NAME: &str = "Fluxer";
/// `UserProfileShared.tsx:52-66`.
pub const LOCAL_TIME_TITLE: &str = "Local time";
pub const SAME_TIME_AS_YOU: &str = "Same time as you";
/// `UserNoteEditor.tsx`.
pub const NOTE_TITLE: &str = "Note";
pub const NOTE_PLACEHOLDER: &str = "Click to add a note";
/// `ProfileBody.tsx`, `MutualItemsDescriptors.ts`.
pub const NO_MUTUAL_FRIENDS: &str = "No mutual friends found.";
pub const NO_MUTUAL_COMMUNITIES: &str = "No mutual communities found.";

/// What the popout shows while it is open.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfilePopout {
    pub user_id: Snowflake,
    /// The guild it was opened in; `None` in DMs.
    pub guild_id: Option<Snowflake>,
    pub anchor: ProfileAnchor,
    pub load: ProfileLoad,
    /// The signed-in user's own profile.
    pub is_self: bool,
    /// `0xRRGGBB`: the card's border and the banner's colour.
    pub accent: u32,
    /// The banner image, the member's for the guild first.
    pub banner: Option<MediaImage>,
    /// The 80 px avatar, at the 160 px the web app asks for.
    pub avatar: Avatar,
    pub status: UserStatus,
    /// The custom status under the name (Daily use 14).
    pub custom_status: Option<CustomStatusView>,
    /// The badges, in the server's order (Daily use 23).
    pub badges: Vec<ProfileBadgeView>,
    /// The voice channels they are in (Daily use 23).
    pub voice_activity: Vec<VoiceActivity>,
    /// Their local time, when their profile has a time zone (Daily use 23).
    pub local_time: Option<LocalTime>,
    /// Their connected accounts, in their order (Daily use 23).
    pub connections: Vec<ProfileConnection>,
    pub display_name: String,
    /// `username` or `username#0001`.
    pub tag: String,
    /// The "BOT" tag.
    pub bot: bool,
    pub pronouns: Option<String>,
    /// Markdown.
    pub bio: Option<String>,
    /// Above the name: the load failure or the limited-profile notice.
    pub notices: Vec<&'static str>,
    pub member_since: MemberSince,
    /// The member's roles, highest first; empty outside a guild.
    pub roles: Vec<ProfileRole>,
    /// The signed-in user may manage the guild's roles (`MANAGE_ROLES`) and the user is a
    /// member: the roles section shows even without roles, with [`NO_ROLES`]
    /// (`UserProfileShared.tsx:430-456`, #217).
    pub can_manage_roles: bool,
    /// The signed-in member can select from configured sections in this guild.
    pub can_self_assign_roles: bool,
    /// The footer's button, if any.
    pub action: Option<ProfileAction>,
}

/// A badge of the profile.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileBadgeView {
    pub key: String,
    /// The tooltip.
    pub label: String,
    /// The image; `None` draws [`caption`](Self::caption) instead.
    pub image: Option<String>,
    pub caption: Option<String>,
    /// Width over height, when the image is not square.
    pub aspect_ratio: Option<f64>,
    /// The page a click opens (through the external-link rules).
    pub href: Option<String>,
}

/// A voice channel the user is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceActivity {
    /// `None` for a DM or group call.
    pub guild_id: Option<Snowflake>,
    pub channel_id: Snowflake,
    /// The channel's name (the DM's name for a call).
    pub channel_name: String,
    pub guild_name: Option<String>,
}

/// "Local time" of a profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalTime {
    /// `2:30 PM` or `14:30`.
    pub text: String,
    /// "Same time as you", "{duration} ahead of you" or "{duration} behind you".
    pub relative: String,
}

/// A connected account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileConnection {
    pub id: String,
    /// `bsky`, `domain`, or what the server sent.
    pub kind: String,
    /// The handle or domain.
    pub name: String,
    pub verified: bool,
    /// The page it opens: `https://bsky.app/profile/{name}` or `https://{name}`
    /// (`getConnectionUrl`, `UserProfileShared.tsx:398-400`).
    pub url: String,
}

/// How far the profile has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileLoad {
    /// Nothing cached yet: the skeleton.
    Loading,
    /// The profile (possibly from the cache while a newer one is on its way).
    Loaded,
    /// It could not be fetched: the user object alone, with [`LOAD_FAILED_WARNING`].
    Failed,
}

/// "Member since".
#[derive(Clone, Debug, PartialEq)]
pub enum MemberSince {
    /// `{product} member since` and the account's creation date.
    Account { date: String },
    /// In a guild: the account's creation date (Fluxer's icon) and the day the member joined
    /// (the guild's icon).
    Guild {
        created: String,
        joined: String,
        guild_id: Snowflake,
        guild_name: String,
        guild_icon: Option<Box<MediaImage>>,
    },
}

/// A role pill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileRole {
    pub id: Snowflake,
    pub name: String,
    /// `0xRRGGBB`; 0 is "no colour" (the dot is drawn in `rgb(219,222,225)`).
    pub color: u32,
    /// The pill's dot is a "Remove role {name}" button: the viewer has MANAGE_ROLES and is
    /// above the role (`RoleList`'s `canManage && canManageRole`, #217).
    pub removable: bool,
}

/// The tooltip of a pill's remove button (`REMOVE_ROLE_DESCRIPTOR`).
#[must_use]
pub fn remove_role_label(name: &str) -> String {
    format!("Remove role {name}")
}

/// The tooltip of the roles section's add button (`ADD_ROLE_DESCRIPTOR`).
pub const ADD_ROLE: &str = "Add role";

/// The footer button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileAction {
    /// Someone else: "Message" opens the DM.
    Message,
    /// One's own profile: "Edit profile" opens Settings → Profile, the profile form
    /// (`profile_edit`).
    EditProfile,
}

/// The popout that is open, as it is to be drawn; `None` while it is closed or the user is
/// unknown to the client.
#[must_use]
pub fn popout(app: &App) -> Option<ProfilePopout> {
    let open = app.profiles.open?;
    Some(model(app, open.key, open.anchor))
}

/// Whether the open full profile has a per-community profile to switch from
/// (`hasGuildProfile`: a guild and its `guild_member_profile`, #629).
#[must_use]
pub fn has_guild_profile(app: &App) -> bool {
    let Some(modal) = app.profiles.modal else {
        return false;
    };
    modal.guild_id.is_some()
        && matches!(
            app.profiles.entry(ProfileKey {
                user_id: modal.user_id,
                guild_id: modal.guild_id,
            }),
            Some(ProfileEntry::Loaded(profile)) if profile.guild_member_profile.is_some()
        )
}

/// The roles section of a member without roles, for whoever may manage roles
/// (`UserProfileShared.tsx:453-455`).
pub const NO_ROLES: &str = "This user has no roles in this community.";

/// The popout for `key`, opened at `anchor`.
#[must_use]
pub fn model(app: &App, key: ProfileKey, anchor: ProfileAnchor) -> ProfilePopout {
    model_as(app, key, anchor, false)
}

/// [`model`]; with `global`, the profile fetched for `key` as its global profile: without
/// the community's member, its per-community profile and its roles
/// (`profile.withUpdates({guild_member_profile: null}).withGuildId(null)`, the full
/// profile's "View global profile", #629).
fn model_as(app: &App, key: ProfileKey, anchor: ProfileAnchor, global: bool) -> ProfilePopout {
    let ProfileKey { user_id, guild_id } = key;
    let entry = app.profiles.entry(key);
    let (profile, load) = match entry {
        Some(ProfileEntry::Loaded(profile)) => (Some(profile.as_ref()), ProfileLoad::Loaded),
        Some(ProfileEntry::Failed) => (None, ProfileLoad::Failed),
        Some(ProfileEntry::Loading) | None => (None, ProfileLoad::Loading),
    };
    let global_profile = global.then(|| {
        profile.map(|profile| UserProfileResponse {
            guild_member_profile: None,
            guild_member: None,
            ..profile.clone()
        })
    });
    let (profile, guild_id) = match &global_profile {
        Some(stripped) => (stripped.as_ref(), None),
        None => (profile, guild_id),
    };
    let user = app
        .users
        .get(user_id)
        .cloned()
        .or_else(|| profile.map(|profile| profile.user.clone()))
        .unwrap_or_else(|| unknown_user(user_id));
    let guild = guild_id.and_then(|guild| app.guilds.by_id.get(&guild));
    // The store's member is the freshest (`Profile.ts:95-98`), else the profile's.
    let member: Option<&GuildMember> = guild
        .and_then(|record| record.members.get(&user_id))
        .or_else(|| profile.and_then(|profile| profile.guild_member.as_ref()));
    let effective = effective_profile(profile, member);
    let is_self = app.session.user().is_some_and(|me| me.id == user_id);

    let endpoints = match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => Some(endpoints),
        _ => None,
    };
    let avatar_unset = member.is_some_and(|m| m.profile_flags.unwrap_or(0) & AVATAR_UNSET != 0);
    let avatar = match (endpoints, guild_id, member) {
        _ if avatar_unset => Avatar::Default(default_avatar_index(user_id)),
        (Some(endpoints), Some(guild), Some(member)) => media_urls::member_avatar(
            endpoints,
            guild,
            &user,
            member.avatar.as_deref(),
            AVATAR_SIZE_DEFAULT,
        ),
        (Some(endpoints), _, _) => media_urls::user_avatar(endpoints, &user, AVATAR_SIZE_DEFAULT),
        (None, _, _) => Avatar::Default(default_avatar_index(user_id)),
    };
    let banner = endpoints.and_then(|endpoints| match (&effective.banner, guild_id) {
        (Some(Banner::Member(hash)), Some(guild)) => media_urls::member_banner(
            endpoints,
            guild,
            user_id,
            Some(hash),
            PROFILE_BANNER_SIZE_POPOUT,
        ),
        (Some(Banner::User(hash) | Banner::Member(hash)), _) => {
            media_urls::user_banner(endpoints, user_id, Some(hash), PROFILE_BANNER_SIZE_POPOUT)
        }
        (None, _) => None,
    });

    let nick = member.and_then(|member| member.nick.as_deref());
    let display_name = [
        nick,
        user.global_name.as_deref(),
        Some(user.username.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|name| !name.is_empty())
    .unwrap_or(crate::selectors::members::UNKNOWN_USER_NAME)
    .to_owned();

    let mut notices = Vec::new();
    if load == ProfileLoad::Failed {
        notices.push(LOAD_FAILED_WARNING);
    }
    if profile.is_some_and(|profile| profile.profile_limited) {
        notices.push(LIMITED_NOTICE);
    }

    let created = short_date(app.local(user_id.timestamp()));
    let member_since = match (guild_id, guild, member) {
        (Some(guild_id), Some(record), Some(member)) => MemberSince::Guild {
            created,
            joined: short_date(app.local(member.joined_at)),
            guild_id,
            guild_name: record.guild.name.clone(),
            guild_icon: endpoints
                .and_then(|endpoints| {
                    media_urls::guild_icon(endpoints, guild_id, record.guild.icon.as_deref())
                })
                .map(Box::new),
        },
        _ => MemberSince::Account { date: created },
    };

    let can_manage_roles = match (guild_id, member, app.session.user()) {
        (Some(guild_id), Some(_), Some(me)) => app
            .guilds
            .guild_permissions(me.id, guild_id)
            .contains(Permissions::MANAGE_ROLES),
        _ => false,
    };
    let can_self_assign_roles = match (guild_id, member, app.session.user()) {
        (Some(guild_id), Some(_), Some(me)) if is_self => app
            .guilds
            .by_id
            .get(&guild_id)
            .is_some_and(|record| {
                record.guild.has_feature(
                    fluxer_proto::models::guild_features::SELF_ASSIGNABLE_ROLES_ENABLED,
                )
                    && !record.guild.self_assignable_role_sections.is_empty()
            }) && me.id == user_id,
        _ => false,
    };
    let mut roles: Vec<(i32, ProfileRole)> = match (guild, member) {
        (Some(record), Some(member)) => member
            .roles
            .iter()
            .filter(|role| Some(**role) != guild_id)
            .filter_map(|role| record.roles.get(role))
            .map(|role| {
                (
                    role.position,
                    ProfileRole {
                        id: role.id,
                        name: role.name.clone(),
                        color: role.color,
                        removable: can_manage_roles
                            && guild_id.is_some_and(|guild_id| {
                                crate::admin::perms::can_manage_role(app, guild_id, role)
                            }),
                    },
                )
            })
            .collect(),
        _ => Vec::new(),
    };
    // `GuildMember.ts:91-104`: by position, highest first.
    roles.sort_by(|(a, ra), (b, rb)| b.cmp(a).then(ra.id.cmp(&rb.id)));

    ProfilePopout {
        user_id,
        guild_id,
        anchor,
        load,
        is_self,
        accent: accent_color(&user, effective.accent_color),
        banner,
        avatar,
        status: status_of(app, user_id),
        custom_status: crate::presence::custom_status(app, user_id),
        badges: profile
            .map(|profile| {
                badges(
                    endpoints.map(|e| e.static_cdn.as_str()),
                    &profile.profile_badges,
                )
            })
            .unwrap_or_default(),
        voice_activity: voice_activity(app, user_id),
        local_time: profile
            .and_then(|profile| profile.timezone_offset)
            .map(|offset| local_time(app, offset)),
        connections: profile.map(connections).unwrap_or_default(),
        display_name,
        tag: user_tag(&user, app.session.unique_usernames),
        bot: user.bot,
        pronouns: effective.pronouns.filter(|text| !text.trim().is_empty()),
        bio: effective.bio.filter(|text| !text.trim().is_empty()),
        notices,
        member_since,
        roles: roles.into_iter().map(|(_, role)| role).collect(),
        can_manage_roles,
        can_self_assign_roles,
        action: Some(if is_self {
            ProfileAction::EditProfile
        } else {
            ProfileAction::Message
        }),
    }
}

/// "View full profile" (and a click on the popout's avatar or name): the modal on the
/// overview, seen from the same guild.
#[must_use]
pub fn view_full_profile(popout: &ProfilePopout) -> UserAction {
    UserAction::OpenProfileModal {
        user_id: popout.user_id,
        guild_id: popout.guild_id,
        tab: ProfileTab::Overview,
    }
}

/// The full profile modal (spec §3.10).
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileModalModel {
    pub user_id: Snowflake,
    pub guild_id: Option<Snowflake>,
    /// The banner, avatar (drawn at 120 px), names, badges, custom status and bio: the
    /// popout's model.
    pub header: ProfilePopout,
    /// The tab shown; the overview when the one asked for is not offered.
    pub tab: ProfileTab,
    pub tabs: Vec<ProfileTabItem>,
    pub overview: ProfileOverview,
    pub mutual_friends: Vec<MutualFriend>,
    /// Groups first, then communities (`ProfileBody.tsx`).
    pub mutual_places: Vec<MutualPlace>,
    /// What an empty "Mutual friends" tab says.
    pub empty_friends: &'static str,
    /// What an empty mutual places tab says.
    pub empty_places: &'static str,
}

/// A tab of the modal and its label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileTabItem {
    pub tab: ProfileTab,
    pub label: String,
}

/// The "Overview" tab, in the original's order.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileOverview {
    pub voice_activity: Vec<VoiceActivity>,
    pub local_time: Option<LocalTime>,
    pub member_since: MemberSince,
    pub roles: Vec<ProfileRole>,
    /// As the popout's [`ProfilePopout::can_manage_roles`]: the section shows without roles,
    /// with the add button (`ProfileContent.tsx:25,51-57`).
    pub can_manage_roles: bool,
    /// The signed-in member may pick roles from configured sections.
    pub can_self_assign_roles: bool,
    /// Drawn as cards.
    pub connections: Vec<ProfileConnection>,
    /// The note, empty when there is none.
    pub note: String,
    pub note_title: &'static str,
    pub note_placeholder: &'static str,
}

/// A mutual friend.
#[derive(Clone, Debug, PartialEq)]
pub struct MutualFriend {
    pub user_id: Snowflake,
    pub name: String,
    pub tag: String,
    pub avatar: Avatar,
}

/// A community or group the viewer shares with the user.
#[derive(Clone, Debug, PartialEq)]
pub enum MutualPlace {
    Group {
        channel_id: Snowflake,
        name: String,
    },
    Guild {
        guild_id: Snowflake,
        name: String,
        /// Their nickname there.
        nick: Option<String>,
        icon: Option<MediaImage>,
    },
}

/// The modal that is open, as it is to be drawn; `None` while it is closed.
#[must_use]
pub fn profile_modal(app: &App) -> Option<ProfileModalModel> {
    let modal = app.profiles.modal?;
    let key = ProfileKey {
        user_id: modal.user_id,
        guild_id: modal.guild_id,
    };
    let global = modal.global && has_guild_profile(app);
    let header = model_as(app, key, ProfileAnchor::default(), global);
    let profile = match app.profiles.entry(key) {
        Some(ProfileEntry::Loaded(profile)) => Some(profile.as_ref()),
        _ => None,
    };
    let endpoints = match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => Some(endpoints),
        _ => None,
    };

    let mutual_friends: Vec<MutualFriend> = profile
        .and_then(|profile| profile.mutual_friends.as_ref())
        .map(|friends| {
            friends
                .iter()
                .map(|friend| MutualFriend {
                    user_id: friend.id,
                    name: display_name(app, friend.id, None),
                    tag: user_tag(friend, app.session.unique_usernames),
                    avatar: endpoints.map_or_else(
                        || Avatar::Default(default_avatar_index(friend.id)),
                        |endpoints| media_urls::user_avatar(endpoints, friend, AVATAR_SIZE_DEFAULT),
                    ),
                })
                .collect()
        })
        .unwrap_or_default();

    let groups: Vec<MutualPlace> = {
        let mut channels: Vec<_> = app
            .channels
            .by_id
            .values()
            .filter(|channel| channel.r#type == ChannelType::GroupDm)
            .filter(|channel| channel.recipients.iter().any(|r| r.id == modal.user_id))
            .collect();
        channels.sort_by_key(|channel| {
            std::cmp::Reverse(channel.last_message_id.unwrap_or(channel.id))
        });
        channels
            .into_iter()
            .map(|channel| MutualPlace::Group {
                channel_id: channel.id,
                name: crate::selectors::sidebar::dm_name(app, channel),
            })
            .collect()
    };
    // Mutual guilds the client does not have are left out (`getMutualCommunityDisplayItems`).
    let guilds: Vec<MutualPlace> = profile
        .and_then(|profile| profile.mutual_guilds.as_ref())
        .map(|mutual| {
            mutual
                .iter()
                .filter_map(|entry| {
                    let record = app.guilds.by_id.get(&entry.id)?;
                    Some(MutualPlace::Guild {
                        guild_id: entry.id,
                        name: record.guild.name.clone(),
                        nick: entry.nick.clone().filter(|nick| !nick.is_empty()),
                        icon: endpoints.and_then(|endpoints| {
                            media_urls::guild_icon(
                                endpoints,
                                entry.id,
                                record.guild.icon.as_deref(),
                            )
                        }),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let mut tabs = vec![ProfileTabItem {
        tab: ProfileTab::Overview,
        label: "Overview".to_owned(),
    }];
    if !header.bot {
        tabs.push(ProfileTabItem {
            tab: ProfileTab::MutualFriends,
            label: format!("Mutual friends ({})", mutual_friends.len()),
        });
    }
    tabs.push(ProfileTabItem {
        tab: ProfileTab::MutualPlaces,
        label: mutual_places_label(guilds.len(), groups.len()),
    });
    let tab = if tabs.iter().any(|item| item.tab == modal.tab) {
        modal.tab
    } else {
        ProfileTab::Overview
    };

    let overview = ProfileOverview {
        voice_activity: header.voice_activity.clone(),
        local_time: header.local_time.clone(),
        member_since: header.member_since.clone(),
        roles: header.roles.clone(),
        can_manage_roles: header.can_manage_roles,
        can_self_assign_roles: header.can_self_assign_roles,
        connections: header.connections.clone(),
        note: app
            .profiles
            .notes
            .get(&modal.user_id)
            .cloned()
            .unwrap_or_default(),
        note_title: NOTE_TITLE,
        note_placeholder: NOTE_PLACEHOLDER,
    };

    Some(ProfileModalModel {
        user_id: modal.user_id,
        guild_id: modal.guild_id,
        header,
        tab,
        tabs,
        overview,
        mutual_friends,
        mutual_places: groups.into_iter().chain(guilds).collect(),
        empty_friends: NO_MUTUAL_FRIENDS,
        empty_places: NO_MUTUAL_COMMUNITIES,
    })
}

/// `getMutualItemsDescriptor(.., includeCount: true)`.
fn mutual_places_label(communities: usize, groups: usize) -> String {
    let kind = match (communities > 0, groups > 0) {
        (true, true) => "places",
        (false, true) => "groups",
        _ => "communities",
    };
    format!("Mutual {kind} ({})", communities + groups)
}

/// The badges as drawn (`profileBadgeImageUrl`).
pub(crate) fn badges(static_cdn: Option<&str>, badges: &[ProfileBadge]) -> Vec<ProfileBadgeView> {
    badges
        .iter()
        .map(|badge| {
            let image = match (&badge.asset, &badge.asset_url, static_cdn) {
                (Some(asset), _, Some(cdn)) => {
                    Some(format!("{}/badges/{asset}.webp", cdn.trim_end_matches('/')))
                }
                (Some(_), _, None) => None,
                (None, Some(url), _) if !url.is_empty() => Some(format!("{url}?size=96")),
                (None, _, _) => None,
            };
            ProfileBadgeView {
                key: badge.key.clone(),
                label: badge.label.clone(),
                image,
                caption: badge.caption.clone(),
                aspect_ratio: badge
                    .aspect_ratio
                    .filter(|ratio| ratio.is_finite() && *ratio > 0.0),
                href: badge.href.clone().filter(|href| !href.is_empty()),
            }
        })
        .collect()
}

/// The badge images of every cached profile, a hovered one's included, so they load before
/// the profile opens (`warmProfileBadgeImages`, `UserProfileCommands.tsx:69`).
#[must_use]
pub fn cached_badge_images(app: &App) -> Vec<Url> {
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        return Vec::new();
    };
    app.profiles
        .loaded()
        .flat_map(|profile| badges(Some(&endpoints.static_cdn), &profile.profile_badges))
        .filter_map(|badge| badge.image)
        .filter_map(|url| Url::parse(&url).ok())
        .collect()
}

/// The voice channels `user_id` is in, as the voice states tell.
fn voice_activity(app: &App, user_id: Snowflake) -> Vec<VoiceActivity> {
    let mut seen = Vec::new();
    for state in app.voice.states.of_user(user_id) {
        let Some(channel_id) = state.channel_id else {
            continue;
        };
        if seen
            .iter()
            .any(|known: &VoiceActivity| known.channel_id == channel_id)
        {
            continue;
        }
        let channel = app.channels.by_id.get(&channel_id);
        let guild_id = state.guild_id.or_else(|| channel.and_then(|c| c.guild_id));
        let channel_name = match channel {
            Some(channel) if channel.guild_id.is_none() => {
                crate::selectors::sidebar::dm_name(app, channel)
            }
            Some(channel) => channel.name.clone().unwrap_or_default(),
            None => String::new(),
        };
        seen.push(VoiceActivity {
            guild_id,
            channel_id,
            channel_name,
            guild_name: guild_id
                .and_then(|guild| app.guilds.by_id.get(&guild))
                .map(|record| record.guild.name.clone()),
        });
    }
    seen
}

/// The connected accounts, in their sort order.
fn connections(profile: &UserProfileResponse) -> Vec<ProfileConnection> {
    let mut accounts: Vec<_> = profile.connected_accounts.iter().flatten().collect();
    accounts.sort_by_key(|account| account.sort_order);
    accounts
        .into_iter()
        .map(|account| ProfileConnection {
            id: account.id.clone(),
            kind: account.r#type.clone(),
            name: account.name.clone(),
            verified: account.verified,
            url: if account.r#type == "bsky" {
                format!("https://bsky.app/profile/{}", account.name)
            } else {
                format!("https://{}", account.name)
            },
        })
        .collect()
}

/// The local time of a profile `offset_minutes` east of UTC, now (`UserProfileTimezoneInfo`).
#[must_use]
pub fn local_time(app: &App, offset_minutes: i32) -> LocalTime {
    let now = app.notif_settings.now();
    let viewer = app.utc_offset();
    let viewer_minutes = viewer.whole_minutes();
    let difference = i64::from(offset_minutes) - i64::from(viewer_minutes);
    let relative = match difference.cmp(&0) {
        std::cmp::Ordering::Equal => SAME_TIME_AS_YOU.to_owned(),
        std::cmp::Ordering::Greater => format!("{} ahead of you", offset_duration(difference)),
        std::cmp::Ordering::Less => format!("{} behind you", offset_duration(difference)),
    };
    LocalTime {
        // `now + offset` is already the profile's wall clock, so it is written as UTC.
        text: crate::time::format::time(
            at_offset(now, offset_minutes),
            time::UtcOffset::UTC,
            super::settings_pages::time_settings(app),
        ),
        relative,
    }
}

/// `now + offset` read as UTC (`getDateAtOffset`); an offset out of range reads as UTC.
fn at_offset(now: Timestamp, offset_minutes: i32) -> OffsetDateTime {
    let utc = now.as_offset_date_time();
    utc.checked_add(time::Duration::minutes(i64::from(offset_minutes)))
        .unwrap_or(utc)
}

/// `formatOffsetDifferenceDuration`: "2 hours", "5 hours 30 minutes", "45 minutes".
fn offset_duration(minutes: i64) -> String {
    let minutes = minutes.unsigned_abs();
    let (hours, rest) = (minutes / 60, minutes % 60);
    let plural = |count: u64, unit: &str| {
        if count == 1 {
            format!("{count} {unit}")
        } else {
            format!("{count} {unit}s")
        }
    };
    match (hours, rest) {
        (0, rest) => plural(rest, "minute"),
        (hours, 0) => plural(hours, "hour"),
        (hours, rest) => format!("{} {}", plural(hours, "hour"), plural(rest, "minute")),
    }
}

/// Which banner the profile has.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Banner {
    User(String),
    Member(String),
}

/// `getEffectiveProfile` (`Profile.ts:104-120`).
struct Effective {
    bio: Option<String>,
    pronouns: Option<String>,
    banner: Option<Banner>,
    accent_color: Option<u32>,
}

fn effective_profile(
    profile: Option<&UserProfileResponse>,
    member: Option<&GuildMember>,
) -> Effective {
    let Some(profile) = profile else {
        return Effective {
            bio: None,
            pronouns: None,
            banner: None,
            accent_color: None,
        };
    };
    let user = &profile.user_profile;
    let user_banner = user.banner.clone().map(Banner::User);
    let Some(guild) = &profile.guild_member_profile else {
        return Effective {
            bio: user.bio.clone(),
            pronouns: user.pronouns.clone(),
            banner: user_banner,
            accent_color: user.accent_color,
        };
    };
    let banner_unset = member.is_some_and(|m| m.profile_flags.unwrap_or(0) & BANNER_UNSET != 0);
    Effective {
        bio: guild.bio.clone().or_else(|| user.bio.clone()),
        pronouns: guild.pronouns.clone().or_else(|| user.pronouns.clone()),
        banner: if banner_unset {
            None
        } else {
            guild.banner.clone().map(Banner::Member).or(user_banner)
        },
        accent_color: guild.accent_color.or(user.accent_color),
    }
}

/// `getUserAccentColor` without the system user's branding.
#[must_use]
pub fn accent_color(user: &UserPartial, profile_accent: Option<u32>) -> u32 {
    profile_accent
        .or(user.avatar_color)
        .or_else(|| {
            user.avatar
                .is_none()
                .then(|| default_avatar_primary_color(user.id))
        })
        .unwrap_or(DEFAULT_ACCENT_COLOR)
}

/// `getPlaceholderAvatarColor(user, DEFAULT_ACCENT_COLOR)` (`GetPlaceholderAvatarColor.ts`):
/// the colour behind a voice tile's avatar before it is dimmed (#212). The user's
/// `avatar_color`, else the default avatar's colour for a user without an avatar, else
/// [`DEFAULT_ACCENT_COLOR`] (the profile's accent colour is not on the user object here,
/// as the web app's user record seldom has it); an unknown user takes the default too.
#[must_use]
pub fn placeholder_avatar_color(user: Option<&UserPartial>) -> u32 {
    user.map_or(DEFAULT_ACCENT_COLOR, |user| accent_color(user, None))
}

/// `formatUserTag`.
#[must_use]
pub fn user_tag(user: &UserPartial, unique_usernames: bool) -> String {
    let zeros = !user.discriminator.is_empty() && user.discriminator.bytes().all(|b| b == b'0');
    if unique_usernames && !user.bot && zeros {
        user.username.clone()
    } else {
        format!("{}#{}", user.username, user.discriminator)
    }
}

/// `getFormattedShortDate`: `Intl {month: 'short', day: 'numeric', year: 'numeric'}` in
/// English, e.g. `Mar 4, 2024`.
#[must_use]
pub fn short_date(at: OffsetDateTime) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = MONTHS[usize::from(u8::from(at.month())) - 1];
    format!("{month} {}, {}", at.day(), at.year())
}

/// A user the client has never seen and whose profile has not arrived.
fn unknown_user(id: Snowflake) -> UserPartial {
    UserPartial {
        id,
        username: crate::selectors::members::UNKNOWN_USER_NAME.to_owned(),
        discriminator: "0000".to_owned(),
        global_name: None,
        avatar: None,
        avatar_color: None,
        bot: false,
        system: false,
        flags: 0,
        mention_flags: None,
        mention_reply_flags: None,
        tag: None,
    }
}
