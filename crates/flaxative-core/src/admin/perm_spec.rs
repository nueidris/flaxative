//! The permission lists of the role editor and the overrides editor, with the original's
//! titles and descriptions, their search, and why a switch is disabled (spec §3.4, §3.7,
//! §6.2 "Permission switches").
//!
//! - The lists are `generatePermissionSpec` and `generateChannelPermissionSpecs`
//!   (`fluxer_app/src/features/permissions/utils/PermissionUtils.ts:261-494`); the labels
//!   are `fluxer_app/src/features/permissions/utils/PermissionLabelDescriptors.ts`, every
//!   string in [`LABELS`] with its line there.
//! - [`search`] is the `matchSorter(spec.permissions, query, {keys: ['title',
//!   'description']})` of `GuildRolesTab.tsx:578-590` and `ChannelPermissionsTab.tsx:413-425`
//!   (match-sorter 8.3.0, default options).
//! - [`role_switch`] and [`overwrite_switch`] are `getPermissionDisabledReason` and
//!   `wouldRemoveOwnPermission` of `GuildRolesTab.tsx:195-214, 587-610` and
//!   `ChannelPermissionsTab.tsx:126-164, 231-253`.
//! - [`mask_for_save`] is the `retiredPermissions` of both tabs' save
//!   (`GuildRolesTab.tsx:312`, `ChannelPermissionsTab.tsx:296`).
//!
//! Role hierarchy is asked of [`perms`](super::perms); nothing here compares positions.

use std::cmp::Ordering;
use std::collections::HashSet;

use fluxer_proto::models::PermissionOverwrite;
use fluxer_proto::{Channel, ChannelType, Permissions, Role, Snowflake};

use super::overwrites::TriState;
use super::perms;
use crate::app::App;
use crate::channels::Channels;
use crate::guilds::Guilds;

/// A titled group of permissions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionGroup {
    pub title: &'static str,
    pub permissions: Vec<PermissionRow>,
}

/// One permission with its title and description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionRow {
    pub permission: Permissions,
    pub title: &'static str,
    pub description: &'static str,
}

/// Which editor a label or a reason is for (`PermissionScope` of
/// `PermissionLabelDescriptors.ts`): the role editor (`Guild`) or the overrides editor
/// (`Channel`), which relabels some permissions and words its reasons differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PermissionScope {
    Guild,
    Channel,
}

/// A role editor switch: whether the role (as edited) has the permission, and why it cannot
/// be flipped, if it cannot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitchState {
    pub on: bool,
    pub disabled: Option<DisabledReason>,
}

/// Why a permission switch is disabled (`getPermissionDisabledReason`); the UI shows
/// [`DisabledReason::text`] as the switch's tooltip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DisabledReason {
    /// The overrides editor without MANAGE_CHANNELS.
    NeedManageChannels,
    /// Without MANAGE_ROLES.
    NeedManageRoles,
    /// The role is locked: at or above the user's highest role.
    RoleAtOrAboveYours,
    /// A non-owner cannot grant (or withdraw) a permission they do not have.
    CannotGrantWhatYouLack,
    /// Withdrawing it would take it from the user.
    WouldRemoveYourOwn,
}

impl DisabledReason {
    /// The original's text in the given editor (`GuildRolesTab.tsx:90-108` for the role
    /// editor, `ChannelPermissionsTab.tsx:46-64` for the overrides editor). The role
    /// editor never asks for MANAGE_CHANNELS; were it to, it gets the channel wording.
    #[must_use]
    pub fn text(self, scope: PermissionScope) -> &'static str {
        match (scope, self) {
            (PermissionScope::Guild, Self::NeedManageRoles) => {
                "You need the \"Manage roles\" permission to edit these permissions"
            }
            (PermissionScope::Guild, Self::RoleAtOrAboveYours) => {
                "You cannot edit a role at or above your highest role"
            }
            (PermissionScope::Guild, Self::CannotGrantWhatYouLack) => {
                "You cannot grant a permission you don't have"
            }
            (PermissionScope::Guild, Self::WouldRemoveYourOwn) => {
                "You cannot remove this permission because it would remove it from you"
            }
            (_, Self::NeedManageChannels) => {
                "You need the \"Manage channels\" permission to edit these permissions."
            }
            (PermissionScope::Channel, Self::NeedManageRoles) => {
                "You need the \"Manage roles\" permission to edit these permissions."
            }
            // An override is no role: the overrides editor never answers this one.
            (PermissionScope::Channel, Self::RoleAtOrAboveYours) => {
                "You cannot edit a role at or above your highest role"
            }
            (PermissionScope::Channel, Self::CannotGrantWhatYouLack) => {
                "You can't grant a permission you don't have in this channel."
            }
            (PermissionScope::Channel, Self::WouldRemoveYourOwn) => {
                "You can't remove this permission because it would remove it from you."
            }
        }
    }
}

/// The labels of one permission (`PERMISSION_TITLE_DESCRIPTORS`,
/// `PERMISSION_DESCRIPTION_DESCRIPTORS`, and the channel-scope overrides
/// `CHANNEL_PERMISSION_TITLE_OVERRIDES`, `CHANNEL_PERMISSION_DESCRIPTION_OVERRIDES`).
/// Placeholders are filled as the original fills them (`@everyone`, `@here`, `@roles`;
/// `fluxer_app/src/features/app/config/I18nDisplayConstants.ts:56-60`).
struct Label {
    permission: Permissions,
    title: &'static str,
    description: &'static str,
    channel_title: Option<&'static str>,
    channel_description: Option<&'static str>,
}

/// Every permission label, in the order of `PERMISSION_TITLE_DESCRIPTORS`; each comment
/// gives the lines of `PermissionLabelDescriptors.ts` holding the title, the description,
/// and then the channel title and description where the channel scope has its own.
const LABELS: &[Label] = &[
    // PermissionLabelDescriptors.ts:551,567
    Label {
        permission: Permissions::MANAGE_THREADS,
        title: "Manage threads",
        description: "Allows members to rename, close, lock and delete threads, and to view private threads.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:555,571
    Label {
        permission: Permissions::CREATE_PUBLIC_THREADS,
        title: "Create public threads",
        description: "Allows members to start threads that everyone in the channel can see.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:559,575
    Label {
        permission: Permissions::CREATE_PRIVATE_THREADS,
        title: "Create private threads",
        description: "Allows members to start threads that only invited members and moderators can see.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:563,579
    Label {
        permission: Permissions::SEND_MESSAGES_IN_THREADS,
        title: "Send messages in threads",
        description: "Allows members to send messages in threads.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:372,15
    Label {
        permission: Permissions::ADMINISTRATOR,
        title: "Administrator",
        description: "Grants all permissions and bypasses channel restrictions. Highly sensitive.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:376,20
    Label {
        permission: Permissions::VIEW_AUDIT_LOG,
        title: "View activity log",
        description: "Read the community's activity log of changes and moderation actions.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:380,25
    Label {
        permission: Permissions::MANAGE_GUILD,
        title: "Manage community",
        description: "Edit global settings like name, description, and icon.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:384,30,529,213
    Label {
        permission: Permissions::MANAGE_ROLES,
        title: "Manage roles",
        description: "Create, edit, or delete roles below your highest role. Also allows editing channel permission overwrites.",
        channel_title: Some("Manage permissions"),
        channel_description: Some("Edit overwrites for roles and members in this channel."),
    },
    // PermissionLabelDescriptors.ts:388,35,525,208
    Label {
        permission: Permissions::MANAGE_CHANNELS,
        title: "Manage channels",
        description: "Create, edit, or delete channels and categories.",
        channel_title: Some("Manage channel"),
        channel_description: Some("Rename and edit this channel's settings."),
    },
    // PermissionLabelDescriptors.ts:392,120
    Label {
        permission: Permissions::KICK_MEMBERS,
        title: "Kick members",
        description: "Remove members from the community. They can rejoin with a new invite.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:396,125
    Label {
        permission: Permissions::BAN_MEMBERS,
        title: "Ban members",
        description: "Ban members from the community, with the option to delete their recent messages.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:400,115,228
    Label {
        permission: Permissions::CREATE_INSTANT_INVITE,
        title: "Create invite links",
        description: "Invite new people to the community with an invite link.",
        channel_title: None,
        channel_description: Some(
            "Invite new people to the community with a link to this channel.",
        ),
    },
    // PermissionLabelDescriptors.ts:404,40
    Label {
        permission: Permissions::CHANGE_NICKNAME,
        title: "Change own nickname",
        description: "Update your own nickname.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:408,45
    Label {
        permission: Permissions::MANAGE_NICKNAMES,
        title: "Manage nicknames",
        description: "Change other members' nicknames.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:412,50
    Label {
        permission: Permissions::CREATE_EXPRESSIONS,
        title: "Create emoji & stickers",
        description: "Upload new emoji and stickers, and manage your own creations.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:416,55
    Label {
        permission: Permissions::MANAGE_EXPRESSIONS,
        title: "Manage emoji & stickers",
        description: "Edit or delete emoji and stickers created by other members.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:420,60,218
    Label {
        permission: Permissions::MANAGE_WEBHOOKS,
        title: "Manage webhooks",
        description: "Create, edit, or delete webhooks.",
        channel_title: None,
        channel_description: Some("Create, edit, or delete webhooks for this channel."),
    },
    // PermissionLabelDescriptors.ts:424,135,238
    Label {
        permission: Permissions::SEND_MESSAGES,
        title: "Send messages",
        description: "Send messages in channels.",
        channel_title: None,
        channel_description: Some("Send messages in this channel."),
    },
    // PermissionLabelDescriptors.ts:428,65
    Label {
        permission: Permissions::SEND_TTS_MESSAGES,
        title: "Send TTS messages",
        description: "Send text-to-speech messages with /tts. Members who turned text-to-speech on hear them read aloud.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:432,70,242
    Label {
        permission: Permissions::MANAGE_MESSAGES,
        title: "Manage messages",
        description: "Delete other members' messages. Pinning is controlled separately.",
        channel_title: None,
        channel_description: Some(
            "Delete other members' messages in this channel. Pinning is controlled separately.",
        ),
    },
    // PermissionLabelDescriptors.ts:436,139,247
    Label {
        permission: Permissions::PIN_MESSAGES,
        title: "Pin messages",
        description: "Pin or unpin any message.",
        channel_title: None,
        channel_description: Some("Pin or unpin any message in this channel."),
    },
    // PermissionLabelDescriptors.ts:440,144,252
    Label {
        permission: Permissions::EMBED_LINKS,
        title: "Embed links",
        description: "Show embedded previews for links sent.",
        channel_title: None,
        channel_description: Some("Show embedded previews for links sent in this channel."),
    },
    // PermissionLabelDescriptors.ts:444,149,257
    Label {
        permission: Permissions::ATTACH_FILES,
        title: "Attach files",
        description: "Upload files and media in messages.",
        channel_title: None,
        channel_description: Some("Upload files and media in this channel."),
    },
    // PermissionLabelDescriptors.ts:448,154,262
    Label {
        permission: Permissions::READ_MESSAGE_HISTORY,
        title: "Read message history",
        description: "Read messages sent before opening a channel. Without this permission, members only see messages that arrive while they have the channel open.",
        channel_title: None,
        channel_description: Some(
            "Read messages sent in this channel before opening it. Without this permission, members only see messages that arrive while they have it open.",
        ),
    },
    // PermissionLabelDescriptors.ts:10,75,267
    Label {
        permission: Permissions::MENTION_EVERYONE,
        title: "Use @everyone/@here and @roles",
        description: "Mention everyone or any role (even if the role isn't set to be mentionable).",
        channel_title: None,
        channel_description: Some(
            "Mention everyone or any role in this channel (even if the role isn't set to be mentionable).",
        ),
    },
    // PermissionLabelDescriptors.ts:452,80,272
    Label {
        permission: Permissions::USE_EXTERNAL_EMOJIS,
        title: "Use external emoji",
        description: "Use emoji from other communities.",
        channel_title: None,
        channel_description: Some("Use emoji from other communities in this channel."),
    },
    // PermissionLabelDescriptors.ts:456,159,277
    Label {
        permission: Permissions::USE_EXTERNAL_STICKERS,
        title: "Use external stickers",
        description: "Use stickers from other communities.",
        channel_title: None,
        channel_description: Some("Use stickers from other communities in this channel."),
    },
    // PermissionLabelDescriptors.ts:460,85,282
    Label {
        permission: Permissions::ADD_REACTIONS,
        title: "Add reactions",
        description: "Add new reactions to messages.",
        channel_title: None,
        channel_description: Some("Add new reactions to messages in this channel."),
    },
    // PermissionLabelDescriptors.ts:505,509,513
    Label {
        permission: Permissions::SEND_POLLS,
        title: "Create polls",
        description: "Post polls that members can vote on.",
        channel_title: None,
        channel_description: Some("Post polls in this channel."),
    },
    // PermissionLabelDescriptors.ts:517,521,527
    Label {
        permission: Permissions::SEE_VOTES_ON_ANONYMOUS_POLLS,
        title: "See votes on anonymous polls",
        description: "See who voted for each answer on anonymous polls, in channels where \"Moderators can see anonymous votes\" is on.",
        channel_title: None,
        channel_description: Some(
            "See who voted for each answer on anonymous polls in this channel, if \"Moderators can see anonymous votes\" is on.",
        ),
    },
    // PermissionLabelDescriptors.ts:464,90,287
    Label {
        permission: Permissions::BYPASS_SLOWMODE,
        title: "Bypass slowmode",
        description: "Ignore per-channel message rate limits.",
        channel_title: None,
        channel_description: Some("Ignore this channel's slowmode cooldown."),
    },
    // PermissionLabelDescriptors.ts:468,95
    Label {
        permission: Permissions::MODERATE_MEMBERS,
        title: "Time out members",
        description: "Prevent members from sending messages, reacting, and joining voice for a duration.",
        channel_title: None,
        channel_description: None,
    },
    // PermissionLabelDescriptors.ts:472,130,233
    Label {
        permission: Permissions::VIEW_CHANNEL,
        title: "View channel",
        description: "See channels by default. Channels that deny it stay hidden.",
        channel_title: None,
        channel_description: Some(
            "See this channel. Denying it for @everyone makes the channel private.",
        ),
    },
    // PermissionLabelDescriptors.ts:476,100,223
    Label {
        permission: Permissions::VIEW_CHANNEL_MEMBERS,
        title: "View channel members",
        description: "See the member list for channels in this community.",
        channel_title: None,
        channel_description: Some("See the member list for this channel."),
    },
    // PermissionLabelDescriptors.ts:480,164,293
    Label {
        permission: Permissions::CONNECT,
        title: "Connect to voice",
        description: "Join voice channels and hear others.",
        channel_title: None,
        channel_description: Some(
            "Join this voice channel and hear others. Denying it along with View channel for @everyone makes the channel private.",
        ),
    },
    // PermissionLabelDescriptors.ts:484,169,299
    Label {
        permission: Permissions::SPEAK,
        title: "Speak",
        description: "Talk in voice channels. Without this permission, members stay muted until someone with the \"Mute members\" permission unmutes them.",
        channel_title: None,
        channel_description: Some(
            "Talk in this voice channel. Without this permission, members stay muted until someone with the \"Mute members\" permission unmutes them.",
        ),
    },
    // PermissionLabelDescriptors.ts:489,174,304
    Label {
        permission: Permissions::STREAM,
        title: "Stream video",
        description: "Turn on a camera or share a screen in voice channels.",
        channel_title: None,
        channel_description: Some("Turn on a camera or share a screen in this voice channel."),
    },
    // PermissionLabelDescriptors.ts:493,105,309
    Label {
        permission: Permissions::USE_VAD,
        title: "Use voice activity",
        description: "Without this permission, push-to-talk is required.",
        channel_title: None,
        channel_description: Some(
            "Without this permission, push-to-talk is required in this channel.",
        ),
    },
    // PermissionLabelDescriptors.ts:497,179,314
    Label {
        permission: Permissions::PRIORITY_SPEAKER,
        title: "Priority speaker",
        description: "Be heard over other members while holding the push to talk (priority) keybind.",
        channel_title: None,
        channel_description: Some(
            "Be heard over other members in this channel while holding the push to talk (priority) keybind.",
        ),
    },
    // PermissionLabelDescriptors.ts:501,184,319
    Label {
        permission: Permissions::USE_SOUNDBOARD,
        title: "Use soundboard",
        description: "Play sounds from the soundboard in voice channels.",
        channel_title: None,
        channel_description: Some("Play sounds from the soundboard in this voice channel."),
    },
    // PermissionLabelDescriptors.ts:505,189,324
    Label {
        permission: Permissions::USE_EXTERNAL_SOUNDS,
        title: "Use external sounds",
        description: "Play soundboard sounds from other communities.",
        channel_title: None,
        channel_description: Some(
            "Play soundboard sounds from other communities in this voice channel.",
        ),
    },
    // PermissionLabelDescriptors.ts:509,194,329
    Label {
        permission: Permissions::MUTE_MEMBERS,
        title: "Mute members",
        description: "Mute other members in voice channels for everyone.",
        channel_title: None,
        channel_description: Some("Mute other members in this voice channel for everyone."),
    },
    // PermissionLabelDescriptors.ts:513,199,334
    Label {
        permission: Permissions::DEAFEN_MEMBERS,
        title: "Deafen members",
        description: "Deafen other members in voice channels, so they cannot hear or speak.",
        channel_title: None,
        channel_description: Some(
            "Deafen other members in this voice channel, so they cannot hear or speak.",
        ),
    },
    // PermissionLabelDescriptors.ts:517,110,338
    Label {
        permission: Permissions::MOVE_MEMBERS,
        title: "Move members",
        description: "Drag members between voice channels they can access, and disconnect them from voice.",
        channel_title: None,
        channel_description: Some(
            "Drag members out of this voice channel into channels they can access, and disconnect them from voice.",
        ),
    },
    // PermissionLabelDescriptors.ts:521,203,343
    Label {
        permission: Permissions::UPDATE_RTC_REGION,
        title: "Set voice region",
        description: "Change which voice region a voice channel uses.",
        channel_title: None,
        channel_description: Some("Change which voice region this channel uses."),
    },
];

// Group titles (`PERMISSION_CATEGORY_DESCRIPTORS`, `PermissionLabelDescriptors.ts:347-369`).
const COMMUNITY_WIDE: &str = "Community-wide";
const MESSAGES_AND_MEDIA: &str = "Messages & media";
const MODERATION: &str = "Moderation";
const CHANNEL_ACCESS: &str = "Channel access";
const AUDIO_AND_VIDEO: &str = "Audio & video";
const CHANNEL_MANAGEMENT: &str = "Channel management";

/// The thread permissions (`ThreadPermissionFlags`, `THREAD_PERMISSION_ORDER`).
const THREAD_ORDER: [Permissions; 4] = [
    Permissions::CREATE_PUBLIC_THREADS,
    Permissions::CREATE_PRIVATE_THREADS,
    Permissions::SEND_MESSAGES_IN_THREADS,
    Permissions::MANAGE_THREADS,
];

/// All four thread bits (`THREAD_PERMISSIONS`).
const THREAD_PERMISSIONS: Permissions = Permissions::CREATE_PUBLIC_THREADS
    .union(Permissions::CREATE_PRIVATE_THREADS)
    .union(Permissions::SEND_MESSAGES_IN_THREADS)
    .union(Permissions::MANAGE_THREADS);

const GUILD_GENERAL: &[Permissions] = &[
    Permissions::ADMINISTRATOR,
    Permissions::VIEW_AUDIT_LOG,
    Permissions::MANAGE_GUILD,
    Permissions::MANAGE_ROLES,
    Permissions::MANAGE_CHANNELS,
    Permissions::KICK_MEMBERS,
    Permissions::BAN_MEMBERS,
    Permissions::CREATE_INSTANT_INVITE,
    Permissions::CHANGE_NICKNAME,
    Permissions::MANAGE_NICKNAMES,
    Permissions::CREATE_EXPRESSIONS,
    Permissions::MANAGE_EXPRESSIONS,
    Permissions::MANAGE_WEBHOOKS,
];

const GUILD_TEXT: &[Permissions] = &[
    Permissions::SEND_MESSAGES,
    Permissions::SEND_TTS_MESSAGES,
    Permissions::MANAGE_MESSAGES,
    Permissions::PIN_MESSAGES,
    Permissions::EMBED_LINKS,
    Permissions::ATTACH_FILES,
    Permissions::READ_MESSAGE_HISTORY,
    Permissions::MENTION_EVERYONE,
    Permissions::USE_EXTERNAL_EMOJIS,
    Permissions::USE_EXTERNAL_STICKERS,
    Permissions::ADD_REACTIONS,
    Permissions::SEND_POLLS,
    Permissions::SEE_VOTES_ON_ANONYMOUS_POLLS,
    Permissions::BYPASS_SLOWMODE,
];

const ACCESS: &[Permissions] = &[Permissions::VIEW_CHANNEL, Permissions::VIEW_CHANNEL_MEMBERS];

const VOICE: &[Permissions] = &[
    Permissions::CONNECT,
    Permissions::SPEAK,
    Permissions::STREAM,
    Permissions::USE_VAD,
    Permissions::PRIORITY_SPEAKER,
    Permissions::USE_SOUNDBOARD,
    Permissions::USE_EXTERNAL_SOUNDS,
    Permissions::MUTE_MEMBERS,
    Permissions::DEAFEN_MEMBERS,
    Permissions::MOVE_MEMBERS,
    Permissions::UPDATE_RTC_REGION,
];

const CHANNEL_GENERAL: &[Permissions] = &[
    Permissions::CREATE_INSTANT_INVITE,
    Permissions::MANAGE_CHANNELS,
    Permissions::MANAGE_ROLES,
    Permissions::MANAGE_WEBHOOKS,
];

/// The guild text group without SEND_TTS_MESSAGES (`generateChannelTextPermissionSpec`).
const CHANNEL_TEXT: &[Permissions] = &[
    Permissions::SEND_MESSAGES,
    Permissions::MANAGE_MESSAGES,
    Permissions::PIN_MESSAGES,
    Permissions::EMBED_LINKS,
    Permissions::ATTACH_FILES,
    Permissions::READ_MESSAGE_HISTORY,
    Permissions::MENTION_EVERYONE,
    Permissions::USE_EXTERNAL_EMOJIS,
    Permissions::USE_EXTERNAL_STICKERS,
    Permissions::ADD_REACTIONS,
    Permissions::SEND_POLLS,
    Permissions::SEE_VOTES_ON_ANONYMOUS_POLLS,
    Permissions::BYPASS_SLOWMODE,
];

fn label(permission: Permissions) -> Option<&'static Label> {
    LABELS.iter().find(|label| label.permission == permission)
}

/// A permission's title in an editor (`getPermissionTitleDescriptor`); `None` for a bit the
/// original has no label for.
#[must_use]
pub fn title(permission: Permissions, scope: PermissionScope) -> Option<&'static str> {
    let label = label(permission)?;
    Some(match scope {
        PermissionScope::Channel => label.channel_title.unwrap_or(label.title),
        PermissionScope::Guild => label.title,
    })
}

/// A permission's description in an editor (`getPermissionDescriptionDescriptor`).
#[must_use]
pub fn description(permission: Permissions, scope: PermissionScope) -> Option<&'static str> {
    let label = label(permission)?;
    Some(match scope {
        PermissionScope::Channel => label.channel_description.unwrap_or(label.description),
        PermissionScope::Guild => label.description,
    })
}

fn rows(permissions: &[Permissions], scope: PermissionScope) -> Vec<PermissionRow> {
    permissions
        .iter()
        .filter_map(|permission| {
            Some(PermissionRow {
                permission: *permission,
                title: title(*permission, scope)?,
                description: description(*permission, scope)?,
            })
        })
        .collect()
}

fn group(
    title: &'static str,
    permissions: &[Permissions],
    extra: &[Permissions],
    scope: PermissionScope,
) -> PermissionGroup {
    let mut permissions = rows(permissions, scope);
    permissions.extend(rows(extra, scope));
    PermissionGroup { title, permissions }
}

/// The soundboard's bits, which only an instance with the soundboard knows (#1407).
const SOUNDBOARD_BITS: Permissions =
    Permissions::USE_SOUNDBOARD.union(Permissions::USE_EXTERNAL_SOUNDS);

/// Audio & video, without the soundboard's bits on an instance that does not have it
/// (#1407).
fn audio_group(scope: PermissionScope, soundboard: bool) -> PermissionGroup {
    let mut audio = group(AUDIO_AND_VIDEO, VOICE, &[], scope);
    if !soundboard {
        audio
            .permissions
            .retain(|row| !SOUNDBOARD_BITS.contains(row.permission));
    }
    audio
}

/// The role editor's groups for `guild_id` (`generatePermissionSpec`): Community-wide,
/// Channel access, Messages & media (with the thread bits when threads are active for the
/// guild), Moderation, Audio & video (with the soundboard's bits only on an instance that
/// has the soundboard, #1407). Empty for a guild the client does not know.
#[must_use]
pub fn guild(app: &App, guild_id: Snowflake) -> Vec<PermissionGroup> {
    if !app.guilds.by_id.contains_key(&guild_id) {
        return Vec::new();
    }
    guild_groups(
        perms::threads_active(app, guild_id),
        app.session.soundboard.is_supported(),
    )
}

/// [`guild`]'s groups once it is known whether threads are active for the guild and whether
/// the instance has the soundboard.
fn guild_groups(threads_active: bool, soundboard: bool) -> Vec<PermissionGroup> {
    let threads: &[Permissions] = if threads_active { &THREAD_ORDER } else { &[] };
    let scope = PermissionScope::Guild;
    vec![
        group(COMMUNITY_WIDE, GUILD_GENERAL, &[], scope),
        group(CHANNEL_ACCESS, ACCESS, &[], scope),
        group(MESSAGES_AND_MEDIA, GUILD_TEXT, threads, scope),
        group(MODERATION, &[Permissions::MODERATE_MEMBERS], &[], scope),
        audio_group(scope, soundboard),
    ]
}

/// Every bit the role editor lists ([`guild`]): "Clear permissions" clears these and keeps
/// the rest (the soundboard's on an instance without it, bits this client does not know).
pub(crate) fn guild_listed(threads_active: bool, soundboard: bool) -> Permissions {
    guild_groups(threads_active, soundboard)
        .iter()
        .flat_map(|group| group.permissions.iter())
        .fold(Permissions::empty(), |bits, row| bits | row.permission)
}

/// The overrides editor's groups for `channel_id` (`generateChannelPermissionSpecs`), at
/// channel scope: every type has Channel access and Channel management; text,
/// announcement, link, voice and category channels add Messages & media (with the thread
/// bits on text and category channels, and on announcement channels without
/// CREATE_PRIVATE_THREADS, when threads are active); voice channels and categories add
/// Audio & video (with the soundboard's bits only on an instance that has the soundboard,
/// #1407). Forum and media channels keep the two common groups until sub-project 10
/// builds their relabelled group (plan, Task 10). Threads, DMs and unknown channels have
/// none.
#[must_use]
pub fn channel(app: &App, channel_id: Snowflake) -> Vec<PermissionGroup> {
    channel_with(
        &app.channels,
        &app.chat.threads.enabled,
        app.session.soundboard.is_supported(),
        channel_id,
    )
}

/// [`channel`] over the parts of the store a reducer holds: `thread_guilds` are the guilds
/// where threads are active ([`perms::threads_active`]); `soundboard`, whether the instance
/// has the soundboard.
pub(crate) fn channel_with(
    channels: &Channels,
    thread_guilds: &HashSet<Snowflake>,
    soundboard: bool,
    channel_id: Snowflake,
) -> Vec<PermissionGroup> {
    let Some(channel) = channels.by_id.get(&channel_id) else {
        return Vec::new();
    };
    let Some(guild_id) = channel.guild_id else {
        return Vec::new();
    };
    let threads = thread_guilds.contains(&guild_id);
    let scope = PermissionScope::Channel;
    let common = || {
        vec![
            group(CHANNEL_ACCESS, ACCESS, &[], scope),
            group(CHANNEL_MANAGEMENT, CHANNEL_GENERAL, &[], scope),
        ]
    };
    let announcement_threads = [
        Permissions::CREATE_PUBLIC_THREADS,
        Permissions::SEND_MESSAGES_IN_THREADS,
        Permissions::MANAGE_THREADS,
    ];
    let thread_bits: &[Permissions] = match channel.r#type {
        _ if !threads => &[],
        ChannelType::GuildText | ChannelType::GuildCategory => &THREAD_ORDER,
        ChannelType::GuildAnnouncement => &announcement_threads,
        _ => &[],
    };
    let messages = || group(MESSAGES_AND_MEDIA, CHANNEL_TEXT, thread_bits, scope);
    let audio = || audio_group(scope, soundboard);
    match channel.r#type {
        ChannelType::GuildText | ChannelType::GuildAnnouncement | ChannelType::GuildLink => {
            let mut groups = common();
            groups.push(messages());
            groups
        }
        ChannelType::GuildVoice | ChannelType::GuildCategory => {
            let mut groups = common();
            groups.push(messages());
            groups.push(audio());
            groups
        }
        ChannelType::GuildForum | ChannelType::GuildMedia => common(),
        _ => Vec::new(),
    }
}

/// The groups filtered by `query`, as the original's permission search: each group keeps
/// the rows whose title or description match, best first, and groups without a match are
/// dropped; an empty query keeps everything. Ranked as match-sorter 8.3.0 with `keys:
/// ['title', 'description']` and its defaults: exact (case-sensitive, then not), starts
/// with, a word starts with, contains, acronym, then the in-order characters with the
/// smallest spread; a row's rank is its better key, the title winning a tie; equal ranks
/// keep the title-matched rows first, then compare the matched text.
///
/// Two simplifications, neither visible with the English labels: accents are not folded
/// (`remove-accents`), and the final tie-break compares the lower-cased text instead of
/// `localeCompare`.
#[must_use]
pub fn search(groups: &[PermissionGroup], query: &str) -> Vec<PermissionGroup> {
    if query.is_empty() {
        return groups.to_vec();
    }
    groups
        .iter()
        .filter_map(|group| {
            let mut ranked: Vec<(Rank, &PermissionRow)> = group
                .permissions
                .iter()
                .filter_map(|row| best_rank(row, query).map(|rank| (rank, row)))
                .collect();
            if ranked.is_empty() {
                return None;
            }
            ranked.sort_by(|(a, _), (b, _)| a.cmp_best_first(b));
            Some(PermissionGroup {
                title: group.title,
                permissions: ranked.into_iter().map(|(_, row)| row.clone()).collect(),
            })
        })
        .collect()
}

/// How one row matched: match-sorter's `rank`, `keyIndex` and `rankedValue`.
#[derive(Clone, Debug)]
struct Rank {
    rank: f64,
    key: usize,
    value: &'static str,
}

impl Rank {
    /// `sortRankedValues`: higher rank, then the lower key index, then the matched text.
    fn cmp_best_first(&self, other: &Self) -> Ordering {
        other
            .rank
            .total_cmp(&self.rank)
            .then(self.key.cmp(&other.key))
            .then_with(|| {
                self.value
                    .to_lowercase()
                    .cmp(&other.value.to_lowercase())
                    .then(self.value.cmp(other.value))
            })
    }
}

/// match-sorter's rankings.
const CASE_SENSITIVE_EQUAL: f64 = 7.0;
const EQUAL: f64 = 6.0;
const STARTS_WITH: f64 = 5.0;
const WORD_STARTS_WITH: f64 = 4.0;
const CONTAINS: f64 = 3.0;
const ACRONYM: f64 = 2.0;
pub(crate) const MATCHES: f64 = 1.0;
const NO_MATCH: f64 = 0.0;

/// `getHighestRanking` over the title and the description; `None` under the threshold
/// (`MATCHES`).
fn best_rank(row: &PermissionRow, query: &str) -> Option<Rank> {
    let mut best = Rank {
        rank: NO_MATCH,
        key: 0,
        value: row.title,
    };
    for (key, value) in [row.title, row.description].into_iter().enumerate() {
        let rank = match_ranking(value, query);
        if rank > best.rank {
            best = Rank { rank, key, value };
        }
    }
    (best.rank >= MATCHES).then_some(best)
}

/// `getMatchRanking`.
pub(crate) fn match_ranking(test: &str, query: &str) -> f64 {
    let test_chars: Vec<char> = test.chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    if query_chars.len() > test_chars.len() {
        return NO_MATCH;
    }
    if test == query {
        return CASE_SENSITIVE_EQUAL;
    }
    let test: Vec<char> = test.to_lowercase().chars().collect();
    let query: Vec<char> = query.to_lowercase().chars().collect();
    let found: Vec<usize> = indexes_of(&test, &query);
    let first = found.first().copied();
    if test.len() == query.len() && first == Some(0) {
        return EQUAL;
    }
    if first == Some(0) {
        return STARTS_WITH;
    }
    if found
        .iter()
        .any(|index| *index > 0 && test[*index - 1] == ' ')
    {
        return WORD_STARTS_WITH;
    }
    if first.is_some() {
        return CONTAINS;
    }
    if query.len() == 1 {
        return NO_MATCH;
    }
    if contains(&acronym(&test), &query) {
        return ACRONYM;
    }
    closeness_ranking(&test, &query)
}

/// Every index where `needle` starts in `haystack`, overlapping ones included.
fn indexes_of(haystack: &[char], needle: &[char]) -> Vec<usize> {
    if needle.is_empty() {
        return (0..=haystack.len()).collect();
    }
    haystack
        .windows(needle.len())
        .enumerate()
        .filter(|(_, window)| *window == needle)
        .map(|(index, _)| index)
        .collect()
}

fn contains(haystack: &[char], needle: &[char]) -> bool {
    needle.is_empty()
        || haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// `getAcronym`: the first character of each word, words split on spaces and hyphens.
fn acronym(text: &[char]) -> Vec<char> {
    let mut acronym = Vec::new();
    let mut previous = ' ';
    for &ch in text {
        let previous_delimiter = previous == ' ' || previous == '-';
        let delimiter = ch == ' ' || ch == '-';
        if previous_delimiter && !delimiter {
            acronym.push(ch);
        }
        previous = ch;
    }
    acronym
}

/// `getClosenessRanking`: every query character in order, ranked between `MATCHES` and
/// `MATCHES + 1` by how close together they are.
#[allow(clippy::cast_precision_loss)] // lengths of permission labels
fn closeness_ranking(test: &[char], query: &[char]) -> f64 {
    let mut matched = 0usize;
    let mut find = |ch: char, from: usize| -> Option<usize> {
        let index = test.iter().skip(from).position(|c| *c == ch)? + from;
        matched += 1;
        Some(index + 1)
    };
    let Some(&first_char) = query.first() else {
        return NO_MATCH;
    };
    let Some(first) = find(first_char, 0) else {
        return NO_MATCH;
    };
    let mut position = first;
    for &ch in &query[1..] {
        match find(ch, position) {
            Some(next) => position = next,
            None => return NO_MATCH,
        }
    }
    let spread = (position - first) as f64;
    let in_order = matched as f64 / query.len() as f64;
    MATCHES + in_order * (1.0 / spread)
}

/// The logged-in user's id.
fn me(app: &App) -> Option<Snowflake> {
    app.session.user().map(|user| user.id)
}

/// The role editor's switch for `permission` on `role`, the role as edited
/// (`GuildRolesTab.getPermissionDisabledReason`). In order: without MANAGE_ROLES nothing
/// can be flipped; the owner can flip everything; a locked role ([`perms::is_role_locked`])
/// cannot be edited; a permission the user lacks cannot be granted or withdrawn; and a
/// permission the role gives the user (by the server's copy of the role) and nothing else
/// of theirs does cannot be withdrawn (`wouldRemoveOwnPermission`; an ADMINISTRATOR kept
/// from the other roles keeps everything). The original starts that last test from
/// @everyone's permissions, so @everyone's own switches are never blocked by it.
///
/// Logged out, or for a guild the client does not know, nothing can be flipped.
#[must_use]
pub fn role_switch(
    app: &App,
    guild_id: Snowflake,
    role: &Role,
    permission: Permissions,
) -> SwitchState {
    role_switch_with(&app.guilds, me(app), guild_id, role, permission)
}

/// [`role_switch`] over the parts of the store a reducer holds.
pub(crate) fn role_switch_with(
    guilds: &Guilds,
    me: Option<Snowflake>,
    guild_id: Snowflake,
    role: &Role,
    permission: Permissions,
) -> SwitchState {
    SwitchState {
        on: role.permissions.contains(permission),
        disabled: role_disabled_reason(guilds, me, guild_id, role, permission),
    }
}

fn role_disabled_reason(
    guilds: &Guilds,
    me: Option<Snowflake>,
    guild_id: Snowflake,
    role: &Role,
    permission: Permissions,
) -> Option<DisabledReason> {
    let (Some(me), Some(record)) = (me, guilds.by_id.get(&guild_id)) else {
        return Some(DisabledReason::NeedManageRoles);
    };
    let mine = guilds.guild_permissions(me, guild_id);
    if !mine.contains(Permissions::MANAGE_ROLES) {
        return Some(DisabledReason::NeedManageRoles);
    }
    if record.guild.owner_id == me {
        return None;
    }
    if perms::is_role_locked_with(guilds, Some(me), guild_id, role) {
        return Some(DisabledReason::RoleAtOrAboveYours);
    }
    if !mine.contains(permission) {
        return Some(DisabledReason::CannotGrantWhatYouLack);
    }
    if would_remove_own_role_permission(guilds, guild_id, me, role.id, permission) {
        return Some(DisabledReason::WouldRemoveYourOwn);
    }
    None
}

/// `GuildRolesTab.wouldRemoveOwnPermission`.
fn would_remove_own_role_permission(
    guilds: &Guilds,
    guild_id: Snowflake,
    me: Snowflake,
    role_id: Snowflake,
    permission: Permissions,
) -> bool {
    let Some(record) = guilds.by_id.get(&guild_id) else {
        return false;
    };
    let Some(member) = record.members.get(&me) else {
        return false;
    };
    if record.guild.owner_id == me {
        return false;
    }
    if !(member.roles.contains(&role_id) || role_id == guild_id) {
        return false;
    }
    let Some(role) = record.roles.get(&role_id) else {
        return false;
    };
    if !role.permissions.contains(permission) {
        return false;
    }
    let mut without = record
        .roles
        .get(&guild_id)
        .map_or(Permissions::empty(), |everyone| everyone.permissions);
    for other in member.roles.iter().filter(|id| **id != role_id) {
        if let Some(other) = record.roles.get(other) {
            without |= other.permissions;
        }
    }
    if without.contains(Permissions::ADMINISTRATOR) {
        return false;
    }
    !without.contains(permission)
}

/// The overrides editor's control for `permission` in `overwrite`, the override as edited
/// (`ChannelPermissionsTab.getPermissionDisabledReason`): its state (a deny wins over an
/// allow, `getPermissionState`) and why it cannot be changed. In order: without
/// MANAGE_CHANNELS, then without MANAGE_ROLES (both in the guild as a whole, as the
/// original asks), nothing can be changed; the owner can change everything; a permission
/// the user lacks in this channel cannot be set; and an allow that is what gives the user
/// the permission here (in the server's copy of the override, which must be @everyone's,
/// the user's own or one of their roles') cannot be withdrawn (`wouldRemoveOwnPermission`).
///
/// Logged out, or for a channel or guild the client does not know, nothing can be changed.
#[must_use]
pub fn overwrite_switch(
    app: &App,
    channel_id: Snowflake,
    overwrite: &PermissionOverwrite,
    permission: Permissions,
) -> (TriState, Option<DisabledReason>) {
    overwrite_switch_with(
        &app.guilds,
        &app.channels,
        me(app),
        channel_id,
        overwrite,
        permission,
    )
}

/// [`overwrite_switch`] over the parts of the store a reducer holds.
pub(crate) fn overwrite_switch_with(
    guilds: &Guilds,
    channels: &Channels,
    me: Option<Snowflake>,
    channel_id: Snowflake,
    overwrite: &PermissionOverwrite,
    permission: Permissions,
) -> (TriState, Option<DisabledReason>) {
    let state = if overwrite.deny.contains(permission) {
        TriState::Deny
    } else if overwrite.allow.contains(permission) {
        TriState::Allow
    } else {
        TriState::Neutral
    };
    (
        state,
        overwrite_disabled_reason(guilds, channels, me, channel_id, overwrite, permission),
    )
}

fn overwrite_disabled_reason(
    guilds: &Guilds,
    channels: &Channels,
    me: Option<Snowflake>,
    channel_id: Snowflake,
    overwrite: &PermissionOverwrite,
    permission: Permissions,
) -> Option<DisabledReason> {
    let channel = channels.by_id.get(&channel_id);
    let guild_id = channel.and_then(|channel| channel.guild_id);
    let (Some(me), Some(channel), Some(guild_id)) = (me, channel, guild_id) else {
        return Some(DisabledReason::NeedManageChannels);
    };
    let Some(record) = guilds.by_id.get(&guild_id) else {
        return Some(DisabledReason::NeedManageChannels);
    };
    let guild_wide = guilds.guild_permissions(me, guild_id);
    if !guild_wide.contains(Permissions::MANAGE_CHANNELS) {
        return Some(DisabledReason::NeedManageChannels);
    }
    if !guild_wide.contains(Permissions::MANAGE_ROLES) {
        return Some(DisabledReason::NeedManageRoles);
    }
    if record.guild.owner_id == me {
        return None;
    }
    if !guilds.permissions_in(me, channel).contains(permission) {
        return Some(DisabledReason::CannotGrantWhatYouLack);
    }
    if would_remove_own_channel_permission(guilds, channel, guild_id, me, overwrite, permission) {
        return Some(DisabledReason::WouldRemoveYourOwn);
    }
    None
}

/// `ChannelPermissionsTab.wouldRemoveOwnPermission`: with the server's override of the
/// same id, its allow of `permission` dropped, would the user still have it here?
fn would_remove_own_channel_permission(
    guilds: &Guilds,
    channel: &Channel,
    guild_id: Snowflake,
    me: Snowflake,
    overwrite: &PermissionOverwrite,
    permission: Permissions,
) -> bool {
    let Some(record) = guilds.by_id.get(&guild_id) else {
        return false;
    };
    let Some(member) = record.members.get(&me) else {
        return false;
    };
    let everyone = overwrite.id == guild_id;
    let own = overwrite.kind == 1 && overwrite.id == me;
    let my_role = overwrite.kind == 0 && member.roles.contains(&overwrite.id);
    if !(everyone || own || my_role) {
        return false;
    }
    let Some(current) = channel
        .permission_overwrites
        .iter()
        .find(|current| current.id == overwrite.id)
    else {
        return false;
    };
    if !current.allow.contains(permission) {
        return false;
    }
    let mut without = channel.clone();
    for current in &mut without.permission_overwrites {
        if current.id == overwrite.id {
            current.allow.remove(permission);
        }
    }
    !guilds.permissions_in(me, &without).contains(permission)
}

/// `permissions` as saved for a role or an override of `guild_id`: without the thread bits
/// when threads are not active for the guild (`retiredPermissions`); every other bit, known
/// or not, kept.
#[must_use]
pub fn mask_for_save(app: &App, guild_id: Snowflake, permissions: Permissions) -> Permissions {
    mask_for_save_with(&app.chat.threads.enabled, guild_id, permissions)
}

/// [`mask_for_save`] over the set of guilds where threads are active, which a reducer
/// holds (`AdminCtx::thread_guilds`).
pub(crate) fn mask_for_save_with(
    thread_guilds: &HashSet<Snowflake>,
    guild_id: Snowflake,
    permissions: Permissions,
) -> Permissions {
    mask_with(thread_guilds.contains(&guild_id), permissions)
}

/// [`mask_for_save`] once it is known whether threads are active for the guild.
pub(crate) fn mask_with(threads_active: bool, permissions: Permissions) -> Permissions {
    if threads_active {
        permissions
    } else {
        permissions.difference(THREAD_PERMISSIONS)
    }
}
