//! When the overlay is shown (Overlay plan, Task 4; spec §7, and the capture rule of §11):
//! `overlay::visibility::wanted` row by row, driven through `App::apply` with the scrubbed
//! fixtures in `fixtures/`, and `overlay::input`, what the runtime hands the presenter.

use flaxative_core::overlay::{
    CaptureExclusion, HiddenBecause, OverlayAction, OverlayAvailability, OverlayBackend,
    OverlayEvent, OverlaySettingChange, ShowWhen, Unavailable, Verdict, input, wanted,
};
use flaxative_core::persist::PersistResult;
use flaxative_core::shell::{SessionEvent, ShellEvent};
use flaxative_core::voice::stream::GoLive;
use flaxative_core::voice::{
    CaptureCapabilities, CaptureEvent, CaptureSourceInfo, CaptureSources, SourceChoice, SourceKind,
    VoiceConnection, VoiceEvent,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, UserAction};
use fluxer_proto::status::VoiceStatusConnectionState;
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`. Charlie owns "Forked".
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn set(app: &mut App, change: OverlaySettingChange) {
    user(app, UserAction::Overlay(OverlayAction::Set(change)));
}

fn availability(app: &mut App, availability: OverlayAvailability) {
    app.apply(CoreEvent::Overlay(OverlayEvent::Availability(availability)));
}

fn ready(exclusion: CaptureExclusion) -> OverlayAvailability {
    OverlayAvailability::Ready {
        backend: OverlayBackend::LayerShell,
        experimental: false,
        exclusion,
    }
}

fn session(app: &mut App, event: SessionEvent) {
    app.apply(CoreEvent::Shell(ShellEvent::Session(event)));
}

fn capture(app: &mut App, event: CaptureEvent) {
    app.apply(CoreEvent::Capture(event));
}

/// Logged in with the fixtures, the settings loaded.
fn logged_in() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// Asks to join "Hangout": the connection is still `connecting`.
fn start_joining(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
}

/// Joins "Hangout" through the voice reducers, up to the room's `Connected`.
fn join(app: &mut App) {
    start_joining(app);
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
            "mute": false,
            "deaf": false,
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
        }),
    );
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
}

/// The case every row departs from: enabled, a back end that cannot exclude, in a call,
/// another app focused. Shown.
fn shown_app() -> App {
    let mut app = logged_in();
    set(&mut app, OverlaySettingChange::Enabled(true));
    availability(&mut app, ready(CaptureExclusion::NotSupported));
    join(&mut app);
    user(&mut app, UserAction::WindowFocus(false));
    assert_eq!(wanted(&app), Verdict::Shown);
    app
}

fn sources() -> CaptureSources {
    CaptureSources {
        sources: vec![
            CaptureSourceInfo {
                id: "screen-1".to_owned(),
                kind: SourceKind::Screen,
                title: "Screen 1".to_owned(),
                app_name: None,
                pid: None,
                hints: Default::default(),
            },
            CaptureSourceInfo {
                id: "window-2".to_owned(),
                kind: SourceKind::Window,
                title: "Editor".to_owned(),
                app_name: Some("editor".to_owned()),
                pid: Some(4242),
                hints: Default::default(),
            },
        ],
        capabilities: CaptureCapabilities {
            in_app_picker: true,
            window_audio: true,
        },
    }
}

/// Starts this client's own share of `source`, up to the running capture.
fn share(app: &mut App, source: SourceChoice) {
    capture(app, CaptureEvent::Sources(sources()));
    user(app, UserAction::OpenScreenSharePicker { switch: false });
    user(app, UserAction::StartScreenShare(source));
    capture(
        app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    assert!(
        matches!(app.voice.streams.outgoing, GoLive::Live { .. }),
        "{:?}",
        app.voice.streams.outgoing
    );
}

fn hidden(because: HiddenBecause) -> Verdict {
    Verdict::Hidden(because)
}

#[test]
fn enabled_off_hides() {
    let mut app = shown_app();
    set(&mut app, OverlaySettingChange::Enabled(false));
    assert_eq!(wanted(&app), hidden(HiddenBecause::Disabled));
    // Before the settings are loaded nothing is enabled.
    let fresh = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert_eq!(wanted(&fresh), hidden(HiddenBecause::Disabled));
}

#[test]
fn no_back_end_hides() {
    let mut app = shown_app();
    for none in [
        OverlayAvailability::Unknown,
        OverlayAvailability::Unavailable(Unavailable::Gnome),
        OverlayAvailability::Failed("the compositor went away".to_owned()),
    ] {
        availability(&mut app, none.clone());
        assert_eq!(wanted(&app), hidden(HiddenBecause::NoBackend), "{none:?}");
    }
    availability(&mut app, ready(CaptureExclusion::Unknown));
    assert_eq!(wanted(&app), Verdict::Shown);
}

#[test]
fn not_in_a_call_hides() {
    let mut app = logged_in();
    set(&mut app, OverlaySettingChange::Enabled(true));
    availability(&mut app, ready(CaptureExclusion::NotSupported));
    user(&mut app, UserAction::WindowFocus(false));
    assert_eq!(wanted(&app), hidden(HiddenBecause::NotInCall));
    // Still connecting for the first time.
    start_joining(&mut app);
    assert_eq!(wanted(&app), hidden(HiddenBecause::NotInCall));
    // Leaving.
    let mut app = shown_app();
    user(&mut app, UserAction::LeaveVoice);
    assert_eq!(wanted(&app), hidden(HiddenBecause::NotInCall));
}

#[test]
fn reconnecting_is_shown() {
    let mut app = shown_app();
    app.apply(CoreEvent::Voice(VoiceEvent::Reconnecting));
    assert_eq!(wanted(&app), Verdict::Shown);
    // The presenter puts the banner over the rows from the snapshot's state.
    let input = input(&app);
    assert_eq!(
        input.status.map(|status| status.connection_state),
        Some(VoiceStatusConnectionState::Reconnecting)
    );
}

#[test]
fn toggled_hidden_until_pressed_again_or_next_call() {
    let mut app = shown_app();
    user(&mut app, UserAction::Overlay(OverlayAction::ToggleHidden));
    assert_eq!(wanted(&app), hidden(HiddenBecause::Toggled));
    user(&mut app, UserAction::Overlay(OverlayAction::ToggleHidden));
    assert_eq!(wanted(&app), Verdict::Shown);
    user(&mut app, UserAction::Overlay(OverlayAction::ToggleHidden));
    user(&mut app, UserAction::LeaveVoice);
    join(&mut app);
    assert_eq!(wanted(&app), Verdict::Shown, "the next call shows it again");
}

#[test]
fn locked_session_hides() {
    let mut app = shown_app();
    session(&mut app, SessionEvent::Locked);
    assert!(app.machine.overlay.locked);
    assert_eq!(wanted(&app), hidden(HiddenBecause::Locked));
    // Suspending is not a lock: no unlock would follow a resume without one.
    session(&mut app, SessionEvent::Unlocked);
    assert!(!app.machine.overlay.locked);
    assert_eq!(wanted(&app), Verdict::Shown);
    session(&mut app, SessionEvent::Suspending);
    assert_eq!(wanted(&app), Verdict::Shown);
}

#[test]
fn focused_window_hides_only_when_unfocused_is_asked() {
    let mut app = shown_app();
    user(&mut app, UserAction::WindowFocus(true));
    assert!(app.machine.shell.window.shown());
    assert_eq!(wanted(&app), hidden(HiddenBecause::Focused));
    // Focused but minimised or hidden in the tray: not shown, so the rule does not apply.
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .window
        .minimized = true;
    assert_eq!(wanted(&app), Verdict::Shown);
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .window
        .minimized = false;
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .window
        .visible = false;
    assert_eq!(wanted(&app), Verdict::Shown);
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .window
        .visible = true;
    assert_eq!(wanted(&app), hidden(HiddenBecause::Focused));
    // "Whenever I am in a call".
    set(&mut app, OverlaySettingChange::ShowWhen(ShowWhen::Always));
    assert_eq!(wanted(&app), Verdict::Shown);
}

#[test]
fn screen_share_hides_unless_excluded_or_allowed() {
    for source in [
        SourceChoice::Source("screen-1".to_owned()),
        SourceChoice::SystemPicker,
    ] {
        let mut app = shown_app();
        share(&mut app, source.clone());
        assert_eq!(
            wanted(&app),
            hidden(HiddenBecause::SharingScreen),
            "{source:?}"
        );
        // Not known is treated as not supported.
        availability(&mut app, ready(CaptureExclusion::Unknown));
        assert_eq!(wanted(&app), hidden(HiddenBecause::SharingScreen));
        // The OS leaves it out of captures.
        availability(&mut app, ready(CaptureExclusion::Excluded));
        assert_eq!(wanted(&app), Verdict::Shown, "{source:?}");
        // "Show in screen captures".
        availability(&mut app, ready(CaptureExclusion::NotSupported));
        set(&mut app, OverlaySettingChange::InCaptures(true));
        assert_eq!(wanted(&app), Verdict::Shown, "{source:?}");
        set(&mut app, OverlaySettingChange::InCaptures(false));
        assert_eq!(wanted(&app), hidden(HiddenBecause::SharingScreen));
        // The share ends.
        user(&mut app, UserAction::StopScreenShare);
        assert_eq!(wanted(&app), Verdict::Shown, "{source:?}");
    }
}

#[test]
fn window_share_does_not_hide() {
    let mut app = shown_app();
    share(&mut app, SourceChoice::Source("window-2".to_owned()));
    assert_eq!(wanted(&app), Verdict::Shown);
    // A source the list no longer names is taken for a screen.
    let mut app = shown_app();
    share(&mut app, SourceChoice::Source("gone-7".to_owned()));
    assert_eq!(wanted(&app), hidden(HiddenBecause::SharingScreen));
}

#[test]
fn otherwise_shown() {
    let app = shown_app();
    assert_eq!(wanted(&app), Verdict::Shown);
    assert!(wanted(&app).is_shown());
    assert!(!hidden(HiddenBecause::Locked).is_shown());
}

#[test]
fn input_carries_status_settings_and_verdict() {
    let mut app = shown_app();
    set(&mut app, OverlaySettingChange::Opacity(40));
    let input = input(&app);
    assert_eq!(input.verdict, Verdict::Shown);
    assert_eq!(input.settings.opacity, 40);
    assert!(
        !input.opaque,
        "the runtime knows the surface's transparency"
    );
    let status = input.status.expect("logged in");
    let channel = status.channel.expect("in a call");
    assert_eq!(channel.participants.len(), 1);
    assert!(channel.participants[0].is_self);
    // Before login there is no status, and nothing is wanted.
    let fresh = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let input = flaxative_core::overlay::input(&fresh);
    assert!(input.status.is_none());
    assert_eq!(input.verdict, hidden(HiddenBecause::Disabled));
}

#[test]
fn every_reason_has_its_own_words_for_the_log() {
    let all = [
        HiddenBecause::Disabled,
        HiddenBecause::NoBackend,
        HiddenBecause::NotInCall,
        HiddenBecause::Toggled,
        HiddenBecause::Locked,
        HiddenBecause::Focused,
        HiddenBecause::SharingScreen,
        HiddenBecause::NoGame,
        HiddenBecause::Streaming,
        HiddenBecause::GameNotInFront,
    ];
    let words: std::collections::HashSet<_> = all.iter().map(|because| because.reason()).collect();
    assert_eq!(words.len(), all.len());
    assert_eq!(HiddenBecause::Focused.reason(), "Aurora focused");
    assert_eq!(HiddenBecause::NotInCall.reason(), "not in call");
}
