//! The channel, voice channel, category and guild menus and the synced collapsed categories
//! (Daily use plan, Task 17; spec §3.2 (a)–(d), §6.2 "Menus"): exactly the "B" rows of the
//! original, in its order and with its conditions (`AM/ChannelContextMenu.tsx`,
//! `AM/items/ChannelMenuData.tsx:429-632`, `AM/CategoryContextMenu.tsx`,
//! `AM/items/CategoryMenuData.tsx:263-339`, `AM/GuildContextMenu.tsx`,
//! `AM/items/GuildMenuData.tsx:314-497`); "Mark as read" of a category and of a guild as
//! bulk acks; "Copy … ID" and "Copy channel link"; collapsing written as the category
//! override's `collapsed` (`UserGuildSettingsCommands.ts:198-200,230-246`).

use std::time::Duration;

use flaxative_core::chat::ClipboardWrite;
use flaxative_core::menus::{self, MenuItem, MenuItemKind, MenuModel, MenuRow};
use flaxative_core::notif_settings::{self, Clock};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, GuildKey, IdKind,
    InviteAction, MuteDuration, MuteTarget, TimerId, UserAction,
};
use fluxer_proto::models::{ReadStatesAck, UserGuildSettings, UserGuildSettingsPatch};
use fluxer_proto::{
    Channel, GatewayEvent, GuildReadyData, LoginResponse, ReadyPayload, Snowflake, Timestamp,
    UserSettings, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
const THREAD_CREATE: &str = include_str!("../../../fixtures/gateway/thread_create.json");
const GUILD_SETTINGS: &str = include_str!("../../../fixtures/rest/user_guild_settings.json");

/// The `READY` guild, owned by the user.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its category "Lobby", and in it `#general` (unread, one mention), the announcement
/// channel `#news` and the voice channel "Hangout".
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// `#staff`, outside any category, never written to.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// Made by [`app`]: a second category, a link channel, a forum and a thread of `#general`.
const ARCHIVE: Snowflake = Snowflake(1_554_245_919_271_026_689);
const DOCS: Snowflake = Snowflake(1_554_245_930_000_000_001);
const FORUM: Snowflake = Snowflake(1_554_245_930_000_000_002);
const THREAD: Snowflake = Snowflake(1_554_245_930_000_000_003);
/// The other `READY` guild, owned by Ada, where `@everyone` may not create invites; its
/// channel `#lounge` comes with `guild_create.json`.
const ADA_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_393);
const LOUNGE: Snowflake = Snowflake(1_554_247_000_000_000_001);
/// The DM with Ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

const DOCS_URL: &str = "https://docs.forked.io/start";

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// A store that is logged in, received `READY`, Ada's guild and the channels above.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user_event(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T18:00:00.000Z")));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    let frame: Value = serde_json::from_str(GUILD_CREATE).expect("guild_create fixture");
    let guild: GuildReadyData = serde_json::from_value(frame["d"].clone()).expect("guild");
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        guild,
    ))));
    create(&mut app, channel(ARCHIVE, 4, None, 10, None));
    let mut docs = channel(DOCS, 998, Some(ARCHIVE), 11, None);
    docs["url"] = json!(DOCS_URL);
    create(&mut app, docs);
    create(&mut app, channel(FORUM, 15, Some(ARCHIVE), 12, None));
    app
}

/// A channel of [`GUILD`] shaped like the `READY` fixture's.
fn channel(
    id: Snowflake,
    kind: u16,
    parent: Option<Snowflake>,
    position: u32,
    last_message: Option<Snowflake>,
) -> Value {
    json!({
        "id": id.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": format!("channel-{}", id.0 % 100),
        "topic": null,
        "type": kind,
        "position": position,
        "parent_id": parent.map(|p| p.0.to_string()),
        "last_message_id": last_message.map(|m| m.0.to_string()),
        "last_pin_timestamp": null,
        "permission_overwrites": [],
        "nsfw": false,
        "rate_limit_per_user": 0
    })
}

fn create(app: &mut App, channel: Value) {
    let channel: Channel = serde_json::from_value(channel).expect("channel");
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        channel,
    ))));
}

/// `thread_create.json` moved under `#general`, unread; joined when `joined`.
fn add_thread(app: &mut App, joined: bool) {
    let frame: Value = serde_json::from_str(THREAD_CREATE).expect("thread_create fixture");
    let mut thread = frame["d"].clone();
    thread["id"] = json!(THREAD.0.to_string());
    thread["guild_id"] = json!(GUILD.0.to_string());
    thread["parent_id"] = json!(GENERAL.0.to_string());
    thread["last_message_id"] = json!("1554250000000000099");
    if joined {
        thread["member"] = json!({
            "id": THREAD.0.to_string(),
            "user_id": "1554240000000000001",
            "join_timestamp": "2026-11-12T09:35:00.000Z",
            "flags": 0
        });
    }
    let thread: Channel = serde_json::from_value(thread).expect("thread");
    app.apply(CoreEvent::Gateway(GatewayEvent::ThreadCreate(Box::new(
        thread,
    ))));
}

/// `UserAction` has no `PartialEq`: actions are compared by their `Debug` text.
macro_rules! assert_act {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

fn user_event(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(user_event(action))
}

/// The rows of `model` as their ids, a separator as `|`.
fn ids(model: &MenuModel) -> Vec<String> {
    model
        .flatten()
        .into_iter()
        .map(|row| match row {
            MenuRow::Item(item) => item.id.as_str().to_owned(),
            MenuRow::Separator => "|".to_owned(),
        })
        .collect()
}

fn find<'a>(model: &'a MenuModel, id: &str) -> &'a MenuItem {
    model
        .groups
        .iter()
        .flatten()
        .find(|item| item.id.as_str() == id)
        .unwrap_or_else(|| panic!("no row {id} in {:?}", ids(model)))
}

fn label(model: &MenuModel, id: &str) -> String {
    find(model, id).label.clone()
}

fn action(model: &MenuModel, id: &str) -> UserAction {
    match &find(model, id).kind {
        MenuItemKind::Action(action) => action.clone(),
        other => panic!("{id} is not a plain row: {other:?}"),
    }
}

fn row(ids: &str) -> Vec<String> {
    ids.split_whitespace().map(str::to_owned).collect()
}

fn acks(effects: &[Effect]) -> Vec<ReadStatesAck> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::AckReadStates(ack),
                ..
            } => Some(ack.clone()),
            _ => None,
        })
        .collect()
}

fn patches(effects: &[Effect]) -> Vec<(GuildKey, UserGuildSettingsPatch)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::PatchUserGuildSettings { guild, patch },
                ..
            } => Some((*guild, (**patch).clone())),
            _ => None,
        })
        .collect()
}

fn debounce_timer(effects: &[Effect]) -> TimerId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == Duration::from_secs(3) => Some(*id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no 3 s timer in {effects:?}"))
}

fn clipboard(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Clipboard(ClipboardWrite::Text(text)) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn channel_menu_items() {
    let mut app = app();
    // (channel, its rows) — `#general` is unread; the user owns the guild, so may invite
    // and follow, and has the administration rows (Server administration 20); Ada's
    // `#lounge` gives none of them.
    let table: [(Snowflake, &str); 7] = [
        (
            GENERAL,
            "mark-read | invite-people copy-channel-link favorite-channel | mute notification-settings | edit-channel duplicate-channel | copy-channel-id | delete-channel",
        ),
        (
            STAFF,
            "invite-people copy-channel-link favorite-channel | mute notification-settings | edit-channel duplicate-channel | copy-channel-id | delete-channel",
        ),
        (
            NEWS,
            "invite-people follow-channel copy-channel-link favorite-channel | mute notification-settings | edit-channel duplicate-channel | copy-channel-id | delete-channel",
        ),
        (
            HANGOUT,
            "open-chat | invite-people copy-channel-link favorite-channel | mute notification-settings | edit-channel duplicate-channel | copy-channel-id | delete-channel",
        ),
        (
            DOCS,
            "invite-people open-link copy-link copy-channel-link favorite-channel | notification-settings | edit-channel duplicate-channel | copy-channel-id | delete-channel",
        ),
        // A forum: no "Invite people" (`!channel.isThreadOnly()`).
        (
            FORUM,
            "copy-channel-link favorite-channel | mute notification-settings | edit-channel duplicate-channel | copy-channel-id | delete-channel",
        ),
        (
            LOUNGE,
            "copy-channel-link favorite-channel | mute notification-settings | copy-channel-id",
        ),
    ];
    for (channel, expected) in table {
        assert_eq!(
            ids(&menus::channel(&app, channel)),
            row(expected),
            "the menu of {channel}"
        );
    }
    // A thread has its own menu (the thread menu), a category and a DM none of these.
    add_thread(&mut app, true);
    assert!(menus::channel(&app, THREAD).is_empty());
    assert!(menus::channel(&app, LOBBY).is_empty());
    assert!(menus::channel(&app, DM).is_empty());
    assert!(menus::channel(&app, Snowflake(42)).is_empty());

    // The original's labels and actions.
    let general = menus::channel(&app, GENERAL);
    assert_eq!(label(&general, "mark-read"), "Mark as read");
    assert_act!(action(&general, "mark-read"), UserAction::MarkRead(GENERAL));
    assert_eq!(label(&general, "invite-people"), "Invite people");
    assert_act!(
        action(&general, "invite-people"),
        UserAction::Invite(InviteAction::Create {
            channel_id: GENERAL
        })
    );
    assert_eq!(label(&general, "copy-channel-link"), "Copy channel link");
    assert_act!(
        action(&general, "copy-channel-link"),
        UserAction::CopyChannelLink(GENERAL)
    );
    assert_eq!(label(&general, "mute"), "Mute channel");
    assert_eq!(
        label(&general, "notification-settings"),
        "Notification settings"
    );
    assert_act!(
        action(&general, "notification-settings"),
        UserAction::OpenNotificationSettings { guild_id: GUILD }
    );
    assert_eq!(label(&general, "copy-channel-id"), "Copy channel ID");
    assert_act!(
        action(&general, "copy-channel-id"),
        UserAction::CopyId(IdKind::Channel, GENERAL)
    );

    let news = menus::channel(&app, NEWS);
    assert_eq!(label(&news, "follow-channel"), "Follow channel");
    assert_act!(
        action(&news, "follow-channel"),
        UserAction::OpenFollowChannel { channel_id: NEWS }
    );

    let hangout = menus::channel(&app, HANGOUT);
    assert_eq!(label(&hangout, "open-chat"), "Open chat");
    assert_act!(
        action(&hangout, "open-chat"),
        UserAction::SelectChannel(HANGOUT)
    );

    let docs = menus::channel(&app, DOCS);
    assert_eq!(label(&docs, "open-link"), "Open link");
    assert_act!(
        action(&docs, "open-link"),
        UserAction::OpenExternal {
            url: DOCS_URL.to_owned()
        }
    );
    assert_eq!(label(&docs, "copy-link"), "Copy link");
    assert_act!(
        action(&docs, "copy-link"),
        UserAction::CopyLinkChannelUrl(DOCS)
    );

    // Read, `#general` loses its "Mark as read".
    user(&mut app, UserAction::MarkRead(GENERAL));
    assert_eq!(
        ids(&menus::channel(&app, GENERAL))
            .first()
            .map(String::as_str),
        Some("invite-people")
    );
    // Nothing but "Delete channel" is drawn in the danger colour, and no row is disabled.
    for channel in [GENERAL, NEWS, HANGOUT, DOCS, FORUM] {
        let menu = menus::channel(&app, channel);
        for item in menu.groups.iter().flatten() {
            assert_eq!(
                item.danger,
                item.id.as_str() == "delete-channel",
                "{} of {channel}",
                item.id.as_str()
            );
            assert!(!matches!(item.kind, MenuItemKind::Disabled));
        }
    }
}

#[test]
fn favorite_channel_context_action_uses_synced_preferences_and_toggles() {
    let mut app = app();
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(UserSettings::from(
        json!({"synced_preferences": ""}),
    ))));

    let menu = menus::channel(&app, GENERAL);
    assert_eq!(label(&menu, "favorite-channel"), "Add to Favorite channels");
    let UserAction::Settings(flaxative_core::settings::SettingsAction::EditFavoriteChannel(added)) =
        action(&menu, "favorite-channel").clone()
    else {
        panic!("favorite item writes account preferences");
    };
    assert!(added.favorite);
    assert_eq!(added.channel_id, GENERAL.to_string());
    assert_eq!(added.guild_id, GUILD.to_string());

    app.apply(CoreEvent::User(UserAction::Settings(
        flaxative_core::settings::SettingsAction::EditFavoriteChannel(added),
    )));
    let menu = menus::channel(&app, GENERAL);
    assert_eq!(label(&menu, "favorite-channel"), "Remove from Favorite channels");
    let UserAction::Settings(flaxative_core::settings::SettingsAction::EditFavoriteChannel(removed)) =
        action(&menu, "favorite-channel").clone()
    else {
        panic!("favorite item writes account preferences");
    };
    assert!(!removed.favorite);
    let mut wrong_guild = removed.clone();
    wrong_guild.guild_id = "42".to_owned();
    app.apply(CoreEvent::User(UserAction::Settings(
        flaxative_core::settings::SettingsAction::EditFavoriteChannel(wrong_guild),
    )));
    assert_eq!(app.user_settings.queue.prefs().expect("snapshot").favorites.channels.len(), 1);
    app.apply(CoreEvent::User(UserAction::Settings(
        flaxative_core::settings::SettingsAction::EditFavoriteChannel(removed),
    )));
    assert!(app.user_settings.queue.prefs().expect("snapshot").favorites.channels.is_empty());
}

#[test]
fn category_menu_items() {
    let mut app = app();
    let lobby = menus::category(&app, LOBBY);
    assert_eq!(
        ids(&lobby),
        row(
            "mark-read | toggle-collapse toggle-collapse-all | edit-category delete-category | copy-category-id | mute"
        )
    );
    // `#general` in it is unread.
    assert_eq!(label(&lobby, "mark-read"), "Mark as read");
    assert_act!(
        action(&lobby, "mark-read"),
        UserAction::MarkCategoryRead(LOBBY)
    );
    assert_eq!(label(&lobby, "toggle-collapse"), "Collapse category");
    assert_act!(
        action(&lobby, "toggle-collapse"),
        UserAction::ToggleCategory { channel_id: LOBBY }
    );
    assert_eq!(
        label(&lobby, "toggle-collapse-all"),
        "Collapse all categories"
    );
    assert_act!(
        action(&lobby, "toggle-collapse-all"),
        UserAction::CollapseAllCategories {
            guild_id: GUILD,
            collapse: true
        }
    );
    assert_eq!(label(&lobby, "copy-category-id"), "Copy category ID");
    assert_act!(
        action(&lobby, "copy-category-id"),
        UserAction::CopyId(IdKind::Category, LOBBY)
    );
    assert_eq!(label(&lobby, "mute"), "Mute category");

    // "Mark as read" is always there, disabled when nothing in the category is unread.
    let archive = menus::category(&app, ARCHIVE);
    assert_eq!(ids(&archive), ids(&lobby));
    assert!(matches!(
        find(&archive, "mark-read").kind,
        MenuItemKind::Disabled
    ));

    // Collapsed, the labels say "Expand"; "Expand all" once every category is.
    user(&mut app, UserAction::ToggleCategory { channel_id: LOBBY });
    let lobby = menus::category(&app, LOBBY);
    assert_eq!(label(&lobby, "toggle-collapse"), "Expand category");
    assert_eq!(
        label(&lobby, "toggle-collapse-all"),
        "Collapse all categories"
    );
    user(
        &mut app,
        UserAction::ToggleCategory {
            channel_id: ARCHIVE,
        },
    );
    let lobby = menus::category(&app, LOBBY);
    assert_eq!(
        label(&lobby, "toggle-collapse-all"),
        "Expand all categories"
    );
    assert_act!(
        action(&lobby, "toggle-collapse-all"),
        UserAction::CollapseAllCategories {
            guild_id: GUILD,
            collapse: false
        }
    );

    // Not a category: no menu.
    assert!(menus::category(&app, GENERAL).is_empty());
    assert!(menus::category(&app, Snowflake(42)).is_empty());
}

#[test]
fn guild_menu_items() {
    let mut app = app();
    // The owner, with `#general` unread: no "Leave community"; "Create channel" and
    // "Create category" with `MANAGE_CHANNELS` (#663).
    let mine = menus::guild(&app, GUILD);
    assert_eq!(
        ids(&mine),
        row(
            "mark-read invite-members community-settings create-channel create-category | notification-settings edit-community-profile | hide-muted-channels | copy-community-id | mute"
        )
    );
    assert_eq!(label(&mine, "create-channel"), "Create channel");
    assert_eq!(label(&mine, "create-category"), "Create category");
    assert_eq!(label(&mine, "mark-read"), "Mark as read");
    assert_act!(action(&mine, "mark-read"), UserAction::MarkGuildRead(GUILD));
    assert_eq!(label(&mine, "invite-members"), "Invite members");
    // The channel the original invites to (`getInvitableChannelId`): none is selected, so
    // the first the user may invite to in sidebar order, `#staff` above the categories.
    assert_act!(
        action(&mine, "invite-members"),
        UserAction::Invite(InviteAction::Create { channel_id: STAFF })
    );
    assert_eq!(
        label(&mine, "notification-settings"),
        "Notification settings"
    );
    assert_act!(
        action(&mine, "notification-settings"),
        UserAction::OpenNotificationSettings { guild_id: GUILD }
    );
    let hide = find(&mine, "hide-muted-channels");
    assert_eq!(hide.label, "Hide muted channels");
    match &hide.kind {
        MenuItemKind::Toggle { checked, action } => {
            assert!(!checked);
            assert_act!(
                *action,
                UserAction::SetHideMutedChannels {
                    guild_id: GUILD,
                    hide: true
                }
            );
        }
        other => panic!("not a checkbox: {other:?}"),
    }
    assert_eq!(label(&mine, "copy-community-id"), "Copy community ID");
    assert_act!(
        action(&mine, "copy-community-id"),
        UserAction::CopyId(IdKind::Guild, GUILD)
    );
    assert_eq!(label(&mine, "mute"), "Mute community");

    // A member, nothing unread, no invite permission: "Leave community", in danger red.
    let theirs = menus::guild(&app, ADA_GUILD);
    assert_eq!(
        ids(&theirs),
        row(
            "notification-settings edit-community-profile | hide-muted-channels | leave-community | copy-community-id | mute"
        )
    );
    let leave = find(&theirs, "leave-community");
    assert_eq!(leave.label, "Leave community");
    assert!(leave.danger);
    assert_act!(
        action(&theirs, "leave-community"),
        UserAction::LeaveGuild {
            guild_id: ADA_GUILD,
            confirmed: false
        }
    );

    // The checkbox follows the setting.
    user(
        &mut app,
        UserAction::SetHideMutedChannels {
            guild_id: GUILD,
            hide: true,
        },
    );
    match &find(&menus::guild(&app, GUILD), "hide-muted-channels").kind {
        MenuItemKind::Toggle { checked, action } => {
            assert!(checked);
            assert_act!(
                *action,
                UserAction::SetHideMutedChannels {
                    guild_id: GUILD,
                    hide: false
                }
            );
        }
        other => panic!("not a checkbox: {other:?}"),
    }

    // An unread thread the user joined is enough for "Mark as read".
    user(&mut app, UserAction::MarkRead(GENERAL));
    assert_eq!(
        ids(&menus::guild(&app, GUILD)).first().map(String::as_str),
        Some("invite-members")
    );
    add_thread(&mut app, true);
    assert_eq!(
        ids(&menus::guild(&app, GUILD)).first().map(String::as_str),
        Some("mark-read")
    );
    assert!(menus::guild(&app, Snowflake(42)).is_empty());
}

/// Community profiles 7 (#1092; spec §5.9, Q2): "Edit community profile" on every server,
/// after "Notification settings". Without member cosmetics it opens Settings → Profile with
/// that community (`OpenCommunityProfile`); with them it keeps opening the cosmetics sheet,
/// which leads there.
#[test]
fn guild_menu_row() {
    let mut app = app();
    assert!(!app.cosmetics_supported());
    for guild in [GUILD, ADA_GUILD] {
        let menu = menus::guild(&app, guild);
        let settings = &menu.groups[1];
        let at = settings
            .iter()
            .position(|item| item.id.as_str() == "edit-community-profile")
            .expect("the row on every server");
        assert_eq!(settings[at - 1].id.as_str(), "notification-settings");
        assert_eq!(
            label(&menu, "edit-community-profile"),
            menus::guild::EDIT_COMMUNITY_PROFILE
        );
        assert_eq!(
            menus::guild::EDIT_COMMUNITY_PROFILE,
            "Edit community profile"
        );
        assert_act!(
            action(&menu, "edit-community-profile"),
            UserAction::OpenCommunityProfile(guild)
        );
    }

    app.session.member_cosmetics = true;
    assert!(app.cosmetics_supported());
    let menu = menus::guild(&app, GUILD);
    assert_eq!(menu.groups[1].len(), 2);
    assert_act!(
        action(&menu, "edit-community-profile"),
        UserAction::OpenCosmeticsPicker(GUILD)
    );
}

#[test]
fn mute_row_submenu_and_unmute_hint() {
    let mut app = app();
    for (menu, target, label_text) in [
        (
            menus::channel(&app, GENERAL),
            MuteTarget::Channel(GENERAL),
            "Mute channel",
        ),
        (
            menus::category(&app, LOBBY),
            MuteTarget::Category(LOBBY),
            "Mute category",
        ),
        (
            menus::guild(&app, GUILD),
            MuteTarget::Guild(GUILD),
            "Mute community",
        ),
    ] {
        let mute = find(&menu, "mute");
        assert_eq!(mute.label, label_text);
        match &mute.kind {
            MenuItemKind::Submenu { items, on_press } => {
                assert_eq!(items.len(), 9);
                assert_act!(
                    *on_press,
                    Some(UserAction::Mute(target, MuteDuration::Forever))
                );
            }
            other => panic!("not a submenu: {other:?}"),
        }
    }
    // Muted for an hour: one "Unmute channel" row with its hint.
    user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(GENERAL), MuteDuration::Hours(1)),
    );
    let menu = menus::channel(&app, GENERAL);
    let unmute = find(&menu, "unmute");
    assert_eq!(unmute.label, "Unmute channel");
    assert!(
        unmute
            .hint
            .as_deref()
            .is_some_and(|hint| hint.starts_with("Muted until")),
        "{:?}",
        unmute.hint
    );
    assert_act!(
        action(&menu, "unmute"),
        UserAction::Unmute(MuteTarget::Channel(GENERAL))
    );
    // The row keeps its place: first of the notification group.
    assert_eq!(
        ids(&menu),
        row(
            "mark-read | invite-people copy-channel-link favorite-channel | unmute notification-settings | edit-channel duplicate-channel | copy-channel-id | delete-channel"
        )
    );
    user(
        &mut app,
        UserAction::Mute(MuteTarget::Guild(GUILD), MuteDuration::Forever),
    );
    let guild = menus::guild(&app, GUILD);
    assert_eq!(label(&guild, "unmute"), "Unmute community");
    assert_eq!(find(&guild, "unmute").hint.as_deref(), Some("Muted"));
}

#[test]
fn copy_ids_always_present() {
    let mut app = app();
    for channel in [GENERAL, STAFF, NEWS, HANGOUT, DOCS, FORUM, LOUNGE] {
        let menu = menus::channel(&app, channel);
        let rows = ids(&menu);
        assert!(rows.contains(&"copy-channel-id".to_owned()), "{rows:?}");
    }
    for category in [LOBBY, ARCHIVE] {
        assert!(ids(&menus::category(&app, category)).contains(&"copy-category-id".to_owned()));
    }
    for guild in [GUILD, ADA_GUILD] {
        assert!(ids(&menus::guild(&app, guild)).contains(&"copy-community-id".to_owned()));
    }
    // Each copies the id itself; the channel link is the web app's
    // `/channels/{guild}/{channel}` (`buildChannelLink`), the link channel's "Copy link" its
    // URL.
    let copies = [
        (
            UserAction::CopyId(IdKind::Channel, GENERAL),
            GENERAL.0.to_string(),
        ),
        (
            UserAction::CopyId(IdKind::Category, LOBBY),
            LOBBY.0.to_string(),
        ),
        (
            UserAction::CopyId(IdKind::Guild, GUILD),
            GUILD.0.to_string(),
        ),
        (
            UserAction::CopyChannelLink(GENERAL),
            format!(
                "https://fluxer.forked.io/channels/{}/{}",
                GUILD.0, GENERAL.0
            ),
        ),
        (
            UserAction::CopyChannelLink(DM),
            format!("https://fluxer.forked.io/channels/@me/{}", DM.0),
        ),
        (UserAction::CopyLinkChannelUrl(DOCS), DOCS_URL.to_owned()),
    ];
    for (copy, text) in copies {
        assert_eq!(
            clipboard(&user(&mut app, copy.clone())),
            vec![text],
            "{copy:?}"
        );
    }
    // Unknown channels copy nothing.
    assert!(clipboard(&user(&mut app, UserAction::CopyChannelLink(Snowflake(42)))).is_empty());
    assert!(clipboard(&user(&mut app, UserAction::CopyLinkChannelUrl(GENERAL))).is_empty());
}

#[test]
fn category_mark_read_acks_children() {
    let mut app = app();
    // `#news` gets a message too; `#staff` (not in the category) stays unread.
    create(
        &mut app,
        channel(
            STAFF,
            0,
            None,
            3,
            Some(Snowflake(1_554_250_000_000_000_050)),
        ),
    );
    let mut news = channel(
        NEWS,
        5,
        Some(LOBBY),
        1,
        Some(Snowflake(1_554_250_000_000_000_040)),
    );
    news["name"] = json!("news");
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        serde_json::from_value(news).expect("channel"),
    ))));
    assert!(flaxative_core::read_state::has_unread_messages(&app, NEWS));

    let effects = user(&mut app, UserAction::MarkCategoryRead(LOBBY));
    let sent = acks(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    let body = serde_json::to_value(&sent[0]).expect("ack serialises");
    assert_eq!(
        body,
        json!({"read_states": [
            {"channel_id": GENERAL.0.to_string(), "message_id": "1554250000000000002"},
            {"channel_id": NEWS.0.to_string(), "message_id": "1554250000000000040"},
        ]})
    );
    // Read at once, mentions gone; the channel outside stays unread.
    assert!(!flaxative_core::read_state::has_unread_messages(
        &app, GENERAL
    ));
    assert!(!flaxative_core::read_state::has_unread_messages(&app, NEWS));
    assert_eq!(flaxative_core::read_state::mention_count(&app, GENERAL), 0);
    assert!(flaxative_core::read_state::has_unread_messages(&app, STAFF));
    // Nothing left: nothing sent.
    assert!(acks(&user(&mut app, UserAction::MarkCategoryRead(LOBBY))).is_empty());
}

#[test]
fn guild_mark_read_bulk() {
    let mut app = app();
    add_thread(&mut app, true);
    create(
        &mut app,
        channel(
            STAFF,
            0,
            None,
            3,
            Some(Snowflake(1_554_250_000_000_000_050)),
        ),
    );
    // A muted channel is read too.
    user(
        &mut app,
        UserAction::Mute(MuteTarget::Channel(STAFF), MuteDuration::Forever),
    );
    let effects = user(&mut app, UserAction::MarkGuildRead(GUILD));
    let sent = acks(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    let mut channels: Vec<Snowflake> = sent[0]
        .read_states
        .iter()
        .map(|entry| entry.channel_id)
        .collect();
    channels.sort();
    let mut expected = vec![GENERAL, STAFF, THREAD];
    expected.sort();
    assert_eq!(channels, expected);
    assert!(sent[0].read_states.iter().all(|entry| !entry.manual));
    for channel in [GENERAL, STAFF, THREAD] {
        assert!(!flaxative_core::read_state::has_unread_messages(
            &app, channel
        ));
    }
    assert!(acks(&user(&mut app, UserAction::MarkGuildRead(GUILD))).is_empty());

    // A thread the user has not joined counts only with a mention.
    let mut app = self::app();
    user(&mut app, UserAction::MarkRead(GENERAL));
    add_thread(&mut app, false);
    assert!(acks(&user(&mut app, UserAction::MarkGuildRead(GUILD))).is_empty());
    assert!(!ids(&menus::guild(&app, GUILD)).contains(&"mark-read".to_owned()));

    // Over a hundred channels: several requests.
    let mut app = self::app();
    for n in 0..120_u64 {
        create(
            &mut app,
            channel(
                Snowflake(1_554_245_940_000_000_000 + n),
                0,
                None,
                100 + u32::try_from(n).expect("small"),
                Some(Snowflake(1_554_250_000_000_001_000 + n)),
            ),
        );
    }
    let sizes: Vec<usize> = acks(&user(&mut app, UserAction::MarkGuildRead(GUILD)))
        .iter()
        .map(|ack| ack.read_states.len())
        .collect();
    assert_eq!(sizes, vec![100, 21]);
}

#[test]
fn collapse_writes_override_collapsed() {
    let mut app = app();
    assert!(!notif_settings::is_collapsed(&app, LOBBY));
    let effects = user(&mut app, UserAction::ToggleCategory { channel_id: LOBBY });
    // Shown at once, written 3 s later like the modal's changes.
    assert!(notif_settings::is_collapsed(&app, LOBBY));
    assert!(patches(&effects).is_empty(), "{effects:?}");
    let timer = debounce_timer(&effects);
    let effects = app.apply(CoreEvent::Timer(timer));
    let written = patches(&effects);
    assert_eq!(written.len(), 1, "{effects:?}");
    let (key, patch) = &written[0];
    assert_eq!(*key, GuildKey::Guild(GUILD));
    let body = serde_json::to_value(patch).expect("patch serialises");
    assert_eq!(
        body,
        json!({"channel_overrides": {LOBBY.0.to_string(): {
            "collapsed": true,
            "message_notifications": 3,
            "muted": false,
            "mute_config": null,
            "unread_badges": null
        }}})
    );

    // The whole map: other overrides go along unchanged, and expanding writes `false`.
    let mut app = self::app();
    let settings: UserGuildSettings =
        serde_json::from_str(GUILD_SETTINGS).expect("guild settings fixture");
    app.apply(CoreEvent::Gateway(GatewayEvent::UserGuildSettingsUpdate(
        settings.clone(),
    )));
    // The fixture has Lobby collapsed.
    assert!(notif_settings::is_collapsed(&app, LOBBY));
    let effects = user(&mut app, UserAction::ToggleCategory { channel_id: LOBBY });
    assert!(!notif_settings::is_collapsed(&app, LOBBY));
    let effects = app.apply(CoreEvent::Timer(debounce_timer(&effects)));
    let (_, patch) = &patches(&effects)[0];
    let overrides = patch
        .channel_overrides
        .clone()
        .flatten()
        .expect("the whole map");
    assert_eq!(overrides.len(), settings.channel_overrides.len());
    assert!(!overrides[&LOBBY].collapsed);
    for (channel, over) in &settings.channel_overrides {
        if *channel != LOBBY {
            assert_eq!(overrides[channel], *over);
        }
    }

    // A server update replaces it, as any setting.
    let mut collapsed = settings;
    collapsed
        .channel_overrides
        .get_mut(&LOBBY)
        .expect("lobby")
        .collapsed = true;
    app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        collapsed,
    ))));
    assert!(notif_settings::is_collapsed(&app, LOBBY));
    // Not a category: nothing happens.
    let effects = user(
        &mut app,
        UserAction::ToggleCategory {
            channel_id: GENERAL,
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert!(!notif_settings::is_collapsed(&app, GENERAL));
}

#[test]
fn collapse_all_writes_every_category() {
    let mut app = app();
    let effects = user(
        &mut app,
        UserAction::CollapseAllCategories {
            guild_id: GUILD,
            collapse: true,
        },
    );
    assert!(notif_settings::is_collapsed(&app, LOBBY));
    assert!(notif_settings::is_collapsed(&app, ARCHIVE));
    let effects = app.apply(CoreEvent::Timer(debounce_timer(&effects)));
    let written = patches(&effects);
    assert_eq!(written.len(), 1, "{effects:?}");
    let overrides = written[0]
        .1
        .channel_overrides
        .clone()
        .flatten()
        .expect("the whole map");
    let mut keys: Vec<Snowflake> = overrides.keys().copied().collect();
    keys.sort();
    assert_eq!(keys, vec![LOBBY, ARCHIVE]);
    assert!(overrides.values().all(|over| over.collapsed));
    // The server answers it (the next write of the guild waits for that).
    let answer = app
        .notif_settings
        .get(GuildKey::Guild(GUILD))
        .cloned()
        .expect("the guild's settings");
    app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        answer,
    ))));

    // And back.
    let effects = user(
        &mut app,
        UserAction::CollapseAllCategories {
            guild_id: GUILD,
            collapse: false,
        },
    );
    assert!(!notif_settings::is_collapsed(&app, LOBBY));
    assert!(!notif_settings::is_collapsed(&app, ARCHIVE));
    let effects = app.apply(CoreEvent::Timer(debounce_timer(&effects)));
    let overrides = patches(&effects)[0]
        .1
        .channel_overrides
        .clone()
        .flatten()
        .expect("the whole map");
    assert!(overrides.values().all(|over| !over.collapsed));

    // A guild without categories writes nothing.
    let effects = user(
        &mut app,
        UserAction::CollapseAllCategories {
            guild_id: ADA_GUILD,
            collapse: true,
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn hide_muted_channels_toggle_writes_scalar() {
    let mut app = app();
    assert!(!notif_settings::hides_muted_channels(&app, GUILD));
    let effects = user(
        &mut app,
        UserAction::SetHideMutedChannels {
            guild_id: GUILD,
            hide: true,
        },
    );
    assert!(notif_settings::hides_muted_channels(&app, GUILD));
    // `toggleHideMutedChannels` is not immediate: 3 s later, the field alone.
    assert!(patches(&effects).is_empty());
    let effects = app.apply(CoreEvent::Timer(debounce_timer(&effects)));
    let written = patches(&effects);
    assert_eq!(written.len(), 1, "{effects:?}");
    assert_eq!(written[0].0, GuildKey::Guild(GUILD));
    assert_eq!(
        serde_json::to_value(&written[0].1).expect("patch serialises"),
        json!({"hide_muted_channels": true})
    );
    // Already so: nothing (`if (checked === currentValue) return`).
    let effects = user(
        &mut app,
        UserAction::SetHideMutedChannels {
            guild_id: GUILD,
            hide: true,
        },
    );
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn open_modal_actions_leave_the_store_alone() {
    let mut app = app();
    for action in [
        UserAction::OpenNotificationSettings { guild_id: GUILD },
        UserAction::OpenFollowChannel { channel_id: NEWS },
    ] {
        let effects = user(&mut app, action.clone());
        assert!(effects.is_empty(), "{action:?}: {effects:?}");
    }
}
