//! The replay corpus of the one-account equivalence tests (multi-instance plan, Tasks 10
//! and 14): the event sequences the core tests build (login, the startup load, chat and the
//! media players, voice and its switches, the window, idle, games, streaming privacy, the
//! shell, the updater, the machine-local settings, timers, logout), and the checks that a
//! client and a store on its own did the same with them. Shared by `client_machine.rs` and
//! `client_records.rs`; each uses part of it.

#![allow(dead_code, reason = "each test binary uses part of the corpus")]

use std::sync::Arc;
use std::time::Duration;

use flaxative_core::games::{GameKey, GamesAvailability, GamesEvent, SeenGame, Source};
use flaxative_core::overlay::OverlayEvent;
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::local::LocalChange;
use flaxative_core::settings::streamer::StreamerEvent;
use flaxative_core::shell::notif_prefs::NotificationPrefsAction;
use flaxative_core::shell::{ShellAction, ShellEvent, TrayAction};
use flaxative_core::update::UpdateAction;
use flaxative_core::voice::{
    AudioDevice, AudioDevices, AudioEvent, DeviceId, VoiceEvent, VoiceSettingChange,
};
use flaxative_core::{
    AccountKey, ApiResult, App, Client, ClientAction, ClientEvent, CoreConfig, CoreEvent, Effect,
    GatewayState, IdleState, LocalSettings, Machine, PersistResult, RegistrationForm, TimerId,
    UserAction,
};
use fluxer_proto::LoginResponse;
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

pub const WELL_KNOWN: &str = include_str!("../../../../fixtures/rest/well_known.json");
pub const LOGIN_OK: &str = include_str!("../../../../fixtures/rest/login_ok.json");
pub const READY: &str = include_str!("../../../../fixtures/gateway/ready.json");
pub const WELL_KNOWN_ACTIVITIES: &str =
    include_str!("../../../../fixtures/gateway/well_known_presence_activities.json");
pub const READY_ACTIVITIES: &str =
    include_str!("../../../../fixtures/gateway/ready_presences_activities.json");
pub const MESSAGE_CREATE: &str = include_str!("../../../../fixtures/gateway/message_create.json");
pub const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../../fixtures/gateway/voice_server_update.json");
pub const LOGIN_MFA: &str = include_str!("../../../../fixtures/rest/login_mfa.json");
pub const REGISTER_OK: &str = include_str!("../../../../fixtures/rest/register_ok.json");

// Ids of `fixtures/gateway/ready.json`.
pub const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
pub const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
pub const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
pub const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
pub const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// A message with a song (made up).
pub const MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_002);
pub const SONG: Snowflake = Snowflake(1_554_250_000_000_000_101);
/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
pub const MINE: &str = "amber-kestrel";
/// 2026-11-21T19:00:00Z.
pub const T0: i64 = 1_795_287_600_000;

pub fn config() -> CoreConfig {
    CoreConfig::new(Url::parse("https://fluxer.forked.io").expect("instance URL"))
}

pub fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

pub fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch"))
}

pub fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

pub fn loaded() -> CoreEvent {
    CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), String::new()),
        cached_ready: None,
    })
}

pub fn login() -> Vec<CoreEvent> {
    vec![
        user(UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(
            serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
        )),
        CoreEvent::Api(ApiResult::Login(
            serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
        )),
        gateway("READY", payload(READY)),
    ]
}

/// A login with an authenticator code: the password, the ticket, the code, the session.
pub fn totp_login() -> Vec<CoreEvent> {
    let LoginResponse::Ok(token) = serde_json::from_str(LOGIN_OK).expect("login_ok fixture") else {
        panic!("login_ok is a session");
    };
    vec![
        user(UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(
            serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
        )),
        CoreEvent::Api(ApiResult::Login(
            serde_json::from_str(LOGIN_MFA).expect("login_mfa fixture"),
        )),
        user(UserAction::SubmitTotp {
            code: "123456".to_owned(),
        }),
        CoreEvent::Api(ApiResult::LoginTotp(token)),
        gateway("READY", payload(READY)),
    ]
}

/// A registration from the login screen; the account it makes is the login fixture's user.
pub fn registration() -> Vec<CoreEvent> {
    vec![
        user(UserAction::OpenRegistration),
        CoreEvent::Api(ApiResult::Discover(
            serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
        )),
        user(UserAction::SubmitRegistration(Box::new(RegistrationForm {
            email: Some("ada@example.com".to_owned()),
            username: None,
            global_name: Some("Ada".to_owned()),
            password: SecretString::from("correct horse battery staple"),
            date_of_birth: None,
            registration_url_code: None,
        }))),
        CoreEvent::Api(ApiResult::Registered(
            serde_json::from_str(REGISTER_OK).expect("register_ok fixture"),
        )),
        gateway("READY", payload(READY)),
    ]
}

/// The gateway drops and resumes the session.
pub fn resume() -> Vec<CoreEvent> {
    vec![
        CoreEvent::GatewayState(GatewayState::Reconnecting),
        CoreEvent::GatewayState(GatewayState::Connecting),
        CoreEvent::GatewayState(GatewayState::Resuming),
        gateway("RESUMED", Value::Null),
        CoreEvent::GatewayState(GatewayState::Ready {
            session_id: "fixture-session".to_owned(),
        }),
    ]
}

/// A click on the notification of the message of `MESSAGE_CREATE` (the store's own event; a
/// client gets it as `ClientAction::NotificationClicked`, see [`client_event`]).
pub fn notification_click() -> CoreEvent {
    user(UserAction::NotificationClicked {
        channel_id: TEXT,
        message_id: Snowflake(1_554_250_000_000_000_002),
        scope: None,
    })
}

/// How the runtime hands `event` to a client whose account `key` it is for: a notification
/// click as the client's own action (`runtime.rs`, `IoEvent::NotificationClicked`), anything
/// else through the account shown.
pub fn client_event(key: AccountKey, event: &CoreEvent) -> ClientEvent {
    match event {
        CoreEvent::User(UserAction::NotificationClicked {
            channel_id,
            message_id,
            scope,
        }) => ClientEvent::Client(ClientAction::NotificationClicked {
            key,
            channel_id: *channel_id,
            message_id: *message_id,
            scope: *scope,
        }),
        event => ClientEvent::Front(event.clone()),
    }
}

pub fn song_message() -> Message {
    serde_json::from_value(json!({
        "id": MESSAGE.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "attachments": [{
            "id": SONG.to_string(),
            "filename": "song.ogg",
            "content_type": "audio/ogg",
            "size": 1000,
            "duration": 180.0,
            "url": format!("https://media.example/attachments/{SONG}/song.ogg"),
            "proxy_url": format!("https://media.example/attachments/{SONG}/song.ogg?proxy"),
        }],
    }))
    .expect("message")
}

pub fn open_text_and_play() -> Vec<CoreEvent> {
    vec![
        user(UserAction::SelectChannel(TEXT)),
        CoreEvent::Api(ApiResult::Messages {
            channel_id: TEXT,
            before: None,
            items: vec![song_message()],
        }),
        user(UserAction::PlayAttachment {
            message_id: MESSAGE,
            attachment_id: SONG,
        }),
    ]
}

pub fn state_json(channel: Option<Snowflake>) -> Value {
    json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": channel.map(|channel| channel.0.to_string()),
        "user_id": CHARLIE.0.to_string(),
        "connection_id": MINE,
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
    })
}

/// Joins "Hangout" all the way to `Connected`.
pub fn join_hangout() -> Vec<CoreEvent> {
    vec![
        user(UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        }),
        gateway("VOICE_STATE_UPDATE", state_json(Some(HANGOUT))),
        gateway("VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE)),
        CoreEvent::Voice(VoiceEvent::Connected),
    ]
}

pub fn devices() -> CoreEvent {
    CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![AudioDevice {
            id: DeviceId("usb-mic".to_owned()),
            name: "USB microphone".to_owned(),
            is_default: true,
        }],
        outputs: vec![AudioDevice {
            id: DeviceId("speakers".to_owned()),
            name: "Speakers".to_owned(),
            is_default: true,
        }],
    }))
}

pub fn idle(seconds: u64) -> CoreEvent {
    CoreEvent::Idle(IdleState {
        idle_for: Duration::from_secs(seconds),
    })
}

pub fn scan(at_ms: u64) -> CoreEvent {
    CoreEvent::Games(GamesEvent::Scan {
        at_ms,
        games: vec![SeenGame {
            key: GameKey::Steam(4_242_420),
            name: "Example Quest".to_owned(),
            source: Source::Steam,
            pids: vec![7],
            started_ms: None,
        }],
    })
}

/// The machine events of the corpus, in an order a session could see them.
pub fn machine_events() -> Vec<CoreEvent> {
    vec![
        devices(),
        user(UserAction::WindowFocus(false)),
        user(UserAction::WindowFocus(true)),
        user(UserAction::SidebarResized(300)),
        user(UserAction::WindowVisible(false)),
        user(UserAction::WindowVisible(true)),
        user(UserAction::SystemReducedMotion(Some(true))),
        CoreEvent::SystemUtcOffset { minutes: 60 },
        user(UserAction::SetVoiceSetting(
            VoiceSettingChange::OutputVolume(80),
        )),
        user(UserAction::SetInputDevice(DeviceId("usb-mic".to_owned()))),
        user(UserAction::PttKey { down: true }),
        user(UserAction::PttKey { down: false }),
        user(UserAction::Settings(SettingsAction::Local(
            LocalChange::Zoom(110),
        ))),
        user(UserAction::Shell(ShellAction::NotificationPrefs(
            NotificationPrefsAction::SetMasterVolume(50),
        ))),
        user(UserAction::Update(UpdateAction::CheckNow)),
        CoreEvent::Games(GamesEvent::Availability(GamesAvailability::Ready)),
        scan(1_795_287_600_000),
        scan(1_795_287_615_000),
        CoreEvent::Streamer(StreamerEvent::Detected(true)),
        CoreEvent::Streamer(StreamerEvent::Detected(false)),
        CoreEvent::Shell(ShellEvent::Displays(Vec::new())),
        CoreEvent::Overlay(OverlayEvent::Outputs(Vec::new())),
        idle(15 * 60),
        idle(0),
        user(UserAction::SetNotificationsEnabled(false)),
        user(UserAction::SetStatusApiEnabled(true)),
    ]
}

/// The corpus: each sequence starts on a new client.
pub fn corpus() -> Vec<(&'static str, Vec<CoreEvent>)> {
    let mut logged_out_machine = vec![loaded()];
    logged_out_machine.extend(machine_events());
    logged_out_machine.extend(login());

    let mut session = vec![loaded(), devices()];
    session.extend(login());
    session.extend(open_text_and_play());
    session.push(gateway("MESSAGE_CREATE", payload(MESSAGE_CREATE)));
    session.push(user(UserAction::DraftChanged {
        channel_id: TEXT,
        text: "hello".to_owned(),
    }));
    session.extend(machine_events());
    session.push(user(UserAction::OpenSettings(None)));
    session.push(user(UserAction::StartMicTest));
    session.push(user(UserAction::StopMicTest));
    session.push(user(UserAction::CloseSettings));
    session.push(user(UserAction::Logout));

    // Signed in with an authenticator code; the gateway resumes; a notification is clicked;
    // later the server rejects the token and the same user signs in again.
    let mut totp = vec![loaded()];
    totp.extend(totp_login());
    totp.push(gateway("MESSAGE_CREATE", payload(MESSAGE_CREATE)));
    totp.extend(resume());
    totp.push(notification_click());
    totp.push(CoreEvent::GatewayState(GatewayState::AuthFailed));
    totp.extend(login());
    totp.push(gateway("MESSAGE_CREATE", payload(MESSAGE_CREATE)));

    let mut registered = vec![loaded()];
    registered.extend(registration());
    registered.push(gateway("MESSAGE_CREATE", payload(MESSAGE_CREATE)));

    let mut voice = vec![loaded(), devices()];
    voice.extend(login());
    voice.extend(join_hangout());
    voice.extend([
        user(UserAction::ToggleSelfMute),
        user(UserAction::ToggleSelfDeaf),
        user(UserAction::ToggleSelfDeaf),
        // A tray row: its follow-up is a machine action.
        user(UserAction::Shell(ShellAction::Tray(TrayAction::ToggleMute))),
        user(UserAction::Shell(ShellAction::Tray(
            TrayAction::ToggleDeafen,
        ))),
        user(UserAction::SetVoiceSetting(
            VoiceSettingChange::ExperimentalE2ee(true),
        )),
        idle(15 * 60),
        idle(0),
        user(UserAction::WindowFocus(false)),
        user(UserAction::LeaveVoice),
        gateway("VOICE_STATE_UPDATE", state_json(None)),
    ]);
    voice.extend(join_hangout());
    voice.push(user(UserAction::Logout));

    vec![
        ("machine events while logged out", logged_out_machine),
        ("a session", session),
        ("voice", voice),
        (
            "an authenticator login, a resume, a click, a rejection",
            totp,
        ),
        ("a registration", registered),
    ]
}

/// The effects as text: `Effect` has no `PartialEq`, its `Debug` shows every field (and no
/// token).
pub fn shown(effects: &[Effect]) -> Vec<String> {
    effects.iter().map(|effect| format!("{effect:?}")).collect()
}

/// The fields of a store that are not compared, each with why. Everything else of the two
/// stores is (review of the multi-instance branch, finding 5):
///
/// - `next_effect_id`: a store on its own counts its effect and timer ids itself, a client
///   counts them for every account; the ids themselves are compared, in the effects.
/// - `account_events`: how many events `App::apply_account` took, a count for tests; a store
///   on its own never runs it.
/// - `machine`: compared on its own ([`same_machine`]), without what only a client keeps.
pub const NOT_COMPARED: [&str; 3] = ["next_effect_id", "account_events", "machine"];

/// The two stores are the same: every field of theirs (private ones included) but
/// [`NOT_COMPARED`], and the machines ([`same_machine`]).
///
/// Most domains have no `PartialEq` (several hold secrets), so a store is compared by its
/// `{:#?}`, field by field. The lines of a field are compared as a sorted list: a `HashMap`
/// lists its entries in an order of its own, which differs between two stores with the same
/// contents.
#[track_caller]
pub fn same_store(solo: &App, client: &App, what: &str) {
    let alone = fields(solo);
    let together = fields(client);
    let names = |fields: &[(String, Vec<String>)]| {
        fields
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&alone), names(&together), "the fields after {what}");
    // Every field of `App` (32 today) is found, private ones included.
    assert!(alone.len() >= 32, "{:?}", names(&alone));
    for ((name, alone), (_, together)) in alone.iter().zip(&together) {
        if NOT_COMPARED.contains(&name.as_str()) {
            continue;
        }
        if alone != together {
            let only_alone: Vec<&String> = alone
                .iter()
                .filter(|line| !together.contains(line))
                .collect();
            let only_together: Vec<&String> = together
                .iter()
                .filter(|line| !alone.contains(line))
                .collect();
            panic!(
                "`{name}` differs after {what}\nalone only: {only_alone:#?}\nclient only: {only_together:#?}"
            );
        }
    }
    same_machine(&solo.machine, &client.machine, what);
}

/// The top-level fields of `app`'s `{:#?}`, in order, each with its lines sorted.
fn fields(app: &App) -> Vec<(String, Vec<String>)> {
    let text = format!("{app:#?}");
    let mut fields: Vec<(String, Vec<String>)> = Vec::new();
    for line in text.lines().skip(1) {
        let top = line.len() - line.trim_start().len() == 4;
        match line.trim_start().split_once(':') {
            Some((name, _))
                if top
                    && name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') =>
            {
                fields.push((name.to_owned(), vec![line.to_owned()]));
            }
            _ => {
                if let Some((_, lines)) = fields.last_mut() {
                    lines.push(line.to_owned());
                }
            }
        }
    }
    for (_, lines) in &mut fields {
        lines.sort();
    }
    fields
}

/// The parts of the machine that only a client keeps, each with why (the rest is compared):
///
/// - `accounts`: what every account is called and how it is (the rail, the labels); a store
///   on its own lists no account.
/// - `appearance`: what the window draws, resolved by the client from the appearance
///   account; a store on its own draws from its own settings.
/// - `front`, only while the store on its own has none: the client puts its one account in
///   front once it is recorded; a store without a front is shown (`App::user_sees`), as
///   the account in front is.
/// - `adding`: the account being added; a store on its own never is, and a client of one
///   account has one only before its first login, the store shown either way.
pub const MACHINE_NOT_COMPARED: [&str; 4] = ["accounts", "appearance", "front", "adding"];

/// The two machines are the same but for [`MACHINE_NOT_COMPARED`].
#[track_caller]
pub fn same_machine(alone: &Machine, together: &Machine, what: &str) {
    let mut together = together.clone();
    together.accounts.clone_from(&alone.accounts);
    together.appearance = alone.appearance.clone();
    if alone.front.is_none() {
        together.front = None;
    }
    together.adding = alone.adding;
    if *alone != together {
        let alone = format!("{alone:#?}");
        let together = format!("{together:#?}");
        let alone: Vec<&str> = alone.lines().collect();
        let together: Vec<&str> = together.lines().collect();
        let first = alone
            .iter()
            .zip(&together)
            .position(|(a, b)| a != b)
            .unwrap_or(alone.len().min(together.len()));
        let from = first.saturating_sub(8);
        panic!(
            "the machine differs after {what}\nalone:\n{}\nclient:\n{}",
            alone[from..(first + 8).min(alone.len())].join("\n"),
            together[from..(first + 8).min(together.len())].join("\n"),
        );
    }
}

pub fn timers(effects: &[Effect]) -> Vec<TimerId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

/// Feeds `event` to both and checks they did the same; returns the timers it started.
#[track_caller]
pub fn step(client: &mut Client, solo: &mut App, name: &str, event: &CoreEvent) -> Vec<TimerId> {
    let alone = solo.apply(event.clone());
    let key = client.shown().key;
    let together = untagged(client.apply(client_event(key, event)));
    assert_eq!(shown(&alone), shown(&together), "{name}: {event:?}");
    let account = &client.shown().app;
    assert!(
        Arc::ptr_eq(&account.machine, client.machine()),
        "{name}: the account reads the client's machine after {event:?}"
    );
    same_store(solo, account, &format!("{name}: {event:?}"));
    timers(&alone)
}

/// Whether `effect` is carried out by an account's own runtime (its API client, gateway,
/// uploads or timers), whatever reducer made it.
pub fn account_kind(effect: &Effect) -> bool {
    matches!(
        effect,
        Effect::Api { .. }
            | Effect::ConnectGateway { .. }
            | Effect::DisconnectGateway
            | Effect::SendGateway(_)
            | Effect::Upload(_)
            | Effect::Schedule { .. }
    )
}

/// The effects without their keys, once every account-kind effect is checked to carry the
/// key of `a1`, the one account (a machine event's included: in phase A1 its host account's
/// reducers make them).
#[track_caller]
pub fn untagged(effects: Vec<(Option<AccountKey>, Effect)>) -> Vec<Effect> {
    for (key, effect) in &effects {
        if account_kind(effect) {
            assert_eq!(*key, Some(AccountKey::FIRST), "{effect:?}");
        }
    }
    effects.into_iter().map(|(_, effect)| effect).collect()
}
