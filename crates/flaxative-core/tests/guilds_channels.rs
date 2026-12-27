//! The guild and channel reducers and the sidebar selectors (Foundation plan, Task 9), driven
//! only through `App::apply` with the scrubbed fixtures in `fixtures/`.

use flaxative_core::selectors::{SidebarSection, can_view, channel_tree, dm_list, guild_order};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::{ChannelType, GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
const CHANNEL_UPDATE: &str = include_str!("../../../fixtures/gateway/channel_update.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: &str = "1554240000000000002";
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);
const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
const LOUNGE: Snowflake = Snowflake(1_554_247_000_000_000_001);

const VIEW_CHANNEL: &str = "1024";

/// An app that went through the login flow, as `tests/session.rs` does.
fn logged_in_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    assert!(app.session.user().is_some(), "the login fixtures log in");
    app
}

/// `d` of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

/// Feeds one dispatch to the store.
fn dispatch(app: &mut App, t: &str, d: Value) {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    assert!(
        !matches!(event, GatewayEvent::Unknown { .. }),
        "{t} is not a typed dispatch"
    );
    let effects = app.apply(CoreEvent::Gateway(event));
    assert!(
        effects.iter().all(|effect| {
            // The presence of `READY` (Daily use 14, `tests/own_presence.rs`).
            matches!(effect, flaxative_core::Effect::SendGateway(frame)
                if frame.op == fluxer_proto::gateway::Opcode::PresenceUpdate)
                // The app badge (Desktop shell plan, Task 13, `tests/shell_badge.rs`).
                || matches!(effect, flaxative_core::Effect::Shell(
                    flaxative_core::shell::ShellCommand::SetBadge(_)
                ))
        }),
        "{t} emitted {effects:?}"
    );
}

/// A logged-in app that received the `READY` fixture.
fn ready_app() -> App {
    ready_app_with(|_| {})
}

/// A logged-in app that received the `READY` fixture after `edit` changed its payload.
fn ready_app_with(edit: impl FnOnce(&mut Value)) -> App {
    let mut app = logged_in_app();
    let mut d = payload(READY);
    edit(&mut d);
    dispatch(&mut app, "READY", d);
    // `READY` replaces the user of the login answer with the fixture's own.
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// `READY` where Ada owns "Forked", so Charlie's access comes from roles and overwrites.
fn ready_app_not_owner() -> App {
    ready_app_with(|d| d["guilds"][0]["properties"]["owner_id"] = json!(ADA))
}

fn channel_json(id: u64, kind: u16, position: i32, parent: Option<Snowflake>) -> Value {
    json!({
        "id": id.to_string(),
        "guild_id": FORKED.0.to_string(),
        "name": format!("c{id}"),
        "type": kind,
        "position": position,
        "parent_id": parent.map(|parent| parent.0.to_string()),
        "permission_overwrites": [],
    })
}

/// The tree as `(category id, channel ids)` rows.
fn tree_ids(sections: &[SidebarSection]) -> Vec<(Option<Snowflake>, Vec<Snowflake>)> {
    sections
        .iter()
        .map(|section| {
            (
                section.category.as_ref().map(|category| category.id),
                section.channels.iter().map(|channel| channel.id).collect(),
            )
        })
        .collect()
}

/// Sets Charlie's roles in "Forked".
fn set_charlie_roles(app: &mut App, roles: &[Snowflake]) {
    let roles: Vec<String> = roles.iter().map(|role| role.0.to_string()).collect();
    dispatch(
        app,
        "GUILD_MEMBER_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "user": {"id": CHARLIE.0.to_string(), "username": "charlie", "discriminator": "0000"},
            "roles": roles,
            "joined_at": "2026-10-02T18:04:11.000Z",
        }),
    );
}

/// Replaces the overwrites of #staff, keeping the fixture's two role overwrites first.
fn set_staff_member_overwrite(app: &mut App, allow: &str, deny: &str) {
    let mut staff = channel_json(STAFF.0, 0, 3, None);
    staff["permission_overwrites"] = json!([
        {"id": FORKED.0.to_string(), "type": 0, "allow": "0", "deny": VIEW_CHANNEL},
        {"id": MODERATORS.0.to_string(), "type": 0, "allow": VIEW_CHANNEL, "deny": "0"},
        {"id": CHARLIE.0.to_string(), "type": 1, "allow": allow, "deny": deny},
    ]);
    dispatch(app, "CHANNEL_UPDATE", staff);
}

fn staff(app: &App) -> &fluxer_proto::Channel {
    app.channels.by_id.get(&STAFF).expect("#staff is stored")
}

#[test]
fn ready_populates_guilds_channels_and_dms() {
    let app = ready_app();

    assert_eq!(app.guilds.by_id.len(), 2);
    let forked = &app.guilds.by_id[&FORKED];
    assert_eq!(forked.guild.name, "Forked");
    assert_eq!(forked.guild.owner_id, CHARLIE);
    assert!(!forked.unavailable);
    assert_eq!(forked.member_count, 3);
    assert_eq!(
        forked.roles.keys().copied().collect::<Vec<_>>(),
        [FORKED, MODERATORS]
    );
    assert_eq!(
        forked.channels.iter().copied().collect::<Vec<_>>(),
        [LOBBY, GENERAL, NEWS, HANGOUT, STAFF]
    );
    assert_eq!(forked.members.len(), 3);
    assert_eq!(forked.members[&CHARLIE].roles, [MODERATORS]);

    // A guild the server could not load is `{id, unavailable}` and still gets a record.
    let second = &app.guilds.by_id[&SECOND];
    assert!(second.unavailable);
    assert!(second.channels.is_empty());

    // Guild channels, DMs and the account's Personal Notes share one map.
    assert_eq!(app.channels.by_id.len(), 7);
    assert_eq!(app.channels.by_id[&GENERAL].guild_id, Some(FORKED));
    assert_eq!(
        app.channels.by_id[&GENERAL].name.as_deref(),
        Some("general")
    );
    let dm = &app.channels.by_id[&DM_ADA];
    assert_eq!(dm.r#type, ChannelType::Dm);
    assert_eq!(dm.guild_id, None);
    assert_eq!(dm.recipients[0].username, "ada");

    let dms: Vec<Snowflake> = dm_list(&app).iter().map(|channel| channel.id).collect();
    assert_eq!(dms, [DM_ADA]);
}

#[test]
fn a_second_ready_replaces_the_first() {
    let mut app = ready_app();
    let mut d = payload(READY);
    d["guilds"] = json!([{"id": SECOND.0.to_string(), "unavailable": true}]);
    d["private_channels"] = json!([]);
    dispatch(&mut app, "READY", d);

    assert_eq!(
        app.guilds.by_id.keys().copied().collect::<Vec<_>>(),
        [SECOND]
    );
    assert_eq!(
        app.channels.by_id.keys().copied().collect::<Vec<_>>(),
        [CHARLIE],
        "only the account's Personal Notes"
    );
}

#[test]
fn guild_channels_without_guild_id_get_it_from_the_guild() {
    let app = ready_app_with(|d| {
        d["guilds"][0]["channels"][1]
            .as_object_mut()
            .expect("channel object")
            .remove("guild_id");
    });
    assert_eq!(app.channels.by_id[&GENERAL].guild_id, Some(FORKED));
    assert!(dm_list(&app).iter().all(|channel| channel.id != GENERAL));
}

#[test]
fn channel_tree_groups_by_category_and_sorts() {
    let mut app = ready_app();

    // Charlie owns the guild: #staff (no category) comes first, then the "Lobby" category
    // with text and announcement channels before the voice channel.
    assert_eq!(
        tree_ids(&channel_tree(&app, FORKED)),
        [
            (None, vec![STAFF]),
            (Some(LOBBY), vec![GENERAL, NEWS, HANGOUT]),
        ]
    );

    // A voice channel with the lowest position still sorts after the text channels.
    let early_voice = 1_554_248_000_000_000_001;
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        channel_json(early_voice, 2, 0, Some(LOBBY)),
    );
    // Same position as #news: the lower id wins.
    let before_news = 1_554_245_923_565_993_000;
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        channel_json(before_news, 0, 1, Some(LOBBY)),
    );
    // A forum sorts with the text channels.
    let forum = 1_554_248_000_000_000_002;
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        channel_json(forum, 15, 5, Some(LOBBY)),
    );
    // A second category placed before "Lobby" (same position 0, lower id) and an empty one.
    let first_category = 1_554_245_919_271_026_000;
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        channel_json(first_category, 4, 0, None),
    );
    let in_first = 1_554_248_000_000_000_003;
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        channel_json(in_first, 0, 9, Some(Snowflake(first_category))),
    );
    let empty_category = 1_554_248_000_000_000_004;
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        channel_json(empty_category, 4, 7, None),
    );
    // A channel whose category does not exist is listed without one.
    let orphan = 1_554_248_000_000_000_005;
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        channel_json(orphan, 0, 1, Some(Snowflake(42))),
    );
    // Threads are not sidebar rows.
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        channel_json(1_554_248_000_000_000_006, 11, 0, Some(GENERAL)),
    );

    let tree = channel_tree(&app, FORKED);
    assert_eq!(
        tree_ids(&tree),
        [
            (None, vec![Snowflake(orphan), STAFF]),
            (Some(Snowflake(first_category)), vec![Snowflake(in_first)]),
            (
                Some(LOBBY),
                vec![
                    GENERAL,
                    Snowflake(before_news),
                    NEWS,
                    Snowflake(forum),
                    Snowflake(early_voice),
                    HANGOUT,
                ]
            ),
            (Some(Snowflake(empty_category)), vec![]),
        ]
    );
    assert_eq!(
        tree[2].category.as_ref().and_then(|c| c.name.as_deref()),
        Some("Lobby")
    );

    // Unknown guilds have no tree.
    assert!(channel_tree(&app, Snowflake(7)).is_empty());
}

#[test]
fn channel_tree_hides_channels_the_user_cannot_view() {
    let mut app = ready_app_not_owner();
    set_charlie_roles(&mut app, &[]);

    assert_eq!(
        tree_ids(&channel_tree(&app, FORKED)),
        [(Some(LOBBY), vec![GENERAL, NEWS, HANGOUT])]
    );

    // A category the member may view is listed even when all its channels are hidden...
    let category = 1_554_248_000_000_000_010;
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        channel_json(category, 4, 9, None),
    );
    let mut hidden = channel_json(1_554_248_000_000_000_011, 0, 0, Some(Snowflake(category)));
    hidden["permission_overwrites"] =
        json!([{"id": FORKED.0.to_string(), "type": 0, "allow": "0", "deny": VIEW_CHANNEL}]);
    dispatch(&mut app, "CHANNEL_CREATE", hidden);
    // ... but a category the member is denied, with nothing visible in it, is not.
    let mut denied_category = channel_json(1_554_248_000_000_000_012, 4, 10, None);
    denied_category["permission_overwrites"] =
        json!([{"id": FORKED.0.to_string(), "type": 0, "allow": "0", "deny": VIEW_CHANNEL}]);
    dispatch(&mut app, "CHANNEL_CREATE", denied_category);

    assert_eq!(
        tree_ids(&channel_tree(&app, FORKED)),
        [
            (Some(LOBBY), vec![GENERAL, NEWS, HANGOUT]),
            (Some(Snowflake(category)), vec![]),
        ]
    );
}

#[test]
fn guild_order_uses_folders_on_ready_and_settings_updates() {
    let mut app = ready_app_with(|d| {
        d["user_settings"]["guild_folders"] = json!([
            {"id": -1, "guild_ids": ["invalid", "999"]},
            {"id": 7, "name": "Workshop", "color": 1234, "guild_ids": [FORKED.0.to_string(), FORKED.0.to_string()]},
            {"id": -1, "guild_ids": [SECOND.0.to_string()]}
        ]);
    });
    let sections = flaxative_core::selectors::sidebar::guild_sections(&app);
    let [folder] = sections.as_slice() else {
        panic!("stale and unavailable members should be skipped: {sections:?}");
    };
    assert_eq!(folder.id, Some(7));
    assert_eq!(folder.name.as_deref(), Some("Workshop"));
    assert_eq!(folder.color, Some(1234));
    assert_eq!(folder.guild_ids, [FORKED]);
    // SECOND is an unavailable READY stub.
    assert_eq!(guild_order(&app), [FORKED]);
    let mut guild = payload(GUILD_CREATE);
    guild["id"] = json!(SECOND.0.to_string());
    guild["properties"]["id"] = json!(SECOND.0.to_string());
    guild["properties"]["name"] = json!("Zebra");
    guild["channels"] = json!([]);
    dispatch(&mut app, "GUILD_CREATE", guild);
    assert_eq!(guild_order(&app), [FORKED, SECOND]);
    dispatch(
        &mut app,
        "USER_SETTINGS_UPDATE",
        json!({
            "guild_positions": [FORKED.0.to_string()],
            "guild_folders": [
                {"id": -1, "guild_ids": [SECOND.0.to_string()]},
                {"id": -1, "guild_ids": [FORKED.0.to_string()]}
            ]
        }),
    );
    assert_eq!(guild_order(&app), [SECOND, FORKED]);
    // A duplicate named folder is ignored. This leaves Zebra unplaced,
    // so it must precede the first named folder.
    dispatch(
        &mut app,
        "USER_SETTINGS_UPDATE",
        json!({"guild_folders": [
            {"id": 7, "guild_ids": [FORKED.0.to_string()]},
            {"id": 7, "guild_ids": [SECOND.0.to_string()]}
        ]}),
    );
    assert_eq!(guild_order(&app), [SECOND, FORKED]);
    dispatch(
        &mut app,
        "USER_SETTINGS_UPDATE",
        json!({"guild_folders": []}),
    );
    assert_eq!(guild_order(&app), [SECOND, FORKED]);
}

#[test]
fn guild_order_follows_user_settings_then_joined_at() {
    // Settings only place "Second"; "Forked" (joined 2026-10-02) is not in them, and one id
    // in them is not a guild the user is in.
    let mut app = ready_app_with(|d| {
        d["user_settings"]["guild_positions"] = json!(["999", SECOND.0.to_string()]);
    });
    assert_eq!(guild_order(&app), [SECOND, FORKED]);

    // A guild joined before "Forked" goes between them; one joined after goes last; a guild
    // without a join date goes after those that have one.
    let older = Snowflake(1_554_249_000_000_000_001);
    let newer = Snowflake(1_554_249_000_000_000_002);
    let undated = Snowflake(1_554_249_000_000_000_000);
    for (id, joined_at) in [
        (newer, json!("2026-11-05T00:00:00.000Z")),
        (undated, Value::Null),
        (older, json!("2026-09-01T00:00:00.000Z")),
    ] {
        let mut d = payload(GUILD_CREATE);
        d["id"] = json!(id.0.to_string());
        d["properties"]["id"] = json!(id.0.to_string());
        d["channels"] = json!([]);
        d["joined_at"] = joined_at;
        dispatch(&mut app, "GUILD_CREATE", d);
    }
    assert_eq!(guild_order(&app), [SECOND, older, FORKED, newer, undated]);

    // The order follows a settings change.
    dispatch(
        &mut app,
        "USER_SETTINGS_UPDATE",
        json!({"guild_positions": [newer.0.to_string(), FORKED.0.to_string(), newer.0.to_string()]}),
    );
    assert_eq!(guild_order(&app), [newer, FORKED, older, SECOND, undated]);
}

#[test]
fn can_view_respects_role_and_member_overwrites() {
    // #staff denies VIEW_CHANNEL to @everyone and allows it to Moderators.
    let mut app = ready_app_not_owner();

    // 1. A role overwrite allows what the @everyone overwrite denies.
    assert!(can_view(&app, staff(&app)));

    // 2. Without the role only the @everyone denial applies.
    set_charlie_roles(&mut app, &[]);
    assert!(!can_view(&app, staff(&app)));

    // 3. A member overwrite allows what the role overwrites deny.
    set_staff_member_overwrite(&mut app, VIEW_CHANNEL, "0");
    assert!(can_view(&app, staff(&app)));

    // 4. A member overwrite denies what a role overwrite allows.
    set_charlie_roles(&mut app, &[MODERATORS]);
    set_staff_member_overwrite(&mut app, "0", VIEW_CHANNEL);
    assert!(!can_view(&app, staff(&app)));

    // Channels without overwrites follow the @everyone role, which has VIEW_CHANNEL.
    assert!(can_view(&app, &app.channels.by_id[&GENERAL]));
    // DMs are always visible.
    assert!(can_view(&app, &app.channels.by_id[&DM_ADA]));
}

#[test]
fn can_view_uses_base_role_permissions() {
    // @everyone without VIEW_CHANNEL: nothing is visible to a member without roles...
    let mut app = ready_app_with(|d| {
        d["guilds"][0]["properties"]["owner_id"] = json!(ADA);
        d["guilds"][0]["roles"][0]["permissions"] = json!("0");
        d["guilds"][0]["members"][0]["roles"] = json!([]);
    });
    assert!(!can_view(&app, &app.channels.by_id[&GENERAL]));
    assert!(channel_tree(&app, FORKED).is_empty());

    // ... and a role that grants it makes the channel visible (Moderators has VIEW_CHANNEL).
    set_charlie_roles(&mut app, &[MODERATORS]);
    assert!(can_view(&app, &app.channels.by_id[&GENERAL]));

    // A role the guild does not have grants nothing and does not panic.
    set_charlie_roles(&mut app, &[Snowflake(12_345)]);
    assert!(!can_view(&app, &app.channels.by_id[&GENERAL]));
}

#[test]
fn owner_and_administrator_see_everything() {
    // The owner sees #staff whatever the overwrites say.
    let mut app = ready_app();
    set_charlie_roles(&mut app, &[]);
    set_staff_member_overwrite(&mut app, "0", VIEW_CHANNEL);
    assert!(can_view(&app, staff(&app)));

    // So does a member with ADMINISTRATOR (bit 3) through a role.
    let mut app = ready_app_not_owner();
    set_staff_member_overwrite(&mut app, "0", VIEW_CHANNEL);
    assert!(!can_view(&app, staff(&app)));
    dispatch(
        &mut app,
        "GUILD_ROLE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "role": {"id": MODERATORS.0.to_string(), "name": "Moderators", "permissions": "8"},
        }),
    );
    assert!(can_view(&app, staff(&app)));
}

#[test]
fn can_view_is_false_for_unknown_guilds_and_members() {
    let mut app = ready_app_not_owner();
    let stray = serde_json::from_value(json!({
        "id": "5", "guild_id": "6", "type": 0, "name": "stray",
    }))
    .expect("channel");
    assert!(!can_view(&app, &stray));

    // The user's own member record is missing: only @everyone applies.
    dispatch(
        &mut app,
        "GUILD_MEMBER_REMOVE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "user": {"id": CHARLIE.0.to_string(), "username": "charlie", "discriminator": "0000"},
        }),
    );
    assert!(can_view(&app, &app.channels.by_id[&GENERAL]));
    assert!(!can_view(&app, staff(&app)));
}

#[test]
fn channel_delete_removes_from_tree() {
    let mut app = ready_app();
    // `CHANNEL_DELETE` may carry as little as `{id, type, guild_id}`.
    dispatch(
        &mut app,
        "CHANNEL_DELETE",
        json!({"id": NEWS.0.to_string(), "type": 5, "guild_id": FORKED.0.to_string()}),
    );

    assert!(!app.channels.by_id.contains_key(&NEWS));
    assert!(!app.guilds.by_id[&FORKED].channels.contains(&NEWS));
    assert_eq!(
        tree_ids(&channel_tree(&app, FORKED)),
        [(None, vec![STAFF]), (Some(LOBBY), vec![GENERAL, HANGOUT]),]
    );

    // Deleting a category leaves its channels without one.
    dispatch(
        &mut app,
        "CHANNEL_DELETE",
        json!({"id": LOBBY.0.to_string(), "type": 4}),
    );
    assert!(!app.guilds.by_id[&FORKED].channels.contains(&LOBBY));
    assert_eq!(
        tree_ids(&channel_tree(&app, FORKED)),
        [(None, vec![GENERAL, STAFF, HANGOUT])]
    );

    // Deleting a DM removes it from the DM list; deleting an unknown channel is a no-op.
    dispatch(
        &mut app,
        "CHANNEL_DELETE",
        json!({"id": DM_ADA.0.to_string(), "type": 1}),
    );
    assert!(dm_list(&app).is_empty());
    dispatch(&mut app, "CHANNEL_DELETE", json!({"id": "77", "type": 0}));
}

#[test]
fn channel_create_and_update_are_stored() {
    let mut app = ready_app();
    dispatch(&mut app, "CHANNEL_UPDATE", payload(CHANNEL_UPDATE));
    let general = &app.channels.by_id[&GENERAL];
    assert_eq!(general.name.as_deref(), Some("general-chat"));
    assert_eq!(general.topic.as_deref(), Some("Renamed"));

    // An update that leaves out `last_message_id` does not forget the one already known.
    let mut d = payload(CHANNEL_UPDATE);
    d.as_object_mut().expect("object").remove("last_message_id");
    d["name"] = json!("general-again");
    dispatch(&mut app, "CHANNEL_UPDATE", d);
    let general = &app.channels.by_id[&GENERAL];
    assert_eq!(general.name.as_deref(), Some("general-again"));
    assert_eq!(
        general.last_message_id,
        Some(Snowflake(1_554_250_000_000_000_002))
    );

    // A new group DM shows up in the DM list, above the older DM.
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        json!({"id": "1554251000000000000", "type": 3, "name": "group", "recipients": []}),
    );
    // A DM with messages newer than the group DM's creation goes first.
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        json!({"id": "1554246065299914000", "type": 1, "last_message_id": "1554252000000000000"}),
    );
    let dms: Vec<u64> = dm_list(&app).iter().map(|channel| channel.id.0).collect();
    assert_eq!(
        dms,
        [
            1_554_246_065_299_914_000,
            1_554_251_000_000_000_000,
            DM_ADA.0
        ]
    );

    // A channel of a guild the client does not know is stored but in no guild's set.
    dispatch(
        &mut app,
        "CHANNEL_CREATE",
        json!({"id": "88", "type": 0, "guild_id": "89", "name": "stray"}),
    );
    assert!(app.channels.by_id.contains_key(&Snowflake(88)));
    assert!(dm_list(&app).iter().all(|channel| channel.id.0 != 88));
}

#[test]
fn guild_delete_unavailable_keeps_record_marked() {
    let mut app = ready_app();
    dispatch(
        &mut app,
        "GUILD_DELETE",
        json!({"id": FORKED.0.to_string(), "unavailable": true}),
    );

    let forked = &app.guilds.by_id[&FORKED];
    assert!(forked.unavailable);
    assert_eq!(forked.guild.name, "Forked");
    assert_eq!(forked.channels.len(), 5);
    assert!(app.channels.by_id.contains_key(&GENERAL));
    assert_eq!(guild_order(&app), [FORKED, SECOND]);

    // Without `unavailable` the user left or was removed: the guild and its channels go.
    dispatch(
        &mut app,
        "GUILD_DELETE",
        json!({"id": FORKED.0.to_string()}),
    );
    assert!(!app.guilds.by_id.contains_key(&FORKED));
    let mut left: Vec<Snowflake> = app.channels.by_id.keys().copied().collect();
    left.sort();
    assert_eq!(left, [CHARLIE, DM_ADA], "Personal Notes and the DM");
    assert_eq!(guild_order(&app), [SECOND]);

    // Deleting a guild the client does not know is a no-op.
    dispatch(
        &mut app,
        "GUILD_DELETE",
        json!({"id": "4", "unavailable": true}),
    );
    assert_eq!(app.guilds.by_id.len(), 1);
}

#[test]
fn guild_create_fills_in_an_unavailable_guild() {
    let mut app = ready_app();
    dispatch(&mut app, "GUILD_CREATE", payload(GUILD_CREATE));

    let second = &app.guilds.by_id[&SECOND];
    assert!(!second.unavailable);
    assert_eq!(second.guild.name, "Second Guild");
    assert_eq!(
        second.channels.iter().copied().collect::<Vec<_>>(),
        [LOUNGE]
    );
    assert_eq!(second.roles.len(), 1);
    assert!(second.members.contains_key(&CHARLIE));
    assert_eq!(app.channels.by_id[&LOUNGE].guild_id, Some(SECOND));
    assert_eq!(
        tree_ids(&channel_tree(&app, SECOND)),
        [(None, vec![LOUNGE])]
    );

    // The same guild going away again as a stub keeps what is known about it.
    dispatch(
        &mut app,
        "GUILD_CREATE",
        json!({"id": SECOND.0.to_string(), "unavailable": true}),
    );
    let second = &app.guilds.by_id[&SECOND];
    assert!(second.unavailable);
    assert_eq!(second.guild.name, "Second Guild");
    assert!(app.channels.by_id.contains_key(&LOUNGE));

    // A full `GUILD_CREATE` replaces the channel list: channels it no longer has are dropped.
    let mut d = payload(GUILD_CREATE);
    d["channels"][0]["id"] = json!("1554247000000000002");
    dispatch(&mut app, "GUILD_CREATE", d);
    assert!(!app.channels.by_id.contains_key(&LOUNGE));
    assert!(
        app.channels
            .by_id
            .contains_key(&Snowflake(1_554_247_000_000_000_002))
    );
}

#[test]
fn guild_update_keeps_channels_roles_and_members() {
    let mut app = ready_app();
    dispatch(
        &mut app,
        "GUILD_UPDATE",
        json!({"id": FORKED.0.to_string(), "name": "Forked 2", "owner_id": ADA}),
    );

    let forked = &app.guilds.by_id[&FORKED];
    assert_eq!(forked.guild.name, "Forked 2");
    assert_eq!(forked.guild.owner_id.0.to_string(), ADA);
    assert_eq!(forked.channels.len(), 5);
    assert_eq!(forked.roles.len(), 2);
    assert_eq!(forked.members.len(), 3);
    assert_eq!(forked.member_count, 3);
    // `joined_at` is gateway state the guild object does not repeat.
    assert!(forked.guild.joined_at.is_some());

    // An update for a guild the client does not know is ignored.
    dispatch(
        &mut app,
        "GUILD_UPDATE",
        json!({"id": "4", "name": "Nope", "owner_id": ADA}),
    );
    assert!(!app.guilds.by_id.contains_key(&Snowflake(4)));
}

#[test]
fn role_events_update_the_guild() {
    let mut app = ready_app();
    let guild_id = FORKED.0.to_string();
    dispatch(
        &mut app,
        "GUILD_ROLE_CREATE",
        json!({"guild_id": guild_id, "role": {"id": "500", "name": "Helpers", "position": 2}}),
    );
    assert_eq!(
        app.guilds.by_id[&FORKED].roles[&Snowflake(500)].name,
        "Helpers"
    );

    dispatch(
        &mut app,
        "GUILD_ROLE_UPDATE",
        json!({"guild_id": guild_id, "role": {"id": "500", "name": "Helpers!", "position": 2}}),
    );
    assert_eq!(
        app.guilds.by_id[&FORKED].roles[&Snowflake(500)].name,
        "Helpers!"
    );

    dispatch(
        &mut app,
        "GUILD_ROLE_DELETE",
        json!({"guild_id": guild_id, "role_id": MODERATORS.0.to_string()}),
    );
    let forked = &app.guilds.by_id[&FORKED];
    assert!(!forked.roles.contains_key(&MODERATORS));
    // Members no longer carry the deleted role.
    assert!(forked.members[&CHARLIE].roles.is_empty());

    // Role events for a guild the client does not know are ignored.
    dispatch(
        &mut app,
        "GUILD_ROLE_CREATE",
        json!({"guild_id": "4", "role": {"id": "501", "name": "x"}}),
    );
    dispatch(
        &mut app,
        "GUILD_ROLE_DELETE",
        json!({"guild_id": "4", "role_id": "501"}),
    );
}

#[test]
fn member_events_update_the_guild() {
    let mut app = ready_app();
    let guild_id = FORKED.0.to_string();
    let grace = json!({"id": "600", "username": "grace", "discriminator": "0000"});
    dispatch(
        &mut app,
        "GUILD_MEMBER_ADD",
        json!({"guild_id": guild_id, "user": grace, "joined_at": "2026-11-10T00:00:00.000Z"}),
    );
    let forked = &app.guilds.by_id[&FORKED];
    assert_eq!(
        forked.members[&Snowflake(600)]
            .user
            .full()
            .map(|user| user.username.as_str()),
        Some("grace")
    );
    assert_eq!(forked.member_count, 4);

    dispatch(
        &mut app,
        "GUILD_MEMBER_UPDATE",
        json!({
            "guild_id": guild_id, "user": grace, "nick": "Amazing Grace",
            "joined_at": "2026-11-10T00:00:00.000Z",
        }),
    );
    let forked = &app.guilds.by_id[&FORKED];
    assert_eq!(
        forked.members[&Snowflake(600)].nick.as_deref(),
        Some("Amazing Grace")
    );
    assert_eq!(forked.member_count, 4);

    dispatch(
        &mut app,
        "GUILD_MEMBER_REMOVE",
        json!({"guild_id": guild_id, "user": grace}),
    );
    let forked = &app.guilds.by_id[&FORKED];
    assert!(!forked.members.contains_key(&Snowflake(600)));
    assert_eq!(forked.member_count, 3);

    // Member events for a guild the client does not know are ignored.
    dispatch(
        &mut app,
        "GUILD_MEMBER_ADD",
        json!({"guild_id": "4", "user": grace, "joined_at": "2026-11-10T00:00:00.000Z"}),
    );
    assert_eq!(app.guilds.by_id.len(), 2);
}

#[test]
fn logging_out_forgets_guilds_and_channels() {
    let mut app = ready_app();
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.guilds.by_id.is_empty());
    assert!(app.channels.by_id.is_empty());
    assert!(guild_order(&app).is_empty());
    assert!(dm_list(&app).is_empty());

    // A dispatch that was already on its way does not bring them back.
    let event = GatewayEvent::from_dispatch("READY", payload(READY)).expect("ready");
    assert!(app.apply(CoreEvent::Gateway(event)).is_empty());
    assert!(app.guilds.by_id.is_empty());
    assert!(app.channels.by_id.is_empty());
}

// The server sends `READY.guilds[].members[].user` as `{"id"}` and the users in `READY.users`.

#[test]
fn ready_members_are_named_from_the_users_list() {
    use flaxative_core::selectors::members::display_name;
    let app = ready_app();
    let forked = &app.guilds.by_id[&FORKED];
    assert_eq!(forked.members.len(), 3);
    let ada: Snowflake = ADA.parse().expect("id");
    assert_eq!(display_name(&app, ada, None), "Ada L.");
    assert_eq!(
        display_name(&app, ada, Some(FORKED)),
        "ada",
        "the nick wins"
    );
    assert_eq!(display_name(&app, CHARLIE, Some(FORKED)), "Charlie");
    assert_eq!(
        display_name(&app, Snowflake(1_554_240_000_000_000_003), Some(FORKED)),
        "relay"
    );
}

#[test]
fn a_member_whose_user_is_not_in_users_is_kept_without_a_name() {
    use flaxative_core::selectors::members::{UNKNOWN_USER_NAME, display_name};
    let stranger = Snowflake(1_554_240_000_000_000_099);
    let app = ready_app_with(|d| {
        d["guilds"][0]["members"][2]["user"] = json!({"id": stranger.to_string()});
    });
    let forked = &app.guilds.by_id[&FORKED];
    assert!(forked.members.contains_key(&stranger));
    assert!(app.users.get(stranger).is_none());
    assert_eq!(
        display_name(&app, stranger, Some(FORKED)),
        UNKNOWN_USER_NAME
    );
    // The rest of READY is there.
    assert_eq!(app.guilds.by_id.len(), 2);
    assert!(app.channels.by_id.contains_key(&DM_ADA));
}

#[test]
fn a_malformed_member_does_not_drop_the_ready() {
    let app = ready_app_with(|d| {
        d["guilds"][0]["members"][1]["joined_at"] = json!({"not": "a timestamp"});
    });
    let forked = &app.guilds.by_id[&FORKED];
    let ada: Snowflake = ADA.parse().expect("id");
    assert_eq!(forked.members.len(), 2);
    assert!(!forked.members.contains_key(&ada));
    assert_eq!(forked.channels.len(), 5);
    assert!(app.channels.by_id.contains_key(&GENERAL));
    assert!(app.channels.by_id.contains_key(&DM_ADA));
    // Ada is still known from `READY.users`.
    assert!(app.users.get(ada).is_some());
}
