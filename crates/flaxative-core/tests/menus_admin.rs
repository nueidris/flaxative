//! The administration rows of the menus (Server administration plan, Task 20; spec §3.1
//! rows 36, 59–61, 63–68, §3.5, §7): "Edit channel", "Duplicate channel", "Delete channel",
//! "Edit category", "Delete category", "Community settings ▸", "Change nickname",
//! "Transfer ownership", "Timeout" / "Remove timeout", "Kick member", "Ban member" and the
//! "Roles ▸" checkboxes (#640), each in the original's group and position and only with
//! its permission.
//!
//! The original: `AM/items/ChannelMenuData.tsx:561-617` (the manage and destructive groups),
//! `AM/items/CategoryMenuData.tsx:291-310` with `AM/CategoryContextMenu.tsx` (the mute row
//! last), `AM/items/GuildMenuData.tsx:131-138,355-385` (the settings submenu in the quick
//! actions), `AM/GuildMemberContextMenu.tsx:93-375` (groups 2, 5 and 6) and
//! `AM/items/GuildMemberMenuItems.tsx` (`ManageRolesMenuItem`).

use flaxative_core::admin::{AdminAction, ChannelAdminAction, ChannelTab, GuildTab, MemberAction};
use flaxative_core::menus::{self, MenuItem, MenuItemId, MenuItemKind, MenuModel, UserMenuContext};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::{
    GatewayEvent, GuildReadyData, LoginResponse, Permissions, ReadyPayload, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user (Charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test community and its owner when the user is not.
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);

/// The user's role, position 2: what the actor may do.
const MY_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// Position 3: above the user's.
const ABOVE: Snowflake = Snowflake(1_533_500_000_000_000_003);
/// Position 1: below the user's.
const BELOW: Snowflake = Snowflake(1_533_771_692_336_222_211);
/// Position 1, with ADMINISTRATOR.
const ADMINS: Snowflake = Snowflake(1_533_771_692_336_222_212);

/// Members: higher and lower than the user, an administrator below the user, a bot, one
/// timed out until an hour after [`NOW`].
const T_HIGHER: Snowflake = Snowflake(1_533_600_000_000_000_001);
const T_LOWER: Snowflake = Snowflake(1_533_600_000_000_000_002);
const T_ADMIN: Snowflake = Snowflake(1_533_600_000_000_000_003);
const T_BOT: Snowflake = Snowflake(1_533_600_000_000_000_004);
const T_TIMED_OUT: Snowflake = Snowflake(1_533_600_000_000_000_005);

/// The channels: a category, a text channel in it, a voice channel and a forum.
const CATEGORY: Snowflake = Snowflake(1_533_700_000_000_000_001);
const TEXT: Snowflake = Snowflake(1_533_700_000_000_000_002);
const VOICE: Snowflake = Snowflake(1_533_700_000_000_000_003);
const FORUM: Snowflake = Snowflake(1_533_700_000_000_000_004);

const NOW: &str = "2026-11-15T12:00:00.000Z";

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

/// Who the user is in the test community.
#[derive(Clone, Copy, Debug)]
enum Actor {
    /// The owner, without roles.
    Owner,
    /// A role with these permissions, at position 2.
    Role(Permissions),
}

/// The moderator of the tables: every moderation permission.
fn moderator() -> Actor {
    Actor::Role(
        Permissions::MANAGE_ROLES
            | Permissions::MANAGE_NICKNAMES
            | Permissions::CHANGE_NICKNAME
            | Permissions::KICK_MEMBERS
            | Permissions::BAN_MEMBERS
            | Permissions::MODERATE_MEMBERS,
    )
}

/// A plain member: their own nickname only.
fn member() -> Actor {
    Actor::Role(Permissions::CHANGE_NICKNAME)
}

fn role(id: Snowflake, name: &str, position: i32, permissions: Permissions) -> Value {
    json!({
        "id": id.0.to_string(),
        "name": name,
        "color": (id.0 % 1000) as u32,
        "position": position,
        "hoist_position": null,
        "permissions": permissions.bits().to_string(),
        "hoist": false,
        "mentionable": false,
        "icon": null,
        "unicode_emoji": null
    })
}

fn member_json(id: Snowflake, roles: &[Snowflake], bot: bool, timed_out: bool) -> Value {
    json!({
        "user": {
            "id": id.0.to_string(),
            "username": format!("user{}", id.0 % 1000),
            "discriminator": "0000",
            "global_name": null,
            "avatar": null,
            "avatar_color": null,
            "bot": bot,
            "system": false,
            "flags": 0
        },
        "nick": null,
        "avatar": null,
        "roles": roles.iter().map(|role| role.0.to_string()).collect::<Vec<_>>(),
        "joined_at": "2026-10-02T18:04:11.000Z",
        "mute": false,
        "deaf": false,
        "communication_disabled_until": if timed_out {
            json!("2026-11-15T13:00:00.000Z")
        } else {
            Value::Null
        }
    })
}

fn channel(
    id: Snowflake,
    kind: u16,
    name: &str,
    position: i32,
    parent: Option<Snowflake>,
) -> Value {
    json!({
        "id": id.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": name,
        "type": kind,
        "position": position,
        "parent_id": parent.map(|id| id.0.to_string()),
        "permission_overwrites": [],
        "nsfw": false
    })
}

fn snapshot(actor: Actor) -> GuildReadyData {
    let (owner, my_roles, permissions): (Snowflake, &[Snowflake], Permissions) = match actor {
        Actor::Owner => (ME, &[], Permissions::empty()),
        Actor::Role(permissions) => (OWNER, &[MY_ROLE], permissions),
    };
    let mut properties = frame(include_str!(
        "../../../fixtures/gateway/guild_update_admin.json"
    ));
    properties["id"] = json!(GUILD.0.to_string());
    properties["owner_id"] = json!(owner.0.to_string());
    properties["features"] = json!([]);
    let everyone = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES | Permissions::CONNECT;
    serde_json::from_value(json!({
        "id": GUILD.0.to_string(),
        "properties": properties,
        "roles": [
            role(GUILD, "@everyone", 0, everyone),
            role(MY_ROLE, "Moderators", 2, permissions),
            role(ABOVE, "Admins", 3, Permissions::empty()),
            role(BELOW, "Members", 1, Permissions::empty()),
            role(ADMINS, "Helpers", 1, Permissions::ADMINISTRATOR),
        ],
        "members": [
            member_json(ME, my_roles, false, false),
            member_json(OWNER, &[], false, false),
            member_json(T_HIGHER, &[ABOVE], false, false),
            member_json(T_LOWER, &[BELOW], false, false),
            member_json(T_ADMIN, &[ADMINS], false, false),
            member_json(T_BOT, &[BELOW], true, false),
            member_json(T_TIMED_OUT, &[BELOW], false, true),
        ],
        "channels": [
            channel(CATEGORY, 4, "Text", 0, None),
            channel(TEXT, 0, "general", 1, Some(CATEGORY)),
            channel(VOICE, 2, "Lounge", 2, Some(CATEGORY)),
            channel(FORUM, 15, "ideas", 3, None),
        ],
        "member_count": 7
    }))
    .expect("guild snapshot")
}

fn app_as(actor: Actor) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.notif_settings
        .set_clock(Clock::Fixed(NOW.parse().expect("timestamp")));
    let ready: ReadyPayload = serde_json::from_value(frame(READY)).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        snapshot(actor),
    ))));
    app
}

/// Every row id of `menu`, groups separated by `|`.
fn ids(menu: &MenuModel) -> String {
    menu.groups
        .iter()
        .filter(|group| !group.is_empty())
        .map(|group| {
            group
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// The ids of `menu` that are administration rows, in order.
fn admin_ids(menu: &MenuModel) -> Vec<&str> {
    menu.groups
        .iter()
        .flatten()
        .filter(|item| MenuItemId::ADMIN_ROWS.contains(&item.id))
        .map(|item| item.id.as_str())
        .collect()
}

fn find<'a>(menu: &'a MenuModel, id: &MenuItemId) -> &'a MenuItem {
    menu.groups
        .iter()
        .flatten()
        .find(|item| item.id == *id)
        .unwrap_or_else(|| panic!("no row {} in {}", id.as_str(), ids(menu)))
}

fn action(item: &MenuItem) -> &UserAction {
    match &item.kind {
        MenuItemKind::Action(action) => action,
        other => panic!("{} is not an action row: {other:?}", item.id.as_str()),
    }
}

fn in_guild(user_id: Snowflake) -> UserMenuContext {
    UserMenuContext {
        user_id,
        guild_id: Some(GUILD),
        channel_id: None,
        message: None,
    }
}

#[test]
fn channel_menu_admin_rows() {
    let manage = Actor::Role(Permissions::MANAGE_CHANNELS);
    let rtc = Actor::Role(Permissions::UPDATE_RTC_REGION);
    let none = Actor::Role(Permissions::empty());
    // (who, channel, the administration rows of its menu)
    let table: [(&str, Actor, Snowflake, &[&str]); 16] = [
        (
            "manage",
            manage,
            TEXT,
            &["edit-channel", "duplicate-channel", "delete-channel"],
        ),
        (
            "manage",
            manage,
            VOICE,
            &["edit-channel", "duplicate-channel", "delete-channel"],
        ),
        (
            "manage",
            manage,
            CATEGORY,
            &["edit-category", "delete-category"],
        ),
        // A forum's settings have only the Permissions tab (MANAGE_ROLES) until sub-project
        // 10; threads are not active here, so it cannot be duplicated either.
        ("manage", manage, FORUM, &["delete-channel"]),
        ("rtc only", rtc, TEXT, &[]),
        // UPDATE_RTC_REGION opens a voice channel's Overview (the region alone).
        ("rtc only", rtc, VOICE, &["edit-channel"]),
        ("rtc only", rtc, CATEGORY, &[]),
        ("rtc only", rtc, FORUM, &[]),
        ("none", none, TEXT, &[]),
        ("none", none, VOICE, &[]),
        ("none", none, CATEGORY, &[]),
        ("none", none, FORUM, &[]),
        (
            "owner",
            Actor::Owner,
            TEXT,
            &["edit-channel", "duplicate-channel", "delete-channel"],
        ),
        (
            "owner",
            Actor::Owner,
            VOICE,
            &["edit-channel", "duplicate-channel", "delete-channel"],
        ),
        (
            "owner",
            Actor::Owner,
            CATEGORY,
            &["edit-category", "delete-category"],
        ),
        (
            "owner",
            Actor::Owner,
            FORUM,
            &["edit-channel", "delete-channel"],
        ),
    ];
    for (who, actor, channel_id, expected) in table {
        let app = app_as(actor);
        let menu = if channel_id == CATEGORY {
            menus::category(&app, channel_id)
        } else {
            menus::channel(&app, channel_id)
        };
        assert_eq!(admin_ids(&menu), expected, "{who} on {channel_id}");
    }

    // Labels, danger and actions.
    let app = app_as(manage);
    let text = menus::channel(&app, TEXT);
    let edit = find(&text, &MenuItemId::EDIT_CHANNEL);
    assert_eq!((edit.label.as_str(), edit.danger), ("Edit channel", false));
    assert!(matches!(
        action(edit),
        UserAction::Admin(AdminAction::OpenChannelSettings { channel_id, tab: None })
            if *channel_id == TEXT
    ));
    let duplicate = find(&text, &MenuItemId::DUPLICATE_CHANNEL);
    assert_eq!(
        (duplicate.label.as_str(), duplicate.danger),
        ("Duplicate channel", false)
    );
    assert!(matches!(
        action(duplicate),
        UserAction::Admin(AdminAction::Channel(ChannelAdminAction::OpenDuplicate { channel_id }))
            if *channel_id == TEXT
    ));
    let delete = find(&text, &MenuItemId::DELETE_CHANNEL);
    assert_eq!(
        (delete.label.as_str(), delete.danger),
        ("Delete channel", true)
    );
    assert!(matches!(
        action(delete),
        UserAction::Admin(AdminAction::Channel(ChannelAdminAction::Delete {
            channel_id,
            confirmed: false
        })) if *channel_id == TEXT
    ));

    let category = menus::category(&app, CATEGORY);
    let edit = find(&category, &MenuItemId::EDIT_CATEGORY);
    assert_eq!((edit.label.as_str(), edit.danger), ("Edit category", false));
    assert!(matches!(
        action(edit),
        UserAction::Admin(AdminAction::OpenChannelSettings { channel_id, tab: None })
            if *channel_id == CATEGORY
    ));
    let delete = find(&category, &MenuItemId::DELETE_CATEGORY);
    assert_eq!(
        (delete.label.as_str(), delete.danger),
        ("Delete category", true)
    );
    assert!(matches!(
        action(delete),
        UserAction::Admin(AdminAction::Channel(ChannelAdminAction::Delete {
            channel_id,
            confirmed: false
        })) if *channel_id == CATEGORY
    ));
    // The settings the row opens are the ones `channel_tabs` allows.
    assert_eq!(
        flaxative_core::admin::perms::channel_tabs(&app_as(rtc), VOICE),
        [ChannelTab::Overview]
    );
}

#[test]
fn duplicate_row_with_shift_skips_the_modal() {
    let app = app_as(Actor::Owner);
    let row = action(find(
        &menus::channel(&app, TEXT),
        &MenuItemId::DUPLICATE_CHANNEL,
    ))
    .clone();
    // Without Shift: the modal.
    assert!(matches!(
        menus::with_shift(&app, row.clone(), false),
        UserAction::Admin(AdminAction::Channel(ChannelAdminAction::OpenDuplicate { channel_id }))
            if channel_id == TEXT
    ));
    // With Shift: the copy at once, under the source's name (`handleDuplicateChannel`).
    assert!(matches!(
        menus::with_shift(&app, row, true),
        UserAction::Admin(AdminAction::Channel(ChannelAdminAction::Duplicate { channel_id, name }))
            if channel_id == TEXT && name == "general"
    ));
    // Any other row is left alone.
    let edit = action(find(&menus::channel(&app, TEXT), &MenuItemId::EDIT_CHANNEL)).clone();
    assert!(matches!(
        menus::with_shift(&app, edit, true),
        UserAction::Admin(AdminAction::OpenChannelSettings { .. })
    ));
}

#[test]
fn guild_menu_settings_submenu() {
    let table: [(&str, Actor, Option<&[GuildTab]>); 6] = [
        (
            "owner",
            Actor::Owner,
            Some(&[
                GuildTab::Overview,
                GuildTab::Roles,
                GuildTab::Moderation,
                GuildTab::Soundboard,
                GuildTab::Members,
                GuildTab::Invites,
                GuildTab::Bans,
            ]),
        ),
        (
            "manage guild",
            Actor::Role(Permissions::MANAGE_GUILD),
            Some(&[
                GuildTab::Overview,
                GuildTab::Moderation,
                GuildTab::Members,
                GuildTab::Invites,
            ]),
        ),
        (
            "manage roles",
            Actor::Role(Permissions::MANAGE_ROLES),
            Some(&[GuildTab::Roles]),
        ),
        (
            "ban members",
            Actor::Role(Permissions::BAN_MEMBERS),
            Some(&[GuildTab::Bans]),
        ),
        // The tabs sub-project 10 builds give no row.
        (
            "audit log and webhooks only",
            Actor::Role(Permissions::VIEW_AUDIT_LOG | Permissions::MANAGE_WEBHOOKS),
            None,
        ),
        ("none", Actor::Role(Permissions::empty()), None),
    ];
    for (who, actor, expected) in table {
        let app = app_as(actor);
        let menu = menus::guild(&app, GUILD);
        let row = menu
            .groups
            .iter()
            .flatten()
            .find(|item| item.id == MenuItemId::COMMUNITY_SETTINGS);
        let Some(tabs) = expected else {
            assert!(row.is_none(), "{who}: {}", ids(&menu));
            continue;
        };
        let row = row.unwrap_or_else(|| panic!("{who}: no row in {}", ids(&menu)));
        assert_eq!(row.label, "Community settings", "{who}");
        assert!(!row.danger);
        let MenuItemKind::Submenu { items, on_press } = &row.kind else {
            panic!("{who}: not a submenu");
        };
        // The row itself opens the first tab the user may open.
        assert!(matches!(
            on_press,
            Some(UserAction::Admin(AdminAction::OpenGuildSettings { guild_id, tab: None }))
                if *guild_id == GUILD
        ));
        let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
        let expected_labels: Vec<&str> = tabs.iter().map(|tab| tab.label()).collect();
        assert_eq!(labels, expected_labels, "{who}");
        for (item, tab) in items.iter().zip(tabs.iter()) {
            assert_eq!(
                item.id.as_str(),
                format!("community-settings-{}", tab.label().to_lowercase()),
                "{who}"
            );
            assert!(matches!(
                action(item),
                UserAction::Admin(AdminAction::OpenGuildSettings { guild_id, tab: Some(open) })
                    if *guild_id == GUILD && open == tab
            ));
        }
        // And it is the list `settings_tabs` gives.
        assert_eq!(
            flaxative_core::admin::perms::settings_tabs(&app, GUILD),
            tabs,
            "{who}"
        );
    }
}

#[test]
fn user_menu_moderation_rows() {
    let owner = Actor::Owner;
    // (who, target, the administration rows, without "Roles ▸")
    let table: [(&str, Actor, Snowflake, &str); 21] = [
        ("owner", owner, ME, "change-nickname"),
        (
            "owner",
            owner,
            OWNER,
            "change-nickname transfer-ownership timeout-member kick-member ban-member",
        ),
        (
            "owner",
            owner,
            T_HIGHER,
            "change-nickname transfer-ownership timeout-member kick-member ban-member",
        ),
        (
            "owner",
            owner,
            T_LOWER,
            "change-nickname transfer-ownership timeout-member kick-member ban-member",
        ),
        // An administrator cannot be timed out (`canTimeout`: target not an administrator).
        (
            "owner",
            owner,
            T_ADMIN,
            "change-nickname transfer-ownership kick-member ban-member",
        ),
        // Ownership never goes to a bot.
        (
            "owner",
            owner,
            T_BOT,
            "change-nickname timeout-member kick-member ban-member",
        ),
        (
            "owner",
            owner,
            T_TIMED_OUT,
            "change-nickname transfer-ownership remove-timeout kick-member ban-member",
        ),
        ("moderator", moderator(), ME, "change-nickname"),
        // Nobody manages the owner, nor a member above them.
        ("moderator", moderator(), OWNER, ""),
        ("moderator", moderator(), T_HIGHER, ""),
        (
            "moderator",
            moderator(),
            T_LOWER,
            "change-nickname timeout-member kick-member ban-member",
        ),
        (
            "moderator",
            moderator(),
            T_ADMIN,
            "change-nickname kick-member ban-member",
        ),
        (
            "moderator",
            moderator(),
            T_BOT,
            "change-nickname timeout-member kick-member ban-member",
        ),
        (
            "moderator",
            moderator(),
            T_TIMED_OUT,
            "change-nickname remove-timeout kick-member ban-member",
        ),
        ("member", member(), ME, "change-nickname"),
        ("member", member(), OWNER, ""),
        ("member", member(), T_HIGHER, ""),
        ("member", member(), T_LOWER, ""),
        ("member", member(), T_ADMIN, ""),
        ("member", member(), T_BOT, ""),
        ("member", member(), T_TIMED_OUT, ""),
    ];
    for (who, actor, target, expected) in table {
        let app = app_as(actor);
        let menu = menus::user(&app, in_guild(target));
        let rows: Vec<&str> = admin_ids(&menu)
            .into_iter()
            .filter(|id| *id != "roles")
            .collect();
        assert_eq!(rows.join(" "), expected, "{who} on {target}");
    }

    // A timed-out user cannot change their own nickname.
    let mut app = app_as(member());
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .and_then(|record| record.members.get_mut(&ME))
        .expect("the user's member")
        .communication_disabled_until =
        Some("2026-11-15T12:01:00.000Z".parse().expect("timestamp"));
    assert_eq!(admin_ids(&menus::user(&app, in_guild(ME))), ["roles"]);

    // Labels, danger and actions (`GuildMemberContextMenu.tsx:300-353`).
    let app = app_as(owner);
    let lower = menus::user(&app, in_guild(T_LOWER));
    let rows: Vec<(&str, &str, bool)> = lower
        .groups
        .iter()
        .flatten()
        .filter(|item| MenuItemId::ADMIN_ROWS.contains(&item.id) && item.id != MenuItemId::ROLES)
        .map(|item| (item.id.as_str(), item.label.as_str(), item.danger))
        .collect();
    assert_eq!(
        rows,
        [
            ("change-nickname", "Change nickname", false),
            ("transfer-ownership", "Transfer ownership", true),
            ("timeout-member", "Timeout", true),
            ("kick-member", "Kick member", true),
            ("ban-member", "Ban member", true),
        ]
    );
    // "Remove timeout" is not drawn in red.
    let timed_out = menus::user(&app, in_guild(T_TIMED_OUT));
    let remove = find(&timed_out, &MenuItemId::REMOVE_TIMEOUT);
    assert_eq!(
        (remove.label.as_str(), remove.danger),
        ("Remove timeout", false)
    );
    assert!(matches!(
        action(remove),
        UserAction::Admin(AdminAction::Member(MemberAction::RemoveTimeout {
            guild_id, user_id, confirmed: false
        })) if *guild_id == GUILD && *user_id == T_TIMED_OUT
    ));
    let target = |id: &MenuItemId| action(find(&lower, id)).clone();
    assert!(matches!(
        target(&MenuItemId::CHANGE_NICKNAME),
        UserAction::Admin(AdminAction::Member(MemberAction::OpenNickname { guild_id, user_id }))
            if guild_id == GUILD && user_id == T_LOWER
    ));
    assert!(matches!(
        target(&MenuItemId::TRANSFER_OWNERSHIP),
        UserAction::Admin(AdminAction::Member(MemberAction::OpenTransfer { guild_id, user_id }))
            if guild_id == GUILD && user_id == T_LOWER
    ));
    assert!(matches!(
        target(&MenuItemId::TIMEOUT_MEMBER),
        UserAction::Admin(AdminAction::Member(MemberAction::OpenTimeout { guild_id, user_id }))
            if guild_id == GUILD && user_id == T_LOWER
    ));
    assert!(matches!(
        target(&MenuItemId::KICK_MEMBER),
        UserAction::Admin(AdminAction::Member(MemberAction::Kick { guild_id, user_id, confirmed: false }))
            if guild_id == GUILD && user_id == T_LOWER
    ));
    assert!(matches!(
        target(&MenuItemId::BAN_MEMBER),
        UserAction::Admin(AdminAction::Member(MemberAction::OpenBan { guild_id, user_id }))
            if guild_id == GUILD && user_id == T_LOWER
    ));

    // Outside a guild: none of them.
    let dm = menus::user(
        &app,
        UserMenuContext {
            user_id: T_LOWER,
            guild_id: None,
            channel_id: None,
            message: None,
        },
    );
    assert!(admin_ids(&dm).is_empty(), "{}", ids(&dm));
}

/// The "Roles ▸" rows: `(id, label, checked, enabled)`; `enabled` is `None` for a read-only
/// row.
/// One row of "Roles ▸": `(id, label, checked, enabled)`.
type RoleRow = (String, String, bool, Option<bool>);

fn roles_rows(menu: &MenuModel) -> Option<Vec<RoleRow>> {
    let row = menu
        .groups
        .iter()
        .flatten()
        .find(|item| item.id == MenuItemId::ROLES)?;
    assert_eq!(row.label, "Roles");
    let MenuItemKind::Submenu { items, on_press } = &row.kind else {
        panic!("roles is not a submenu");
    };
    assert!(on_press.is_none());
    Some(
        items
            .iter()
            .map(|item| {
                let (checked, enabled) = match &item.kind {
                    MenuItemKind::Toggle { checked, .. } => (*checked, Some(true)),
                    MenuItemKind::DisabledToggle { checked } => (*checked, Some(false)),
                    MenuItemKind::Disabled => (true, None),
                    other => panic!("unexpected role row {other:?}"),
                };
                (
                    item.id.as_str().to_owned(),
                    item.label.clone(),
                    checked,
                    enabled,
                )
            })
            .collect(),
    )
}

#[test]
fn roles_submenu_checkboxes_vs_read_only() {
    let row = |role: Snowflake, label: &str, checked: bool, enabled: Option<bool>| {
        (format!("role-{role}"), label.to_owned(), checked, enabled)
    };
    // With MANAGE_ROLES: every role but @everyone, highest first, as checkboxes; the ones
    // at or above the user's highest role are disabled (`canManageRole`).
    let app = app_as(moderator());
    let lower = menus::user(&app, in_guild(T_LOWER));
    assert_eq!(
        roles_rows(&lower).expect("a roles submenu"),
        [
            row(ABOVE, "Admins", false, Some(false)),
            row(MY_ROLE, "Moderators", false, Some(false)),
            row(BELOW, "Members", true, Some(true)),
            row(ADMINS, "Helpers", false, Some(true)),
        ]
    );
    // A click sends the toggle at once.
    let toggle = lower
        .groups
        .iter()
        .flatten()
        .find(|item| item.id == MenuItemId::ROLES)
        .and_then(|item| match &item.kind {
            MenuItemKind::Submenu { items, .. } => items
                .iter()
                .find(|item| item.id.as_str() == format!("role-{BELOW}"))
                .cloned(),
            _ => None,
        })
        .expect("the Members row");
    assert!(matches!(
        toggle.kind,
        MenuItemKind::Toggle {
            checked: true,
            action: UserAction::Admin(AdminAction::Member(MemberAction::ToggleRole {
                guild_id, user_id, role_id
            }))
        } if guild_id == GUILD && user_id == T_LOWER && role_id == BELOW
    ));
    // Even a member with no role gets the checkboxes.
    assert_eq!(
        roles_rows(&menus::user(&app, in_guild(OWNER)))
            .expect("a roles submenu")
            .len(),
        4
    );
    // The owner may give every role.
    let app = app_as(Actor::Owner);
    assert!(
        roles_rows(&menus::user(&app, in_guild(T_HIGHER)))
            .expect("a roles submenu")
            .iter()
            .all(|(_, _, _, enabled)| *enabled == Some(true))
    );

    // Without MANAGE_ROLES: the member's own roles, read-only (Daily use's list, #640).
    let app = app_as(member());
    assert_eq!(
        roles_rows(&menus::user(&app, in_guild(T_LOWER))).expect("a read-only list"),
        [row(BELOW, "Members", true, None)]
    );
    // A member without roles has no "Roles ▸" then.
    assert!(roles_rows(&menus::user(&app, in_guild(OWNER))).is_none());
}

#[test]
fn rows_are_in_the_original_groups_and_order() {
    let app = app_as(Actor::Owner);
    // `ChannelMenuData.tsx:429-632` under `ChannelContextMenu.tsx`: the mute row joins the
    // notification group; then "Edit channel" and "Duplicate channel", the copy group, and
    // "Delete channel" last.
    assert_eq!(
        ids(&menus::channel(&app, TEXT)),
        "invite-people copy-channel-link favorite-channel | mute notification-settings \
         | edit-channel duplicate-channel | copy-channel-id | delete-channel"
    );
    assert_eq!(
        ids(&menus::channel(&app, VOICE)),
        "open-chat | invite-people copy-channel-link favorite-channel | mute notification-settings \
         | edit-channel duplicate-channel | copy-channel-id | delete-channel"
    );
    // `CategoryMenuData.tsx:263-339` under `CategoryContextMenu.tsx` (the mute row moved to
    // the end): "Edit category" and "Delete category" before the copy group.
    assert_eq!(
        ids(&menus::category(&app, CATEGORY)),
        "mark-read | toggle-collapse toggle-collapse-all | edit-category delete-category \
         | copy-category-id | mute"
    );
    // `GuildMenuData.tsx:339-401`: "Community settings ▸" after "Invite members", before
    // "Create channel".
    assert_eq!(
        ids(&menus::guild(&app, GUILD)),
        "invite-members community-settings create-channel create-category \
         | notification-settings edit-community-profile | hide-muted-channels \
         | copy-community-id | mute"
    );
    // `GuildMemberContextMenu.tsx:179-372`: "Change nickname" leads group 2; the moderation
    // group after "Block"; "Roles ▸" before "Copy user ID".
    assert_eq!(
        ids(&menus::user(&app, in_guild(T_LOWER))),
        "view-profile message add-note \
         | change-nickname invite-to-community add-friend | block \
         | transfer-ownership timeout-member kick-member ban-member | roles | copy-user-id"
    );
    // Oneself: "Change nickname" alone in group 2; with MANAGE_ROLES, "Roles ▸" too.
    assert_eq!(
        ids(&menus::user(&app, in_guild(ME))),
        "view-profile | change-nickname | roles | copy-user-id"
    );
}

#[test]
fn existing_menu_rows_unchanged_without_permissions() {
    // A member with no administrative permission sees the Daily use menus exactly.
    let app = app_as(Actor::Role(Permissions::empty()));
    assert_eq!(
        ids(&menus::channel(&app, TEXT)),
        "copy-channel-link favorite-channel | mute notification-settings | copy-channel-id"
    );
    assert_eq!(
        ids(&menus::category(&app, CATEGORY)),
        "mark-read | toggle-collapse toggle-collapse-all | copy-category-id | mute"
    );
    assert_eq!(
        ids(&menus::guild(&app, GUILD)),
        "notification-settings edit-community-profile | hide-muted-channels | leave-community \
         | copy-community-id | mute"
    );
    assert_eq!(
        ids(&menus::user(&app, in_guild(T_LOWER))),
        "view-profile message add-note | invite-to-community add-friend | block | roles | copy-user-id"
    );
}
