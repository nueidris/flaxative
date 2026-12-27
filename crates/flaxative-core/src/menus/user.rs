//! The user and member menu (Daily use spec §3.2 (e)).
//!
//! As the original's desktop menus: in a guild `AM/GuildMemberContextMenu.tsx:77-375`,
//! elsewhere `AM/UserContextMenu.tsx` (its default menu, and in a 1:1 DM its DM menus),
//! with the rows of features not built here left out (spec §3.2 "O": "Change group
//! nickname", "Make group owner", staff and developer items, "Remove from thread",
//! favourites, call-only rows). A system user gets only "View profile" and "Copy user ID".
//!
//! The member menu's administration rows (Server administration 20; spec §3.1 rows 63–67,
//! §3.5) follow [`perms::moderation_caps`]: "Change nickname" leads group 2; "Transfer
//! ownership", "Timeout" / "Remove timeout", "Kick member" and "Ban member" make the group
//! after "Block" (red but for "Remove timeout"); "Roles ▸" lists every role but @everyone
//! as checkboxes for a user with MANAGE_ROLES ([`members::roles_menu`]; #640), and the
//! member's own roles read-only otherwise. The voice participant menu builds its rows from
//! [`change_nickname`] and [`moderation_rows`].
//!
//! The member cosmetics rows (Member cosmetics plan Task 32; spec §5.8, §6.3) make a group
//! of their own after the moderation group, only while the account's server has member
//! cosmetics ([`cosmetics_rows`]): "Block this banner here" and "Reset banner and font".
//!
//! Relationship rows act through [`UserAction::Friend`] with [`FriendSurface::Menu`] and
//! `confirmed: false`: whether they ask first, and whether Shift may skip it, is
//! [`social::confirm_rule`](crate::social::confirm_rule)'s.

use fluxer_proto::models::RelationshipType;
use fluxer_proto::{Channel, ChannelType, Permissions, Snowflake, UserPartial};

use super::{MenuItem, MenuItemId, MenuItemKind, MenuModel};
use crate::admin::perms::{self, TimeoutCap};
use crate::admin::{AdminAction, MemberAction, members};
use crate::app::App;
use crate::cosmetics::{GuildNameplates, permissions as cosmetics_perms};
use crate::event::{
    FriendAction, FriendSurface, IdKind, InviteAction, ProfileTab, ReportAction, UserAction,
};
use crate::profiles::{ProfileEntry, ProfileKey};
use crate::{chat, invites, read_state, social};

/// `PublicUserFlags.FRIENDLY_BOT` (`packages/constants/src/UserConstants.ts:62`): a bot that
/// takes friend requests.
const FRIENDLY_BOT: u64 = 1 << 4;

/// `CHANGE_NICKNAME_DESCRIPTOR` (`CommonMessageDescriptors.ts:480`).
pub const CHANGE_NICKNAME: &str = "Change nickname";
/// `TRANSFER_OWNERSHIP_DESCRIPTOR` (`CommonMessageDescriptors.ts:371`).
pub const TRANSFER_OWNERSHIP: &str = "Transfer ownership";
/// `TIMEOUT_DESCRIPTOR` (`ModerationMessageDescriptors.ts:19`).
pub const TIMEOUT: &str = "Timeout";
/// `REMOVE_TIMEOUT_DESCRIPTOR` (`ModerationMessageDescriptors.ts:10`).
pub const REMOVE_TIMEOUT: &str = "Remove timeout";
/// `KICK_MEMBER_DESCRIPTOR` (`CommonMessageDescriptors.ts:699`).
pub const KICK_MEMBER: &str = "Kick member";
/// `BAN_MEMBER_DESCRIPTOR` (`GuildMemberContextMenu.tsx:63`).
pub const BAN_MEMBER: &str = "Ban member";
/// Member cosmetics (spec §5.8; the plan's strings): block the member's banner from another
/// community here, and take the member's banner and font off here.
pub const BLOCK_NAMEPLATE_HERE: &str = "Block this banner here";
pub const RESET_MEMBER_COSMETICS: &str = "Reset banner and font";
/// New string (flag banners, #1528): "Reset banner and font" on a member who wears a flag, on
/// a server with flag banners: the reset takes the flag off too.
pub const RESET_MEMBER_COSMETICS_FLAG: &str = "Reset banner, font and flag";
/// "Block this banner here" for a member's own banner (personal name banners spec §8.3, word
/// for word): the same row and action, worded for what it blocks.
pub const BLOCK_PERSONAL_NAMEPLATE_HERE: &str = "Block this member's banner here";

/// Where a user's menu was opened: a member row, a message author, a mention, a voice
/// participant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserMenuContext {
    pub user_id: Snowflake,
    /// The guild of the surface; `None` in DMs and the DM list.
    pub guild_id: Option<Snowflake>,
    /// The channel of the surface, if any.
    pub channel_id: Option<Snowflake>,
    /// The message the menu was opened on, as `(channel, message)` ("Report message").
    pub message: Option<(Snowflake, Snowflake)>,
}

/// What the menu knows of the user it is for.
struct Target<'a> {
    id: Snowflake,
    /// `None` for a user the client never saw: treated as a person, not a bot.
    user: Option<&'a UserPartial>,
    me: bool,
    bot: bool,
    relationship: Option<RelationshipType>,
}

impl<'a> Target<'a> {
    fn of(app: &'a App, user_id: Snowflake) -> Option<Self> {
        let me = app.session.user()?.id;
        let user = app.users.get(user_id).or_else(|| {
            social::relationship(app, user_id).and_then(|relationship| relationship.user.as_ref())
        });
        Some(Self {
            id: user_id,
            user,
            me: user_id == me,
            bot: user.is_some_and(|user| user.bot),
            relationship: social::relationship(app, user_id)
                .map(|relationship| relationship.r#type),
        })
    }

    fn system(&self) -> bool {
        self.user.is_some_and(|user| user.system)
    }

    fn blocked(&self) -> bool {
        self.relationship == Some(RelationshipType::Blocked)
    }

    fn friend(&self) -> bool {
        self.relationship == Some(RelationshipType::Friend)
    }
}

/// The menu of a user.
#[must_use]
pub fn user(app: &App, context: UserMenuContext) -> MenuModel {
    let Some(target) = Target::of(app, context.user_id) else {
        return MenuModel::default();
    };
    let channel = context
        .channel_id
        .and_then(|channel_id| app.channels.by_id.get(&channel_id));
    if target.system() {
        // `renderRestrictedMenu`.
        return MenuModel {
            groups: vec![
                vec![view_profile(target.id, context.guild_id)],
                advanced(app, target.id, None),
            ],
        };
    }
    if let Some(guild_id) = context.guild_id
        && app.guilds.by_id.contains_key(&guild_id)
    {
        return member_menu(app, &target, guild_id, channel, context.message);
    }
    match channel {
        Some(channel) if channel.r#type == ChannelType::Dm => {
            dm_user_menu(app, &target, channel, context.message)
        }
        _ => default_menu(app, &target, context, channel),
    }
}

/// `GuildMemberContextMenu`.
fn member_menu(
    app: &App,
    target: &Target<'_>,
    guild_id: Snowflake,
    channel: Option<&Channel>,
    message: Option<(Snowflake, Snowflake)>,
) -> MenuModel {
    let mut first = vec![view_profile(target.id, Some(guild_id))];
    // `canMention`: a channel of the surface where the user may send messages.
    if channel.is_some_and(|channel| can_send(app, channel)) {
        first.push(mention(target.id));
    }
    first.extend(person_rows(app, target));

    let mut second: Vec<MenuItem> = change_nickname(app, guild_id, target.id)
        .into_iter()
        .collect();
    if !target.me && !target.bot {
        second.extend(invite_to_community(app, target.id));
        second.extend(relationship_rows(target));
    }

    MenuModel {
        groups: vec![
            first,
            second,
            report_rows(app, target, message),
            moderation_rows(app, guild_id, target.id),
            cosmetics_rows(app, guild_id, target.id),
            roles(app, guild_id, target.id).into_iter().collect(),
            advanced(app, target.id, Some(guild_id)),
        ],
    }
}

fn member_action(action: MemberAction) -> UserAction {
    UserAction::Admin(AdminAction::Member(action))
}

/// "Change nickname" for `user_id` in `guild_id` (`ChangeNicknameMenuItem`): one's own with
/// CHANGE_NICKNAME while not timed out, another member's with MANAGE_NICKNAMES over a
/// member the user manages ([`perms::moderation_caps`]). It opens the nickname modal.
#[must_use]
pub fn change_nickname(app: &App, guild_id: Snowflake, user_id: Snowflake) -> Option<MenuItem> {
    perms::moderation_caps(app, guild_id, user_id)
        .nickname
        .then(|| {
            MenuItem::action(
                MenuItemId::CHANGE_NICKNAME,
                CHANGE_NICKNAME,
                member_action(MemberAction::OpenNickname { guild_id, user_id }),
            )
        })
}

/// The moderation group of the member menu (`GuildMemberContextMenu.tsx:300-353`), in its
/// order, each by [`perms::moderation_caps`]: "Transfer ownership" (red), "Timeout" (red) or
/// "Remove timeout", "Kick member" (red), "Ban member" (red). Empty when none applies.
#[must_use]
pub fn moderation_rows(app: &App, guild_id: Snowflake, user_id: Snowflake) -> Vec<MenuItem> {
    let caps = perms::moderation_caps(app, guild_id, user_id);
    let mut rows = Vec::new();
    if caps.transfer {
        rows.push(
            MenuItem::action(
                MenuItemId::TRANSFER_OWNERSHIP,
                TRANSFER_OWNERSHIP,
                member_action(MemberAction::OpenTransfer { guild_id, user_id }),
            )
            .with_danger(),
        );
    }
    match caps.timeout {
        TimeoutCap::No => {}
        TimeoutCap::Timeout => rows.push(
            MenuItem::action(
                MenuItemId::TIMEOUT_MEMBER,
                TIMEOUT,
                member_action(MemberAction::OpenTimeout { guild_id, user_id }),
            )
            .with_danger(),
        ),
        // `danger={!isTimedOut}`.
        TimeoutCap::Remove => rows.push(MenuItem::action(
            MenuItemId::REMOVE_TIMEOUT,
            REMOVE_TIMEOUT,
            member_action(MemberAction::RemoveTimeout {
                guild_id,
                user_id,
                confirmed: false,
            }),
        )),
    }
    if caps.kick {
        rows.push(
            MenuItem::action(
                MenuItemId::KICK_MEMBER,
                KICK_MEMBER,
                member_action(MemberAction::Kick {
                    guild_id,
                    user_id,
                    confirmed: false,
                }),
            )
            .with_danger(),
        );
    }
    if caps.ban {
        rows.push(
            MenuItem::action(
                MenuItemId::BAN_MEMBER,
                BAN_MEMBER,
                member_action(MemberAction::OpenBan { guild_id, user_id }),
            )
            .with_danger(),
        );
    }
    rows
}

/// The member cosmetics rows of `user_id`'s member menu in `guild_id` (Member cosmetics plan
/// Task 32; spec §5.8, §6.3), empty while the account's server has no member cosmetics:
///
/// - "Block this banner here" ([`BLOCK_NAMEPLATE_HERE`]; "Block this member's banner here",
///   [`BLOCK_PERSONAL_NAMEPLATE_HERE`], for a member's own banner), with `MANAGE_GUILD`
///   ([`can_block`](cosmetics_perms::can_block)), when the member wears a banner from
///   elsewhere (another community's, or the instance's): one that is not among this
///   community's own banners, as far as the store knows them, and that the community's
///   blocklist, as last heard, does not hold yet. It sends
///   [`UserAction::BlockNameplateHere`].
/// - "Reset banner and font" ([`RESET_MEMBER_COSMETICS`]), with `MANAGE_NICKNAMES`
///   ([`can_reset`](cosmetics_perms::can_reset)), when the member wears a banner or a font,
///   and on another member only one the user ranks above ([`perms::can_manage_target`]), as
///   the server checks it (`checkTargetMember`): never on the owner. It sends
///   [`UserAction::ResetMemberCosmetics`]. On a member who wears a flag, on a server with flag
///   banners, it reads "Reset banner, font and flag" ([`RESET_MEMBER_COSMETICS_FLAG`]): the
///   store's reset then takes the flag off too (#1528).
#[must_use]
pub fn cosmetics_rows(app: &App, guild_id: Snowflake, user_id: Snowflake) -> Vec<MenuItem> {
    let mut rows = Vec::new();
    if !app.cosmetics_supported() {
        return rows;
    }
    let Some(me) = app.session.user().map(|user| user.id) else {
        return rows;
    };
    let Some(cosmetics) = app
        .guilds
        .by_id
        .get(&guild_id)
        .and_then(|record| record.members.get(&user_id))
        .and_then(|member| member.cosmetics.as_ref())
        .filter(|cosmetics| {
            // A flag counts only on a server with flag banners (#1528).
            cosmetics.nameplate.is_some()
                || cosmetics.name_font.is_some()
                || (cosmetics.flag.is_some() && app.flag_banners_shown())
        })
    else {
        return rows;
    };
    if let Some(nameplate) = &cosmetics.nameplate
        && cosmetics_perms::can_block(app, guild_id)
        && external_banner(app, guild_id, nameplate.id)
    {
        // A member's own banner (`personal`, only on a server with personal name banners:
        // a mark from a server whose last live READY did not list them reads as today) is
        // worded as such; the row, its id and its action are the same.
        let label = if nameplate.personal && app.session.personal_nameplates {
            BLOCK_PERSONAL_NAMEPLATE_HERE
        } else {
            BLOCK_NAMEPLATE_HERE
        };
        rows.push(MenuItem::action(
            "block-nameplate-here",
            label,
            UserAction::BlockNameplateHere {
                guild: guild_id,
                nameplate: nameplate.id,
            },
        ));
    }
    if cosmetics_perms::can_reset(app, guild_id)
        && (user_id == me || perms::can_manage_target(app, guild_id, user_id))
    {
        // The flag goes with the reset on a server with flag banners (#1528).
        // The same predicate as the store's reset body (`flag: true` only while live).
        let label = if cosmetics.flag.is_some() && app.flag_banners_live() {
            RESET_MEMBER_COSMETICS_FLAG
        } else {
            RESET_MEMBER_COSMETICS
        };
        rows.push(MenuItem::action(
            "reset-member-cosmetics",
            label,
            UserAction::ResetMemberCosmetics {
                guild: guild_id,
                user: user_id,
            },
        ));
    }
    rows
}

/// Whether banner `id`, worn in `guild_id`, comes from elsewhere (spec §5.1: the blocklist
/// holds "external banners"; the server takes any id) and is not blocked there yet. A member
/// payload never names a banner's source community (spec §6.4), so this is what the store
/// knows: not one of `guild_id`'s own banners (its list, once the picker or an event loaded
/// it), not in `guild_id`'s blocklist as last heard.
fn external_banner(app: &App, guild_id: Snowflake, id: Snowflake) -> bool {
    let cosmetics = &app.cosmetics;
    let own = cosmetics
        .guild_lists
        .get(&guild_id)
        .and_then(GuildNameplates::nameplates)
        .is_some_and(|list| list.iter().any(|plate| plate.id == id));
    let blocked = cosmetics
        .blocklists
        .get(&guild_id)
        .is_some_and(|list| list.contains(&id));
    !own && !blocked
}

/// `UserContextMenu`'s `renderDefaultMenu`: a group DM, or no channel at all.
fn default_menu(
    app: &App,
    target: &Target<'_>,
    context: UserMenuContext,
    channel: Option<&Channel>,
) -> MenuModel {
    let mut first = vec![view_profile(target.id, context.guild_id)];
    // A private channel always lets its members mention.
    if channel.is_some_and(|channel| channel.guild_id.is_none() || can_send(app, channel)) {
        first.push(mention(target.id));
    }
    first.extend(person_rows(app, target));

    // The group owner's rows ("Make group owner" is not built).
    let mut owner = Vec::new();
    if let Some(channel) = channel.filter(|channel| channel.r#type == ChannelType::GroupDm)
        && !target.me
        && app
            .session
            .user()
            .is_some_and(|me| channel.owner_id == Some(me.id))
        && channel.recipients.iter().any(|user| user.id == target.id)
    {
        owner.push(
            MenuItem::action(
                "remove-from-group",
                "Remove from group",
                UserAction::RemoveRecipient {
                    channel_id: channel.id,
                    user_id: target.id,
                },
            )
            .with_danger(),
        );
    }

    let mut social_rows = Vec::new();
    if !target.me && !target.bot {
        social_rows.extend(invite_to_community(app, target.id));
        social_rows.extend(relationship_rows(target));
    }

    MenuModel {
        groups: vec![
            first,
            owner,
            social_rows,
            report_rows(app, target, context.message),
            advanced(app, target.id, None),
        ],
    }
}

/// `UserContextMenu`'s `renderDmOtherMenu` and `renderDmSelfMenu`: opened in a 1:1 DM.
fn dm_user_menu(
    app: &App,
    target: &Target<'_>,
    channel: &Channel,
    message: Option<(Snowflake, Snowflake)>,
) -> MenuModel {
    let mut mark_read = Vec::new();
    if read_state::has_unread_messages(app, channel.id) {
        mark_read.push(MenuItem::action(
            "mark-read",
            "Mark as read",
            UserAction::MarkRead(channel.id),
        ));
    }
    let close = close_dm(channel.id);
    if target.me {
        return MenuModel {
            groups: vec![
                mark_read,
                vec![view_profile(target.id, None), close],
                advanced(app, target.id, None),
            ],
        };
    }
    let mut first = vec![view_profile(target.id, None)];
    if let Some(call) = start_voice_call(app, target) {
        first.push(call);
    }
    first.push(add_note(target.id));
    first.extend(change_friend_nickname(app, target));
    // Not drawn in red here (`UserContextMenu.tsx`, `renderDmOtherMenu`).
    first.push(MenuItem {
        danger: false,
        ..close
    });

    let mut social_rows = Vec::new();
    if !target.bot {
        social_rows.extend(invite_to_community(app, target.id));
        social_rows.extend(relationship_rows(target));
    }
    MenuModel {
        groups: vec![
            mark_read,
            first,
            social_rows,
            report_rows(app, target, message),
            advanced(app, target.id, None),
        ],
    }
}

/// "Message" / "Open DM", "Start voice call", "Add note" and "Change friend nickname": the
/// rows about another person of the first group.
fn person_rows(app: &App, target: &Target<'_>) -> Vec<MenuItem> {
    let mut rows = Vec::new();
    if !target.me {
        rows.push(message_user(target));
        rows.extend(start_voice_call(app, target));
        rows.push(add_note(target.id));
    }
    rows.extend(change_friend_nickname(app, target));
    rows
}

/// "Report message" (opened on a message that may be reported) and "Block" / "Unblock",
/// for anyone but the user.
fn report_rows(
    app: &App,
    target: &Target<'_>,
    message: Option<(Snowflake, Snowflake)>,
) -> Vec<MenuItem> {
    if target.me {
        return Vec::new();
    }
    let mut rows = Vec::new();
    if let Some((channel_id, message_id)) = message
        && chat::can_report_message(app, channel_id, message_id)
    {
        rows.push(report_message(channel_id, message_id));
    }
    rows.push(block_row(target.id, target.blocked()));
    rows
}

/// Whether the user may send messages in `channel` (`SEND_MESSAGES`).
fn can_send(app: &App, channel: &Channel) -> bool {
    app.session.user().is_some_and(|me| {
        app.guilds
            .permissions_in(me.id, channel)
            .contains(Permissions::SEND_MESSAGES)
    })
}

pub(super) fn view_profile(user_id: Snowflake, guild_id: Option<Snowflake>) -> MenuItem {
    MenuItem::action(
        "view-profile",
        "View profile",
        UserAction::OpenProfileModal {
            user_id,
            guild_id,
            tab: ProfileTab::Overview,
        },
    )
}

/// "Add note": the profile, with its note (`openUserProfile(id, undefined, true)`).
pub(super) fn add_note(user_id: Snowflake) -> MenuItem {
    MenuItem::action("add-note", "Add note", UserAction::AddNote { user_id })
}

fn mention(user_id: Snowflake) -> MenuItem {
    MenuItem::action(
        "mention",
        "Mention",
        UserAction::MentionUser {
            user_id,
            channel_id: None,
        },
    )
}

/// "Message", or "Open DM" for a blocked user, which asks first
/// (`MessageUserMenuItem.tsx:40-60`).
fn message_user(target: &Target<'_>) -> MenuItem {
    let action = UserAction::MessageUser {
        user_id: target.id,
        confirmed: false,
    };
    if target.blocked() {
        MenuItem::action("open-dm", "Open DM", action)
    } else {
        MenuItem::action("message", "Message", action)
    }
}

/// "Start voice call" (`StartVoiceCallMenuItem`): not for a bot, nor while a call with them
/// goes on (`hasActiveDirectCallWithUser`). The call starts in their DM, so the row needs
/// one: without a DM it is left out (as the friends page's "More" menu, Daily use 15).
fn start_voice_call(app: &App, target: &Target<'_>) -> Option<MenuItem> {
    if target.me || target.bot {
        return None;
    }
    let dm = direct_dm(app, target.id)?;
    if app.voice.calls.by_channel.contains_key(&dm) {
        return None;
    }
    Some(MenuItem::action(
        "start-voice-call",
        "Start voice call",
        UserAction::StartCall(dm),
    ))
}

/// The 1:1 DM with `user_id`, if the client knows one.
pub(super) fn direct_dm(app: &App, user_id: Snowflake) -> Option<Snowflake> {
    app.channels
        .by_id
        .values()
        .find(|channel| {
            channel.r#type == ChannelType::Dm
                && channel.recipients.iter().any(|user| user.id == user_id)
        })
        .map(|channel| channel.id)
}

/// "Change friend nickname" for a friend. The row's action carries the current nickname,
/// which the UI's modal starts from; the UI opens the modal on this row (by its id) and
/// sends the action only from it.
fn change_friend_nickname(app: &App, target: &Target<'_>) -> Option<MenuItem> {
    target
        .friend()
        .then(|| change_friend_nickname_row(app, target.id))
}

pub(super) fn change_friend_nickname_row(app: &App, user_id: Snowflake) -> MenuItem {
    MenuItem::action(
        "change-friend-nickname",
        "Change friend nickname",
        UserAction::Friend {
            action: FriendAction::SetNickname(
                user_id,
                social::friend_nickname(app, user_id).map(str::to_owned),
            ),
            surface: FriendSurface::Menu,
            confirmed: false,
        },
    )
}

/// `RelationshipActionMenuItem` for a person (bots are left out by its callers): "Remove
/// friend", "Accept friend request" and "Ignore friend request", "Friend request sent"
/// (disabled), nothing for a blocked user, else "Add friend".
fn relationship_rows(target: &Target<'_>) -> Vec<MenuItem> {
    let user = target.id;
    match target.relationship {
        Some(RelationshipType::Friend) => vec![friend_row(
            "remove-friend",
            "Remove friend",
            FriendAction::Remove(user),
        )],
        Some(RelationshipType::IncomingRequest) => vec![
            friend_row(
                "accept-friend-request",
                "Accept friend request",
                FriendAction::Accept(user),
            ),
            friend_row(
                "ignore-friend-request",
                "Ignore friend request",
                FriendAction::Ignore(user),
            ),
        ],
        Some(RelationshipType::OutgoingRequest) => vec![MenuItem {
            id: "friend-request-sent".into(),
            label: "Friend request sent".to_owned(),
            kind: MenuItemKind::Disabled,
            danger: false,
            hint: None,
        }],
        Some(RelationshipType::Blocked) => Vec::new(),
        Some(RelationshipType::Unknown(_)) | None => {
            vec![friend_row(
                "add-friend",
                "Add friend",
                FriendAction::Send(user),
            )]
        }
    }
}

/// A relationship row of a menu.
pub(super) fn friend_row(id: &'static str, label: &str, action: FriendAction) -> MenuItem {
    MenuItem::action(
        id,
        label,
        UserAction::Friend {
            action,
            surface: FriendSurface::Menu,
            confirmed: false,
        },
    )
}

/// "Block" (red) or "Unblock".
pub(super) fn block_row(user_id: Snowflake, blocked: bool) -> MenuItem {
    if blocked {
        friend_row("unblock", "Unblock", FriendAction::Unblock(user_id))
    } else {
        friend_row("block", "Block", FriendAction::Block(user_id)).with_danger()
    }
}

/// Whether a bot takes friend requests (`PublicUserFlags.FRIENDLY_BOT`).
pub(super) fn friendly_bot(user: &UserPartial) -> bool {
    user.flags & FRIENDLY_BOT != 0
}

fn report_message(channel_id: Snowflake, message_id: Snowflake) -> MenuItem {
    MenuItem::action(
        "report-message",
        "Report message",
        UserAction::Report(ReportAction::Open {
            channel_id,
            message_id,
        }),
    )
    .with_danger()
}

/// The advanced group (`renderAdvancedMenuGroup`, the member menu's last group): in
/// developer mode "Debug user" and, for a member of `guild_id`, "Debug member"
/// ([`record_debug`](crate::record_debug), #1243), then "Copy user ID".
pub(super) fn advanced(
    app: &App,
    user_id: Snowflake,
    guild_id: Option<Snowflake>,
) -> Vec<MenuItem> {
    use crate::record_debug::{RecordDebug, RecordKind, row_if_shown};
    let mut rows: Vec<MenuItem> = row_if_shown(
        app,
        RecordDebug {
            kind: RecordKind::User,
            id: user_id,
        },
    )
    .into_iter()
    .collect();
    if let Some(guild_id) = guild_id
        && app
            .guilds
            .by_id
            .get(&guild_id)
            .is_some_and(|guild| guild.members.contains_key(&user_id))
    {
        rows.extend(row_if_shown(
            app,
            RecordDebug {
                kind: RecordKind::Member { guild_id },
                id: user_id,
            },
        ));
    }
    rows.push(copy_user_id(user_id));
    rows
}

pub(super) fn copy_user_id(user_id: Snowflake) -> MenuItem {
    MenuItem::action(
        "copy-user-id",
        "Copy user ID",
        UserAction::CopyId(IdKind::User, user_id),
    )
}

/// "Close DM" (red); it asks first, without a Shift bypass ([`chat::Confirm::CloseDm`]).
pub(super) fn close_dm(channel_id: Snowflake) -> MenuItem {
    MenuItem::action(
        "close-dm",
        "Close DM",
        UserAction::CloseDm {
            channel_id,
            confirmed: false,
        },
    )
    .with_danger()
}

/// "Invite to community ▸" (`InviteMenuItems.tsx:50-130`, `DMMenuData.tsx:139-150`): a row
/// per guild the user is not in, by name, each sending an invite to its default invite
/// channel ([`invites::invite_channel`]) to their DM. "Not in" is what the client knows:
/// not among the guild's members, and not among the mutual guilds of their cached profile.
/// `None` when no guild is left.
pub(super) fn invite_to_community(app: &App, user_id: Snowflake) -> Option<MenuItem> {
    let mutual: Vec<Snowflake> = match app.profiles.entry(ProfileKey {
        user_id,
        guild_id: None,
    }) {
        Some(ProfileEntry::Loaded(profile)) => profile
            .mutual_guilds
            .iter()
            .flatten()
            .map(|guild| guild.id)
            .collect(),
        _ => Vec::new(),
    };
    let mut candidates: Vec<(&str, Snowflake, Snowflake)> = app
        .guilds
        .by_id
        .values()
        .filter(|record| {
            !record.members.contains_key(&user_id) && !mutual.contains(&record.guild.id)
        })
        .filter_map(|record| {
            invites::invite_channel(app, record.guild.id)
                .map(|channel_id| (record.guild.name.as_str(), record.guild.id, channel_id))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then(a.0.cmp(b.0))
            .then(a.1.cmp(&b.1))
    });
    let items = candidates
        .into_iter()
        .map(|(name, guild_id, channel_id)| {
            MenuItem::action(
                format!("invite-to-{guild_id}"),
                name,
                UserAction::Invite(InviteAction::ToCommunity {
                    channel_id,
                    user_id,
                }),
            )
        })
        .collect();
    Some(MenuItem {
        id: "invite-to-community".into(),
        label: "Invite to community".to_owned(),
        kind: MenuItemKind::Submenu {
            items,
            on_press: None,
        },
        danger: false,
        hint: None,
    })
}

/// The full profile's relationship button (`UserProfileModal.tsx`
/// `renderPrimaryActionButton`, #629): a square button with its tooltip.
#[derive(Clone, Debug)]
pub struct RelationshipButton {
    pub kind: RelationshipButtonKind,
    /// The tooltip and the button's name.
    pub label: &'static str,
    /// What a click sends ([`FriendSurface::Menu`]'s confirms: Remove, Unblock and Accept
    /// ask, Shift skips; Cancel and Send act at once).
    pub action: UserAction,
}

/// Which relationship button, for its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationshipButtonKind {
    /// `UserMinusIcon`, "Remove friend".
    RemoveFriend,
    /// `ProhibitIcon`, "Unblock user".
    Unblock,
    /// `CheckCircleIcon`, "Accept friend request".
    Accept,
    /// `ClockCounterClockwiseIcon`, "Cancel friend request".
    Cancel,
    /// `UserPlusIcon`, "Send friend request".
    SendRequest,
}

/// The relationship button of `user_id`'s full profile: by the relationship, none on one's
/// own profile, nor for a bot that takes no friend requests (unless blocked).
#[must_use]
pub fn relationship_button(app: &App, user_id: Snowflake) -> Option<RelationshipButton> {
    let target = Target::of(app, user_id)?;
    if target.me {
        return None;
    }
    let friendly = target.user.is_some_and(friendly_bot);
    if target.bot && !friendly && !target.blocked() {
        return None;
    }
    let (kind, label, action) = match target.relationship {
        Some(RelationshipType::Friend) => (
            RelationshipButtonKind::RemoveFriend,
            "Remove friend",
            FriendAction::Remove(user_id),
        ),
        Some(RelationshipType::Blocked) => (
            RelationshipButtonKind::Unblock,
            "Unblock user",
            FriendAction::Unblock(user_id),
        ),
        Some(RelationshipType::IncomingRequest) => (
            RelationshipButtonKind::Accept,
            "Accept friend request",
            FriendAction::Accept(user_id),
        ),
        Some(RelationshipType::OutgoingRequest) => (
            RelationshipButtonKind::Cancel,
            "Cancel friend request",
            FriendAction::Cancel(user_id),
        ),
        Some(RelationshipType::Unknown(_)) => return None,
        None => (
            RelationshipButtonKind::SendRequest,
            "Send friend request",
            FriendAction::Send(user_id),
        ),
    };
    Some(RelationshipButton {
        kind,
        label,
        action: UserAction::Friend {
            action,
            surface: FriendSurface::Menu,
            confirmed: false,
        },
    })
}

/// The full profile's "More" menu (`UserProfileModal.tsx` `openMoreOptionsMenu`, #629):
/// "View global profile" / "View community profile" while the open profile has a
/// per-community one; "Start voice call" and "Start video call" for a friend (not a bot)
/// without a call going on, when their DM is known; "Copy username" and "Copy user ID";
/// "Remove friend" for a friend; "Block" (or "Unblock") for anyone but oneself and the
/// system user. Not built: "Report user profile" and the picture rows.
#[must_use]
pub fn profile_more(app: &App, user_id: Snowflake) -> MenuModel {
    let Some(target) = Target::of(app, user_id) else {
        return MenuModel::default();
    };
    let switch = match app.profiles.modal {
        Some(modal)
            if modal.user_id == user_id && crate::selectors::profile::has_guild_profile(app) =>
        {
            vec![if modal.global {
                MenuItem::action(
                    "view-community-profile",
                    "View community profile",
                    UserAction::ShowGlobalProfile(false),
                )
            } else {
                MenuItem::action(
                    "view-global-profile",
                    "View global profile",
                    UserAction::ShowGlobalProfile(true),
                )
            }]
        }
        _ => Vec::new(),
    };
    // `StartVideoCallMenuItem` starts the same call (the camera stays off, as the friends
    // page's "More" menu).
    let mut calls = Vec::new();
    if target.friend()
        && let Some(voice) = start_voice_call(app, &target)
        && let MenuItemKind::Action(start) = &voice.kind
    {
        let video = MenuItem::action("start-video-call", "Start video call", start.clone());
        calls.push(voice);
        calls.push(video);
    }
    let copies = vec![
        MenuItem::action(
            "copy-username",
            "Copy username",
            UserAction::CopyUsername(user_id),
        ),
        copy_user_id(user_id),
    ];
    let remove = if !target.me && target.friend() {
        vec![
            friend_row(
                "remove-friend",
                "Remove friend",
                FriendAction::Remove(user_id),
            )
            .with_danger(),
        ]
    } else {
        Vec::new()
    };
    let block = if target.me || target.system() {
        Vec::new()
    } else {
        vec![block_row(user_id, target.blocked())]
    };
    MenuModel {
        groups: vec![switch, calls, copies, remove, block],
    }
}

/// The menu of the profile's "Add role" button (`AddRoleButton` → `ManageRolesMenuContent`,
/// `RoleManagement.tsx`; #217): every role but @everyone, highest first, as checkboxes that
/// send [`MemberAction::ToggleRole`] (the menu stays open, `closeOnChange={false}`), faded
/// where the user may not manage the role. A guild without roles has the one row "No roles
/// yet. Add roles in Community settings > Roles", which opens that tab. Empty without
/// MANAGE_ROLES or for a member the client does not know.
#[must_use]
pub fn manage_roles(app: &App, guild_id: Snowflake, user_id: Snowflake) -> MenuModel {
    let known = app
        .guilds
        .by_id
        .get(&guild_id)
        .is_some_and(|record| record.members.contains_key(&user_id));
    let manage = app.session.user().is_some_and(|me| {
        app.guilds
            .guild_permissions(me.id, guild_id)
            .contains(Permissions::MANAGE_ROLES)
    });
    if !known || !manage {
        return MenuModel::default();
    }
    let checks = members::roles_menu(app, guild_id, user_id);
    let rows = if checks.is_empty() {
        vec![MenuItem::action(
            "open-roles-settings",
            format!(
                "{NO_ROLES_YET} {} > Roles",
                super::guild::COMMUNITY_SETTINGS
            ),
            UserAction::Admin(AdminAction::OpenGuildSettings {
                guild_id,
                tab: Some(crate::admin::GuildTab::Roles),
            }),
        )]
    } else {
        checks
            .into_iter()
            .map(|check| MenuItem {
                id: format!("role-{}", check.role).into(),
                label: check.name,
                kind: if check.enabled {
                    MenuItemKind::Toggle {
                        checked: check.checked,
                        action: member_action(MemberAction::ToggleRole {
                            guild_id,
                            user_id,
                            role_id: check.role,
                        }),
                    }
                } else {
                    MenuItemKind::DisabledToggle {
                        checked: check.checked,
                    }
                },
                danger: false,
                hint: None,
            })
            .collect()
    };
    MenuModel { groups: vec![rows] }
}

/// The signed-in member's configured self-assignable role sections.
#[must_use]
pub fn self_assignable_roles(app: &App, guild_id: Snowflake, user_id: Snowflake) -> MenuModel {
    let sections = members::self_assignable_roles_menu(app, guild_id, user_id);
    let groups = sections
        .into_iter()
        .map(|choices| {
            let mut rows = Vec::new();
            if let Some(content) = choices.first().map(|choice| &choice.content)
                && !content.trim().is_empty()
            {
                rows.push(MenuItem {
                    id: format!("self-role-section-{}", choices[0].section_id).into(),
                    label: content.clone(),
                    kind: MenuItemKind::Disabled,
                    danger: false,
                    hint: None,
                });
            }
            rows.extend(choices.into_iter().map(|choice| MenuItem {
                id: format!("role-{}", choice.role).into(),
                label: choice.name,
                kind: if choice.enabled {
                    MenuItemKind::Toggle {
                        checked: choice.checked,
                        action: UserAction::Admin(AdminAction::Member(
                            MemberAction::ToggleSelfAssignableRole { guild_id, role_id: choice.role },
                        )),
                    }
                } else {
                    MenuItemKind::DisabledToggle { checked: choice.checked }
                },
                danger: false,
                hint: (!choice.description.is_empty()).then_some(choice.description),
            }));
            rows
        })
        .collect();
    MenuModel { groups }
}

/// The start of the add-role menu's row in a guild without roles
/// (`NO_ROLES_YET_ADD_ROLES_IN_DESCRIPTOR`).
const NO_ROLES_YET: &str = "No roles yet. Add roles in";

/// "Roles ▸" (`ManageRolesMenuItem`). With MANAGE_ROLES ([`perms::ModerationCaps::roles`]):
/// every role but @everyone, highest first, as checkboxes ([`members::roles_menu`]), each
/// sending [`MemberAction::ToggleRole`] at once, and faded where the user may not manage
/// the role. Without it: the member's own roles, highest first, read-only. `None` for a
/// member the client does not know, or when the list would be empty.
fn roles(app: &App, guild_id: Snowflake, user_id: Snowflake) -> Option<MenuItem> {
    let record = app.guilds.by_id.get(&guild_id)?;
    let member = record.members.get(&user_id)?;
    let items: Vec<MenuItem> = if perms::moderation_caps(app, guild_id, user_id).roles {
        members::roles_menu(app, guild_id, user_id)
            .into_iter()
            .map(|check| MenuItem {
                id: format!("role-{}", check.role).into(),
                label: check.name,
                kind: if check.enabled {
                    MenuItemKind::Toggle {
                        checked: check.checked,
                        action: member_action(MemberAction::ToggleRole {
                            guild_id,
                            user_id,
                            role_id: check.role,
                        }),
                    }
                } else {
                    MenuItemKind::DisabledToggle {
                        checked: check.checked,
                    }
                },
                danger: false,
                hint: None,
            })
            .collect()
    } else {
        let mut roles: Vec<_> = record
            .roles
            .values()
            .filter(|role| role.id != guild_id && member.roles.contains(&role.id))
            .collect();
        roles.sort_by(|a, b| b.position.cmp(&a.position).then(a.id.cmp(&b.id)));
        roles
            .into_iter()
            .map(|role| MenuItem {
                id: format!("role-{}", role.id).into(),
                label: role.name.clone(),
                kind: MenuItemKind::Disabled,
                danger: false,
                hint: None,
            })
            .collect()
    };
    if items.is_empty() {
        return None;
    }
    Some(MenuItem {
        id: MenuItemId::ROLES,
        label: "Roles".to_owned(),
        kind: MenuItemKind::Submenu {
            items,
            on_press: None,
        },
        danger: false,
        hint: None,
    })
}
