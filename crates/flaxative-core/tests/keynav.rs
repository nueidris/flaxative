//! Keyboard navigation (Daily use plan, Task 20; spec §3.7 keybind table, §6.2 "Keyboard
//! navigation"): the guild slots `[DMs, …guild order]` and their cycle, the channel walk
//! (text then voice per category group, categories and links skipped, muted kept, wrap,
//! not found → first/last), the DM walk `[home, …DMs]`, the unread and mention walks of the
//! current guild, Escape and Shift+Escape, the back/forward history, the current call, the
//! top inbox channel, the oldest unread message, and the last channel per guild kept in
//! `[navigation]` across restarts (`KeybindManager.ts:296-425`, `defaultHandlers.ts:306-446`,
//! `SelectedChannel.ts`).

use flaxative_core::persist::NavigationStored;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Dir, Effect, LocalSettings,
    MuteDuration, MuteTarget, NavAction, PersistOp, PersistResult, UserAction,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The guild of the `READY` fixture, "Forked", first in `guild_positions`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The unavailable guild of the fixture, second in `guild_positions`.
const UNAVAILABLE: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// In the category "Lobby" (position 0): "general" (text, 0, unread with a mention),
/// "news" (announcement, 1) and "Hangout" (voice, 2).
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// "staff", outside any category (position 3).
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// "docs", a link channel outside any category (position 4).
const DOCS: Snowflake = Snowflake(1_554_245_930_000_000_001);
/// Category "Zone" (position 1): the voice channel "Cave" (position 0) and the text channel
/// "chat" (position 1).
const ZONE: Snowflake = Snowflake(1_554_245_930_000_000_002);
const CAVE: Snowflake = Snowflake(1_554_245_930_000_000_003);
const CHAT: Snowflake = Snowflake(1_554_245_930_000_000_004);
/// A thread of "general", unread.
const THREAD: Snowflake = Snowflake(1_554_245_930_000_000_005);
/// A second guild, "Gaming", not in `guild_positions` (so after the others): "lfg" (text,
/// unread) and "Party" (voice).
const GAMING: Snowflake = Snowflake(1_554_245_914_976_059_400);
const LFG: Snowflake = Snowflake(1_554_245_931_000_000_001);
const PARTY: Snowflake = Snowflake(1_554_245_931_000_000_002);
/// The DM with Ada (read), and a group DM without messages.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_800);
/// "general"'s last message in the fixture; it is read up to the one before.
const LAST: u64 = 1_554_250_000_000_000_002;
/// Newer than every message of the fixture.
const NEW: u64 = 1_554_260_000_000_000_000;
/// Ada.
const ADA: u64 = 1_554_240_000_000_000_002;

/// The `READY` fixture plus "docs", "Zone" with "Cave" and "chat", a thread of "general",
/// the guild "Gaming" and a group DM; `edit` changes it further.
fn ready_with(edit: impl FnOnce(&mut Value)) -> Value {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut d = frame["d"].clone();
    let template = d["guilds"][0]["channels"][1].clone();
    let channel = |id: Snowflake,
                   guild: Snowflake,
                   name: &str,
                   kind: u16,
                   position: u64,
                   parent: Option<Snowflake>| {
        let mut channel = template.clone();
        channel["id"] = json!(id.to_string());
        channel["guild_id"] = json!(guild.to_string());
        channel["name"] = json!(name);
        channel["type"] = json!(kind);
        channel["position"] = json!(position);
        channel["parent_id"] = parent.map_or(Value::Null, |parent| json!(parent.to_string()));
        channel["topic"] = Value::Null;
        channel["last_message_id"] = Value::Null;
        if kind == 998 {
            channel["url"] = json!("https://docs.example.org");
        }
        channel
    };
    if let Some(channels) = d["guilds"][0]["channels"].as_array_mut() {
        channels.push(channel(DOCS, GUILD, "docs", 998, 4, None));
        channels.push(channel(ZONE, GUILD, "Zone", 4, 1, None));
        channels.push(channel(CAVE, GUILD, "Cave", 2, 0, Some(ZONE)));
        channels.push(channel(CHAT, GUILD, "chat", 0, 1, Some(ZONE)));
    }
    let mut thread = channel(THREAD, GUILD, "a thread", 11, 0, Some(GENERAL));
    thread["last_message_id"] = json!(NEW.to_string());
    thread["thread_metadata"] = json!({
        "archived": false,
        "auto_archive_duration": 1440,
        "archive_timestamp": "2026-11-11T14:00:00.000Z",
        "locked": false,
    });
    thread["member"] = json!({
        "id": THREAD.to_string(),
        "user_id": "1554240000000000001",
        "join_timestamp": "2026-11-11T14:00:00.000Z",
        "flags": 0,
    });
    if let Some(threads) = d["guilds"][0]
        .get_mut("threads")
        .and_then(Value::as_array_mut)
    {
        threads.push(thread);
    } else {
        d["guilds"][0]["threads"] = json!([thread]);
    }
    let mut gaming = d["guilds"][0].clone();
    gaming["id"] = json!(GAMING.to_string());
    gaming["properties"]["id"] = json!(GAMING.to_string());
    gaming["properties"]["name"] = json!("Gaming");
    let mut lfg = channel(LFG, GAMING, "lfg", 0, 0, None);
    lfg["last_message_id"] = json!(NEW.to_string());
    gaming["channels"] = json!([lfg, channel(PARTY, GAMING, "Party", 2, 1, None)]);
    gaming["threads"] = json!([]);
    if let Some(roles) = gaming["roles"].as_array_mut() {
        for role in roles {
            if role["id"] == json!(GUILD.to_string()) {
                role["id"] = json!(GAMING.to_string());
            }
        }
    }
    if let Some(guilds) = d["guilds"].as_array_mut() {
        guilds.push(gaming);
    }
    let mut group = d["private_channels"][0].clone();
    group["id"] = json!(GROUP.to_string());
    group["type"] = json!(3);
    group["name"] = json!("Café crew");
    group["last_message_id"] = Value::Null;
    if let Some(private) = d["private_channels"].as_array_mut() {
        private.push(group);
    }
    edit(&mut d);
    d
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("typed dispatch"))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn log_in(app: &mut App, ready: Value) {
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(gateway("READY", ready));
}

fn local_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(20), "status-token-fixture".to_owned())
}

fn load(app: &mut App, settings: LocalSettings) {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
}

/// Settings loaded (`settings`), logged in, `READY` received.
fn app_from(settings: LocalSettings, ready: Value) -> App {
    let mut app = new_app();
    load(&mut app, settings);
    log_in(&mut app, ready);
    app
}

fn app() -> App {
    app_from(local_settings(), ready_with(|_| {}))
}

fn nav(app: &mut App, action: NavAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Navigate(action)))
}

fn select(app: &mut App, guild: Option<Snowflake>, channel: Snowflake) {
    app.apply(CoreEvent::User(UserAction::SelectGuild(guild)));
    app.apply(CoreEvent::User(UserAction::SelectChannel(channel)));
}

/// What is shown: (guild, channel).
fn at(app: &App) -> (Option<Snowflake>, Option<Snowflake>) {
    (app.ui.selected_guild, app.ui.selected_channel)
}

/// The channels acked one by one in `effects`.
fn acks(effects: &[Effect]) -> Vec<Snowflake> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::Ack { channel_id, .. },
                ..
            } => Some(*channel_id),
            _ => None,
        })
        .collect()
}

/// The navigation writes in `effects`.
fn navigation_writes(effects: &[Effect]) -> Vec<NavigationStored> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::Navigation(stored)) => Some(stored.clone()),
            _ => None,
        })
        .collect()
}

fn message(id: u64, channel: Snowflake) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {
            "id": ADA.to_string(),
            "username": "ada",
            "discriminator": "0000",
        },
        "type": 0,
        "content": format!("message {id}"),
        "timestamp": "2026-11-11T14:00:00.000Z",
    }))
    .expect("message")
}

#[test]
fn guild_cycle_wraps_through_dms() {
    let mut app = app();
    select(&mut app, Some(GUILD), STAFF);
    // [DMs, Forked, (unavailable: nothing to open, passed over), Gaming].
    nav(&mut app, NavAction::Guild(Dir::Next));
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)));
    nav(&mut app, NavAction::Guild(Dir::Next));
    assert_eq!(app.ui.selected_guild, None, "wraps to the DMs");
    nav(&mut app, NavAction::Guild(Dir::Next));
    assert_eq!(at(&app), (Some(GUILD), Some(STAFF)));
    nav(&mut app, NavAction::Guild(Dir::Previous));
    assert_eq!(app.ui.selected_guild, None);
    nav(&mut app, NavAction::Guild(Dir::Previous));
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)), "wraps backwards");
}

#[test]
fn guild_switch_opens_last_or_first_channel() {
    let mut app = app();
    select(&mut app, Some(GAMING), PARTY);
    // Forked was never opened: its first channel by position that is no category or link.
    nav(&mut app, NavAction::GuildSlot(2));
    assert_eq!(at(&app), (Some(GUILD), Some(GENERAL)));
    select(&mut app, Some(GUILD), NEWS);
    nav(&mut app, NavAction::GuildSlot(4));
    assert_eq!(
        at(&app),
        (Some(GAMING), Some(PARTY)),
        "the guild's last channel"
    );
    nav(&mut app, NavAction::GuildSlot(2));
    assert_eq!(at(&app), (Some(GUILD), Some(NEWS)));
    // The DMs: the last DM, else the home.
    nav(&mut app, NavAction::GuildSlot(1));
    assert_eq!(at(&app), (None, None));
    select(&mut app, None, DM);
    nav(&mut app, NavAction::GuildSlot(2));
    nav(&mut app, NavAction::GuildSlot(1));
    assert_eq!(at(&app), (None, Some(DM)));
}

#[test]
fn last_channel_survives_restart() {
    let mut app = app();
    let effects = {
        app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
        app.apply(CoreEvent::User(UserAction::SelectChannel(NEWS)))
    };
    let writes = navigation_writes(&effects);
    let stored = writes.last().expect("the selection is written").clone();
    assert_eq!(stored.selected_channels.get(&Some(GUILD)), Some(&NEWS));
    assert!(
        stored
            .recent_visits
            .iter()
            .any(|visit| visit.channel_id == NEWS),
        "one write keeps the visits too: {stored:?}"
    );

    // The next run: the stored channel is opened, and one that no longer exists is dropped.
    let mut settings = local_settings();
    let mut navigation = stored.clone();
    navigation
        .selected_channels
        .insert(Some(GAMING), Snowflake(1_554_245_999_000_000_000));
    *settings.navigation = navigation;
    let mut app = app_from(settings, ready_with(|_| {}));
    assert_eq!(
        app.ui.last_channel_per_guild.get(&Some(GAMING)),
        None,
        "a channel gone since is dropped"
    );
    assert_eq!(
        app.local
            .as_ref()
            .and_then(|settings| settings.navigation.selected_channels.get(&Some(GAMING))),
        None,
        "and the drop is written"
    );
    nav(&mut app, NavAction::GuildSlot(2));
    assert_eq!(at(&app), (Some(GUILD), Some(NEWS)));
    nav(&mut app, NavAction::GuildSlot(4));
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)));
}

#[test]
fn channel_walk_order_and_wrap() {
    let mut app = app();
    select(&mut app, Some(GUILD), STAFF);
    let mut walk = vec![STAFF];
    for _ in 0..6 {
        nav(&mut app, NavAction::Channel(Dir::Next));
        walk.push(app.ui.selected_channel.expect("a channel"));
    }
    // Root group, then Lobby (text, then voice), then Zone (text, then voice), then wrap.
    assert_eq!(walk, [STAFF, GENERAL, NEWS, HANGOUT, CHAT, CAVE, STAFF]);
    nav(&mut app, NavAction::Channel(Dir::Previous));
    assert_eq!(app.ui.selected_channel, Some(CAVE), "wraps backwards");
    assert_eq!(app.ui.selected_guild, Some(GUILD));
}

#[test]
fn channel_walk_skips_categories_and_links_not_muted() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::Mute(
        MuteTarget::Channel(NEWS),
        MuteDuration::Forever,
    )));
    assert!(flaxative_core::notif_settings::is_muted(&app, NEWS));
    select(&mut app, Some(GUILD), GENERAL);
    nav(&mut app, NavAction::Channel(Dir::Next));
    assert_eq!(
        app.ui.selected_channel,
        Some(NEWS),
        "a muted channel is not skipped"
    );
    select(&mut app, Some(GUILD), CAVE);
    nav(&mut app, NavAction::Channel(Dir::Next));
    assert_eq!(
        app.ui.selected_channel,
        Some(STAFF),
        "neither docs nor a category"
    );
    nav(&mut app, NavAction::Channel(Dir::Previous));
    assert_eq!(app.ui.selected_channel, Some(CAVE));
}

#[test]
fn not_found_down_first_up_last() {
    let mut app = app();
    // A thread of the guild is shown: it is not in the walk.
    select(&mut app, Some(GUILD), THREAD);
    nav(&mut app, NavAction::Channel(Dir::Next));
    assert_eq!(app.ui.selected_channel, Some(STAFF), "down: the first");
    select(&mut app, Some(GUILD), THREAD);
    nav(&mut app, NavAction::Channel(Dir::Previous));
    assert_eq!(app.ui.selected_channel, Some(CAVE), "up: the last");
}

#[test]
fn dm_walk() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::SelectGuild(None)));
    assert_eq!(at(&app), (None, None));
    // [home, DM (newest message), group (none)].
    nav(&mut app, NavAction::Channel(Dir::Next));
    assert_eq!(at(&app), (None, Some(DM)));
    nav(&mut app, NavAction::Channel(Dir::Next));
    assert_eq!(at(&app), (None, Some(GROUP)));
    nav(&mut app, NavAction::Channel(Dir::Next));
    assert_eq!(at(&app), (None, None), "wraps to the home");
    nav(&mut app, NavAction::Channel(Dir::Previous));
    assert_eq!(at(&app), (None, Some(GROUP)));
}

#[test]
fn unread_and_mention_walk_current_guild_only() {
    // "staff" unread too, and a mention in "chat".
    let mut app = app_from(
        local_settings(),
        ready_with(|d| {
            if let Some(channels) = d["guilds"][0]["channels"].as_array_mut() {
                for channel in channels {
                    if channel["id"] == json!(STAFF.to_string())
                        || channel["id"] == json!(CHAT.to_string())
                    {
                        channel["last_message_id"] = json!(NEW.to_string());
                    }
                }
            }
            if let Some(states) = d["read_states"].as_array_mut() {
                states.push(json!({
                    "id": CHAT.to_string(),
                    "mention_count": 2,
                    "last_message_id": LAST.to_string(),
                    "last_pin_timestamp": null,
                }));
            }
        }),
    );
    select(&mut app, Some(GUILD), NEWS);
    // Unread: [staff, general, chat]; "lfg" of Gaming is unread but elsewhere.
    nav(&mut app, NavAction::Unread(Dir::Next));
    assert_eq!(app.ui.selected_channel, Some(STAFF), "not found: the first");
    nav(&mut app, NavAction::Unread(Dir::Next));
    assert_eq!(app.ui.selected_channel, Some(GENERAL));
    nav(&mut app, NavAction::Unread(Dir::Next));
    assert_eq!(app.ui.selected_channel, Some(CHAT));
    nav(&mut app, NavAction::Unread(Dir::Next));
    assert_eq!(app.ui.selected_channel, Some(STAFF), "wraps");
    // Mentions: [general, chat].
    nav(&mut app, NavAction::Mention(Dir::Previous));
    assert_eq!(
        app.ui.selected_channel,
        Some(CHAT),
        "not found going up: the last"
    );
    nav(&mut app, NavAction::Mention(Dir::Previous));
    assert_eq!(app.ui.selected_channel, Some(GENERAL));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    // In the DMs there is no current guild: nothing.
    select(&mut app, None, DM);
    nav(&mut app, NavAction::Unread(Dir::Next));
    nav(&mut app, NavAction::Mention(Dir::Next));
    assert_eq!(at(&app), (None, Some(DM)));
}

#[test]
fn escape_only_when_unread() {
    let mut app = app();
    select(&mut app, Some(GUILD), GENERAL);
    let effects = nav(&mut app, NavAction::MarkChannelRead);
    assert_eq!(acks(&effects), [GENERAL]);
    let effects = nav(&mut app, NavAction::MarkChannelRead);
    assert!(acks(&effects).is_empty(), "read already: {effects:?}");
    select(&mut app, Some(GUILD), STAFF);
    assert!(acks(&nav(&mut app, NavAction::MarkChannelRead)).is_empty());
}

#[test]
fn shift_escape_acks_guild_and_threads() {
    let mut app = app();
    select(&mut app, Some(GUILD), STAFF);
    let mut direct = app.clone();
    let expected = direct.apply(CoreEvent::User(UserAction::MarkGuildRead(GUILD)));
    assert!(
        expected.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::AckReadStates(_),
                ..
            }
        )),
        "{expected:?}"
    );
    let effects = nav(&mut app, NavAction::MarkGuildRead);
    assert_eq!(
        format!("{effects:?}"),
        format!("{expected:?}"),
        "the menu's \"Mark as read\" of the guild"
    );
    // Nothing in the DMs.
    select(&mut app, None, DM);
    assert!(nav(&mut app, NavAction::MarkGuildRead).is_empty());
}

#[test]
fn slots_1_to_9() {
    let mut app = app();
    select(&mut app, Some(GUILD), STAFF);
    nav(&mut app, NavAction::GuildSlot(1));
    assert_eq!(app.ui.selected_guild, None);
    nav(&mut app, NavAction::GuildSlot(2));
    assert_eq!(at(&app), (Some(GUILD), Some(STAFF)));
    // Slot 3 is the unavailable guild: nothing to open.
    nav(&mut app, NavAction::GuildSlot(3));
    assert_eq!(at(&app), (Some(GUILD), Some(STAFF)));
    assert_ne!(app.ui.selected_guild, Some(UNAVAILABLE));
    nav(&mut app, NavAction::GuildSlot(4));
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)));
    for slot in [0, 5, 9, 10] {
        nav(&mut app, NavAction::GuildSlot(slot));
        assert_eq!(at(&app), (Some(GAMING), Some(LFG)), "slot {slot}");
    }
}

#[test]
fn direct_private_selection_preserves_guild_history_without_visiting_old_dm() {
    let notes = Snowflake(1_554_240_000_000_000_001);
    for (target, previous_dm) in [(DM, GROUP), (GROUP, DM), (notes, DM)] {
        let mut app = app();
        assert!(app.channels.by_id.contains_key(&target), "known private destination");
        select(&mut app, None, previous_dm);
        select(&mut app, Some(GUILD), NEWS);
        app.apply(CoreEvent::User(UserAction::SelectChannel(target)));
        assert_eq!(at(&app), (None, Some(target)));
        assert_eq!(app.ui.last_channel_per_guild.get(&Some(GUILD)), Some(&NEWS));
        assert_eq!(app.ui.last_channel_per_guild.get(&None), Some(&target));
        nav(&mut app, NavAction::History(Dir::Previous));
        assert_eq!(at(&app), (Some(GUILD), Some(NEWS)), "no intermediate remembered DM");
        nav(&mut app, NavAction::History(Dir::Next));
        assert_eq!(at(&app), (None, Some(target)));
    }
}

#[test]
fn direct_unknown_selection_does_not_guess_private_scope() {
    let mut app = app();
    select(&mut app, Some(GUILD), NEWS);
    let unknown = Snowflake(1_554_299_999_999_901);
    assert!(!app.channels.by_id.contains_key(&unknown));
    app.apply(CoreEvent::User(UserAction::SelectChannel(unknown)));
    assert_eq!(at(&app), (Some(GUILD), Some(unknown)));
}

#[test]
fn history_back_forward() {
    let mut app = app();
    select(&mut app, Some(GUILD), GENERAL);
    select(&mut app, Some(GUILD), STAFF);
    // A keyboard guild switch lands straight on the channel: one entry.
    nav(&mut app, NavAction::Guild(Dir::Next));
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)));
    nav(&mut app, NavAction::History(Dir::Previous));
    assert_eq!(at(&app), (Some(GUILD), Some(STAFF)));
    nav(&mut app, NavAction::History(Dir::Previous));
    assert_eq!(at(&app), (Some(GUILD), Some(GENERAL)));
    nav(&mut app, NavAction::History(Dir::Previous));
    assert_eq!(at(&app), (Some(GUILD), Some(GENERAL)), "nothing before");
    nav(&mut app, NavAction::History(Dir::Next));
    assert_eq!(at(&app), (Some(GUILD), Some(STAFF)));
    nav(&mut app, NavAction::History(Dir::Next));
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)));
    nav(&mut app, NavAction::History(Dir::Previous));
    // A new visit drops what was ahead.
    select(&mut app, Some(GUILD), NEWS);
    nav(&mut app, NavAction::History(Dir::Next));
    assert_eq!(at(&app), (Some(GUILD), Some(NEWS)), "nothing ahead");
    nav(&mut app, NavAction::History(Dir::Previous));
    assert_eq!(at(&app), (Some(GUILD), Some(STAFF)));
    // A channel deleted since is passed over.
    app.apply(gateway(
        "CHANNEL_DELETE",
        json!({"id": STAFF.to_string(), "guild_id": GUILD.to_string(), "type": 0}),
    ));
    select(&mut app, Some(GUILD), NEWS);
    nav(&mut app, NavAction::History(Dir::Previous));
    assert_eq!(at(&app), (Some(GUILD), Some(GENERAL)));
}

/// What the title bar's back and forward arrows show (#1500): whether a move through the
/// history in that direction lands anywhere, as the keys would.
#[test]
fn history_steps_available_follow_the_history() {
    use flaxative_core::keynav::history_available;
    let mut app = app();
    assert!(!history_available(&app, Dir::Previous));
    assert!(!history_available(&app, Dir::Next));
    select(&mut app, Some(GUILD), GENERAL);
    assert!(
        !history_available(&app, Dir::Previous),
        "one entry: nowhere to go"
    );
    select(&mut app, Some(GUILD), STAFF);
    assert!(history_available(&app, Dir::Previous));
    assert!(!history_available(&app, Dir::Next));
    nav(&mut app, NavAction::History(Dir::Previous));
    assert!(!history_available(&app, Dir::Previous), "at the oldest");
    assert!(history_available(&app, Dir::Next));
    nav(&mut app, NavAction::History(Dir::Next));
    assert!(history_available(&app, Dir::Previous));
    assert!(!history_available(&app, Dir::Next), "at the newest");
    // A channel gone since is no place to go back to.
    nav(&mut app, NavAction::History(Dir::Previous));
    app.apply(gateway(
        "CHANNEL_DELETE",
        json!({"id": STAFF.to_string(), "guild_id": GUILD.to_string(), "type": 0}),
    ));
    assert!(
        !history_available(&app, Dir::Next),
        "only a deleted channel ahead"
    );
}

#[test]
fn current_call_selects_voice_channel() {
    let mut app = app();
    select(&mut app, Some(GAMING), LFG);
    assert!(
        nav(&mut app, NavAction::CurrentCall).is_empty(),
        "not in a call"
    );
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)));
    app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    }));
    assert!(app.voice.connection.target().is_some());
    nav(&mut app, NavAction::CurrentCall);
    assert_eq!(at(&app), (Some(GUILD), Some(HANGOUT)));
}

#[test]
fn mark_top_inbox_read() {
    let mut app = app();
    select(&mut app, None, DM);
    // Unread: "lfg" (newest), "general"; the thread is not a channel of the list's own.
    let effects = nav(&mut app, NavAction::MarkTopInboxRead);
    assert_eq!(acks(&effects), [LFG]);
    let effects = nav(&mut app, NavAction::MarkTopInboxRead);
    assert_eq!(acks(&effects), [GENERAL]);
}

#[test]
fn jump_oldest_unread() {
    let mut app = app();
    select(&mut app, Some(GUILD), GENERAL);
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: (LAST - 9..=LAST)
            .rev()
            .map(|id| message(id, GENERAL))
            .collect(),
    }));
    nav(&mut app, NavAction::JumpOldestUnread);
    let jump = app.chat.nav.jump.expect("a jump");
    assert_eq!(
        (jump.channel_id, jump.message_id),
        (GENERAL, Snowflake(LAST))
    );
    // A read channel has nothing to jump to.
    app.chat.nav.jump = None;
    select(&mut app, None, DM);
    nav(&mut app, NavAction::JumpOldestUnread);
    assert_eq!(app.chat.nav.jump, None);
}

#[test]
fn toggle_guild_dms_and_the_rest() {
    let mut app = app();
    select(&mut app, Some(GAMING), PARTY);
    nav(&mut app, NavAction::ToggleGuildDms);
    assert_eq!(app.ui.selected_guild, None);
    nav(&mut app, NavAction::ToggleGuildDms);
    assert_eq!(
        at(&app),
        (Some(GAMING), Some(PARTY)),
        "back to the last guild"
    );
    // Ctrl+Shift+L: the menu's "Copy channel link".
    let mut direct = app.clone();
    let expected = direct.apply(CoreEvent::User(UserAction::CopyChannelLink(PARTY)));
    assert!(!expected.is_empty());
    let effects = nav(&mut app, NavAction::CopyChannelLink);
    assert_eq!(format!("{effects:?}"), format!("{expected:?}"));
    // Ctrl+Shift+T: the friend picker for a new group; Ctrl+Shift+N: the add-guild modal.
    nav(&mut app, NavAction::StartGroupDm);
    assert!(app.chat.dms.picker.is_some());
    nav(&mut app, NavAction::AddGuild);
    assert!(app.invites.add_guild.is_some());
}

/// #645: a guild opened by itself (a click on its rail item) lands on its last channel,
/// else on its first viewable channel by position, as the original's guild route
/// redirects (`GuildChannelRouter.tsx`); never on no channel at all.
#[test]
fn open_guild_lands_on_last_or_first_channel() {
    let open = |app: &mut App, guild| app.apply(CoreEvent::User(UserAction::OpenGuild(guild)));
    let mut app = app();
    select(&mut app, Some(GAMING), PARTY);
    // Forked was never opened: its first channel by position, as the guild keys.
    open(&mut app, GUILD);
    assert_eq!(at(&app), (Some(GUILD), Some(GENERAL)));
    // One visit on the way: the channel it lands on.
    assert_eq!(
        app.switcher
            .recent_visits
            .iter()
            .map(|visit| visit.channel_id)
            .take(2)
            .collect::<Vec<_>>(),
        vec![GENERAL, PARTY]
    );
    select(&mut app, Some(GUILD), NEWS);
    open(&mut app, GAMING);
    assert_eq!(at(&app), (Some(GAMING), Some(PARTY)), "its last channel");
    open(&mut app, GUILD);
    assert_eq!(at(&app), (Some(GUILD), Some(NEWS)));
    // The guild shown stays on its channel.
    open(&mut app, GUILD);
    assert_eq!(at(&app), (Some(GUILD), Some(NEWS)));
    // A last channel gone since: the first one again.
    app.apply(gateway(
        "CHANNEL_DELETE",
        json!({"id": NEWS.to_string(), "type": 5, "guild_id": GUILD.to_string()}),
    ));
    select(&mut app, Some(GAMING), LFG);
    open(&mut app, GUILD);
    assert_eq!(at(&app), (Some(GUILD), Some(GENERAL)));
    // A guild with nothing to open (an outage) is still selected, as before.
    open(&mut app, UNAVAILABLE);
    assert_eq!(app.ui.selected_guild, Some(UNAVAILABLE));
}

/// #666: a guild never opened lands on its first text, voice or announcement channel, even
/// below a forum (`pickDefaultGuildChannelId`, `ChannelShared.ts:20-42`); on a forum only
/// when it has none of those and its threads are on.
#[test]
fn default_channel_prefers_text_over_forums() {
    const FORUM: Snowflake = Snowflake(1_554_245_931_000_000_003);
    // Gaming: a forum on top, then #lfg and Party.
    let with_forum = |threads: bool, only_forum: bool| {
        app_from(
            local_settings(),
            ready_with(|d| {
                let last = d["guilds"].as_array().map_or(0, |guilds| guilds.len() - 1);
                let gaming = &mut d["guilds"][last];
                let mut forum = gaming["channels"][0].clone();
                forum["id"] = json!(FORUM.to_string());
                forum["name"] = json!("ideas");
                forum["type"] = json!(15);
                forum["position"] = json!(0);
                forum["last_message_id"] = Value::Null;
                if let Some(channels) = gaming["channels"].as_array_mut() {
                    for channel in channels.iter_mut() {
                        channel["position"] = json!(channel["position"].as_u64().unwrap_or(0) + 1);
                    }
                    if only_forum {
                        channels.clear();
                    }
                    channels.insert(0, forum);
                }
                if !threads && let Some(guild) = gaming.as_object_mut() {
                    guild.remove("threads");
                }
            }),
        )
    };
    let open = |app: &mut App| app.apply(CoreEvent::User(UserAction::OpenGuild(GAMING)));

    let mut app = with_forum(true, false);
    open(&mut app);
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)), "text before the forum");

    let mut app = with_forum(true, true);
    open(&mut app);
    assert_eq!(
        at(&app),
        (Some(GAMING), Some(FORUM)),
        "only a forum, threads on"
    );

    let mut app = with_forum(false, true);
    open(&mut app);
    assert_eq!(app.ui.selected_guild, Some(GAMING));
    assert_eq!(app.ui.selected_channel, None, "threads off: no forum");
}
