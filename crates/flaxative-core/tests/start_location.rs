//! The app starts where it was closed (#615): the place on screen (a community and its
//! channel, a DM, the home) is kept in `[navigation] last_location` as the original keeps
//! `Location.lastLocation` (`Location.ts`, `useLastLocationPersistence.ts`), and the next
//! start goes back to it once the first `READY` has the data (`RootComponent.tsx`, the
//! restore effect). A place gone since falls back as the original's
//! `abandonUnreachableLastLocation` (`ChannelRouteReachability.ts`): a community the user is
//! no longer in, or a DM that no longer exists, is the home; a channel gone or not viewable
//! in a community still there is the community's default channel
//! (`GuildChannelRouter.tsx`'s `resolveDefaultChannelId`). A fresh profile starts on the
//! home.

use flaxative_core::persist::{LastLocation, NavigationStored};
use flaxative_core::{
    ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    UserAction,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const FIXTURE_TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

/// "Forked", first in `guild_positions`: "general" (0), "news" (1), "staff" (3).
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
/// The unavailable guild of the fixture (an outage: it comes back).
const UNAVAILABLE: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// A second guild, "Gaming": "lfg" (text, 0) and "chill" (text, 1).
const GAMING: Snowflake = Snowflake(1_554_245_914_976_059_400);
const LFG: Snowflake = Snowflake(1_554_245_931_000_000_001);
const CHILL: Snowflake = Snowflake(1_554_245_931_000_000_002);
/// The DM with Ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// Ids nothing has.
const GONE_GUILD: Snowflake = Snowflake(1_554_245_999_000_000_001);
const GONE_CHANNEL: Snowflake = Snowflake(1_554_245_999_000_000_002);
/// Someone else, to own "Gaming" when the user must not see everything in it.
const ADA: u64 = 1_554_240_000_000_000_002;
const VIEW_CHANNEL: u64 = 1 << 10;

/// The `READY` fixture plus the guild "Gaming"; `edit` changes it further.
fn ready_with(edit: impl FnOnce(&mut Value)) -> Value {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut d = frame["d"].clone();
    let template = d["guilds"][0]["channels"][1].clone();
    let channel = |id: Snowflake, name: &str, position: u64| {
        let mut channel = template.clone();
        channel["id"] = json!(id.to_string());
        channel["guild_id"] = json!(GAMING.to_string());
        channel["name"] = json!(name);
        channel["type"] = json!(0);
        channel["position"] = json!(position);
        channel["parent_id"] = Value::Null;
        channel["topic"] = Value::Null;
        channel["last_message_id"] = Value::Null;
        channel
    };
    let mut gaming = d["guilds"][0].clone();
    gaming["id"] = json!(GAMING.to_string());
    gaming["properties"]["id"] = json!(GAMING.to_string());
    gaming["properties"]["name"] = json!("Gaming");
    gaming["channels"] = json!([channel(LFG, "lfg", 0), channel(CHILL, "chill", 1)]);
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
    edit(&mut d);
    d
}

fn ready() -> Value {
    ready_with(|_| {})
}

/// Without "Gaming": the user left it while the app was closed.
fn ready_without_gaming() -> Value {
    ready_with(|d| {
        if let Some(guilds) = d["guilds"].as_array_mut() {
            guilds.retain(|guild| guild["id"] != json!(GAMING.to_string()));
        }
    })
}

fn gaming_index(d: &Value) -> usize {
    d["guilds"]
        .as_array()
        .and_then(|guilds| {
            guilds
                .iter()
                .position(|guild| guild["id"] == json!(GAMING.to_string()))
        })
        .expect("Gaming in the READY")
}

fn gateway_ready(d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch("READY", d).expect("typed dispatch"))
}

fn payload(d: Value) -> ReadyPayload {
    serde_json::from_value(d).expect("READY payload")
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn local_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(615), "status-token-fixture".to_owned())
}

fn settings_at(place: Option<LastLocation>) -> LocalSettings {
    let mut settings = local_settings();
    settings.navigation.last_location = place;
    if let Some(LastLocation {
        guild_id,
        channel_id: Some(channel),
    }) = place
    {
        settings
            .navigation
            .selected_channels
            .insert(guild_id, channel);
    }
    settings
}

fn place(guild: Option<Snowflake>, channel: Option<Snowflake>) -> LastLocation {
    LastLocation {
        guild_id: guild,
        channel_id: channel,
    }
}

fn load(app: &mut App, settings: LocalSettings) {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
}

/// Logs in with a password, up to (not including) the `READY`.
fn log_in(app: &mut App) -> Vec<Effect> {
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    let effects = app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    effects
}

/// A start with `settings`, logged in, `ready` received.
fn start(settings: LocalSettings, ready: Value) -> App {
    let mut app = new_app();
    load(&mut app, settings);
    log_in(&mut app);
    app.apply(gateway_ready(ready));
    app
}

fn at(app: &App) -> (Option<Snowflake>, Option<Snowflake>) {
    (app.ui.selected_guild, app.ui.selected_channel)
}

fn stored(app: &App) -> Option<LastLocation> {
    app.local
        .as_ref()
        .and_then(|settings| settings.navigation.last_location)
}

fn navigation_writes(effects: &[Effect]) -> Vec<NavigationStored> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::Navigation(stored)) => Some(stored.clone()),
            _ => None,
        })
        .collect()
}

fn act(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

#[test]
fn the_place_on_screen_is_written() {
    let mut app = start(local_settings(), ready());
    act(&mut app, UserAction::OpenGuild(GAMING));
    let effects = act(&mut app, UserAction::SelectChannel(CHILL));
    let writes = navigation_writes(&effects);
    assert_eq!(
        writes.last().and_then(|stored| stored.last_location),
        Some(place(Some(GAMING), Some(CHILL))),
        "{writes:?}"
    );
    assert_eq!(stored(&app), Some(place(Some(GAMING), Some(CHILL))));

    // The home (no DM open in the DM list yet): the original keeps `/channels/@me` too.
    act(&mut app, UserAction::SelectGuild(None));
    assert_eq!(at(&app), (None, None));
    assert_eq!(stored(&app), Some(place(None, None)));

    // A DM.
    act(&mut app, UserAction::SelectChannel(DM));
    assert_eq!(stored(&app), Some(place(None, Some(DM))));
}

#[test]
fn starts_on_the_community_and_channel_it_was_closed_on() {
    let app = start(settings_at(Some(place(Some(GAMING), Some(CHILL)))), ready());
    assert_eq!(at(&app), (Some(GAMING), Some(CHILL)));
    assert_eq!(stored(&app), Some(place(Some(GAMING), Some(CHILL))));
    assert_eq!(
        app.ui.last_channel_per_guild.get(&Some(GAMING)),
        Some(&CHILL)
    );
}

#[test]
fn starts_on_the_dm_it_was_closed_on() {
    let app = start(settings_at(Some(place(None, Some(DM)))), ready());
    assert_eq!(at(&app), (None, Some(DM)));
}

#[test]
fn a_fresh_profile_starts_on_the_home() {
    let app = start(local_settings(), ready());
    assert_eq!(at(&app), (None, None));
    // From now on the place is kept: the home.
    assert_eq!(stored(&app), Some(place(None, None)));
}

#[test]
fn closed_on_the_home_starts_on_the_home() {
    let app = start(settings_at(Some(place(None, None))), ready());
    assert_eq!(at(&app), (None, None));
}

#[test]
fn nothing_is_written_before_the_place_is_restored() {
    let mut app = new_app();
    load(
        &mut app,
        settings_at(Some(place(Some(GAMING), Some(CHILL)))),
    );
    // Logged in, the home on screen, no `READY` yet: the stored place must stay.
    let effects = log_in(&mut app);
    assert!(
        navigation_writes(&effects)
            .iter()
            .all(|stored| stored.last_location == Some(place(Some(GAMING), Some(CHILL)))),
        "{effects:?}"
    );
    assert_eq!(stored(&app), Some(place(Some(GAMING), Some(CHILL))));
    app.apply(gateway_ready(ready()));
    assert_eq!(at(&app), (Some(GAMING), Some(CHILL)));
}

#[test]
fn a_community_left_since_falls_back_to_the_home() {
    let app = start(
        settings_at(Some(place(Some(GAMING), Some(CHILL)))),
        ready_without_gaming(),
    );
    assert_eq!(at(&app), (None, None));
    assert_eq!(
        stored(&app),
        Some(place(None, None)),
        "the place is abandoned"
    );

    let app = start(
        settings_at(Some(place(Some(GONE_GUILD), Some(GONE_CHANNEL)))),
        ready(),
    );
    assert_eq!(at(&app), (None, None));
}

#[test]
fn a_dm_gone_since_falls_back_to_the_home() {
    let app = start(settings_at(Some(place(None, Some(GONE_CHANNEL)))), ready());
    assert_eq!(at(&app), (None, None));
    assert_eq!(stored(&app), Some(place(None, None)));
}

#[test]
fn a_channel_gone_since_opens_the_community_on_its_default_channel() {
    let app = start(
        settings_at(Some(place(Some(GAMING), Some(GONE_CHANNEL)))),
        ready(),
    );
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)));
    assert_eq!(stored(&app), Some(place(Some(GAMING), Some(LFG))));
}

#[test]
fn a_channel_no_longer_viewable_opens_the_community_on_its_default_channel() {
    let ready = ready_with(|d| {
        let gaming = gaming_index(d);
        d["guilds"][gaming]["properties"]["owner_id"] = json!(ADA.to_string());
        d["guilds"][gaming]["channels"][1]["permission_overwrites"] = json!([{
            "id": GAMING.to_string(),
            "type": 0,
            "allow": "0",
            "deny": VIEW_CHANNEL.to_string(),
        }]);
    });
    let app = start(settings_at(Some(place(Some(GAMING), Some(CHILL)))), ready);
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)));
}

#[test]
fn a_community_in_an_outage_is_kept() {
    let app = start(
        settings_at(Some(place(Some(UNAVAILABLE), Some(GONE_CHANNEL)))),
        ready(),
    );
    assert_eq!(app.ui.selected_guild, Some(UNAVAILABLE));
}

#[test]
fn a_community_without_a_channel_open_is_restored_on_its_default_channel() {
    let app = start(settings_at(Some(place(Some(GUILD), None))), ready());
    assert_eq!(at(&app), (Some(GUILD), Some(GENERAL)));
}

#[test]
fn the_restore_happens_once_per_start() {
    let mut app = start(settings_at(Some(place(Some(GAMING), Some(CHILL)))), ready());
    act(&mut app, UserAction::OpenGuild(GUILD));
    act(&mut app, UserAction::SelectChannel(NEWS));
    // A later `READY` (a new session after a disconnect) leaves the user where they are.
    app.apply(gateway_ready(ready()));
    assert_eq!(at(&app), (Some(GUILD), Some(NEWS)));
}

#[test]
fn a_new_login_restores_the_place_again() {
    let mut app = start(settings_at(Some(place(Some(GAMING), Some(CHILL)))), ready());
    act(&mut app, UserAction::Logout);
    assert_eq!(at(&app), (None, None));
    log_in(&mut app);
    app.apply(gateway_ready(ready()));
    assert_eq!(at(&app), (Some(GAMING), Some(CHILL)));
}

/// Startup with a stored token and the cached `READY`, up to the answer to `Me`.
fn restored_from_cache(settings: LocalSettings, cached: Value) -> App {
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let mut app = new_app();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: Some(SecretString::from(FIXTURE_TOKEN)),
        settings,
        cached_ready: Some(Box::new(payload(cached.clone()))),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    let me = payload(cached).user;
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
    assert!(app.stale);
    app
}

#[test]
fn known_private_history_under_guild_is_repaired_on_live_and_cached_restore() {
    let unknown = Snowflake(1_554_299_999_999_902);
    for cached in [false, true] {
        let mut settings = settings_at(Some(place(Some(GUILD), Some(DM))));
        settings.navigation.selected_channels.insert(Some(UNAVAILABLE), unknown);
        let mut app = if cached {
            restored_from_cache(settings, ready())
        } else {
            start(settings, ready())
        };
        assert_eq!(at(&app), (Some(GUILD), Some(GENERAL)), "cached: {cached}");
        assert_eq!(app.ui.last_channel_per_guild.get(&Some(GUILD)), Some(&GENERAL));
        assert_eq!(app.ui.last_channel_per_guild.get(&Some(UNAVAILABLE)), Some(&unknown));
        if cached {
            app.apply(gateway_ready(ready()));
        }
        assert_eq!(app.ui.last_channel_per_guild.get(&Some(GUILD)), Some(&GENERAL));
        assert_eq!(app.ui.last_channel_per_guild.get(&Some(UNAVAILABLE)), Some(&unknown));
        assert_eq!(stored(&app), Some(place(Some(GUILD), Some(GENERAL))));
    }
}

#[test]
fn the_cached_ready_restores_the_place_at_once() {
    let mut app = restored_from_cache(settings_at(Some(place(Some(GAMING), Some(CHILL)))), ready());
    assert_eq!(
        at(&app),
        (Some(GAMING), Some(CHILL)),
        "before the live READY"
    );
    app.apply(gateway_ready(ready()));
    assert_eq!(at(&app), (Some(GAMING), Some(CHILL)), "and after it");
    assert_eq!(stored(&app), Some(place(Some(GAMING), Some(CHILL))));
}

#[test]
fn the_live_ready_abandons_a_place_gone_since_the_cache() {
    let mut app = restored_from_cache(settings_at(Some(place(Some(GAMING), Some(CHILL)))), ready());
    assert_eq!(at(&app), (Some(GAMING), Some(CHILL)));
    app.apply(gateway_ready(ready_without_gaming()));
    assert_eq!(at(&app), (None, None));
    assert_eq!(stored(&app), Some(place(None, None)));
}

#[test]
fn the_live_ready_opens_the_default_channel_for_a_channel_gone_since_the_cache() {
    let mut app = restored_from_cache(settings_at(Some(place(Some(GAMING), Some(CHILL)))), ready());
    let live = ready_with(|d| {
        let gaming = gaming_index(d);
        if let Some(channels) = d["guilds"][gaming]["channels"].as_array_mut() {
            channels.retain(|channel| channel["id"] != json!(CHILL.to_string()));
        }
    });
    app.apply(gateway_ready(live));
    assert_eq!(at(&app), (Some(GAMING), Some(LFG)));
}

#[test]
fn a_place_missing_from_the_cache_waits_for_the_live_ready() {
    // Joined during the last session, after the `READY` that was cached.
    let mut app = restored_from_cache(
        settings_at(Some(place(Some(GAMING), Some(CHILL)))),
        ready_without_gaming(),
    );
    assert_eq!(at(&app), (None, None));
    assert_eq!(
        stored(&app),
        Some(place(Some(GAMING), Some(CHILL))),
        "not abandoned on the cache alone"
    );
    app.apply(gateway_ready(ready()));
    assert_eq!(at(&app), (Some(GAMING), Some(CHILL)));
}

/// An active thread of #general, in the guild's `threads` of the `READY`.
const THREAD: Snowflake = Snowflake(1_554_245_999_000_000_100);
/// "Hangout", the voice channel of "Forked".
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

fn ready_with_thread() -> Value {
    ready_with(|d| {
        d["guilds"][0]["threads"] = json!([{
            "id": THREAD.to_string(),
            "type": 11,
            "guild_id": GUILD.to_string(),
            "parent_id": GENERAL.to_string(),
            "owner_id": ADA.to_string(),
            "name": "a thread",
            "last_message_id": null,
            "rate_limit_per_user": 0,
            "flags": 0,
            "thread_metadata": {
                "archived": false,
                "auto_archive_duration": 4320,
                "archive_timestamp": "2026-11-12T09:35:00.000Z",
                "locked": false,
                "create_timestamp": "2026-11-12T09:35:00.000Z"
            },
            "message_count": 0,
            "member_count": 1
        }]);
    })
}

#[test]
fn starts_on_the_thread_it_was_closed_on() {
    let app = start(
        settings_at(Some(place(Some(GUILD), Some(THREAD)))),
        ready_with_thread(),
    );
    assert_eq!(at(&app), (Some(GUILD), Some(THREAD)));
}

/// The cached `READY` fills the guilds and channels, not the threads (they come with the
/// live one): a thread as the place waits for the live `READY` instead of giving way to
/// the guild's default channel, which the live `READY` then kept.
#[test]
fn a_thread_waits_for_the_live_ready() {
    let mut app = restored_from_cache(
        settings_at(Some(place(Some(GUILD), Some(THREAD)))),
        ready_with_thread(),
    );
    assert_ne!(
        at(&app),
        (Some(GUILD), Some(GENERAL)),
        "not the default channel in place of the thread"
    );
    assert_eq!(
        stored(&app),
        Some(place(Some(GUILD), Some(THREAD))),
        "not abandoned on the cache alone"
    );
    app.apply(gateway_ready(ready_with_thread()));
    assert_eq!(at(&app), (Some(GUILD), Some(THREAD)), "with the live READY");
    assert_eq!(stored(&app), Some(place(Some(GUILD), Some(THREAD))));
}

#[test]
fn starts_on_the_voice_channel_it_was_closed_on() {
    let app = start(
        settings_at(Some(place(Some(GUILD), Some(HANGOUT)))),
        ready(),
    );
    assert_eq!(at(&app), (Some(GUILD), Some(HANGOUT)));
    let mut app = restored_from_cache(
        settings_at(Some(place(Some(GUILD), Some(HANGOUT)))),
        ready(),
    );
    assert_eq!(
        at(&app),
        (Some(GUILD), Some(HANGOUT)),
        "before the live READY"
    );
    app.apply(gateway_ready(ready()));
    assert_eq!(at(&app), (Some(GUILD), Some(HANGOUT)), "and after it");
}
