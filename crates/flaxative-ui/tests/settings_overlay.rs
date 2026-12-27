//! Settings → Voice & video → Overlay (Overlay plan, Task 11; spec §9, §6.4, §11): the
//! section drawn from the store's overlay settings and availability, every control sending
//! `UserAction::Overlay(Set(..))`, the preview button `Preview`, the availability notice, the
//! "Display" list and the shortcut hint. The store is driven through `App::apply` with the
//! fixtures.

use flaxative_core::overlay::{
    CaptureExclusion, OFFSET_MAX, OverlayAction, OverlayAvailability, OverlayBackend,
    OverlayCorner, OverlayEvent, OverlayList, OverlayOutput, OverlaySettingChange, OverlaySize,
    ShowWhen, Unavailable,
};
use flaxative_core::shell::ShortcutAction;
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistResult, SettingsTab,
    UserAction,
};
use flaxative_ui::screens::settings::voice_video::overlay::{
    self, CAPTURE_LINUX, CAPTURE_WINDOWS_EXCLUDED, CAPTURE_WINDOWS_HIDDEN, EXPERIMENTAL_NOTE,
    FULLSCREEN_NOTE, Message as OverlayMessage, NO_SHORTCUT, OverlayModel, Platform,
};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel};
use fluxer_proto::GatewayEvent;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// Logged in with the local settings loaded, Settings → Voice & video open.
fn voice_tab() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let frame: Value = serde_json::from_str(READY).expect("fixture frame");
    let ready = GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("typed dispatch");
    app.apply(CoreEvent::Gateway(ready));
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::VoiceVideo,
    ))));
    app
}

fn set(app: &mut App, change: OverlaySettingChange) {
    app.apply(CoreEvent::User(UserAction::Overlay(OverlayAction::Set(
        change,
    ))));
}

fn availability(app: &mut App, availability: OverlayAvailability) {
    app.apply(CoreEvent::Overlay(OverlayEvent::Availability(availability)));
}

fn ready(
    backend: OverlayBackend,
    experimental: bool,
    exclusion: CaptureExclusion,
) -> OverlayAvailability {
    OverlayAvailability::Ready {
        backend,
        experimental,
        exclusion,
    }
}

fn output(name: &str, x: i32) -> OverlayOutput {
    OverlayOutput {
        name: name.to_owned(),
        x,
        y: 0,
        width: 1920,
        height: 1080,
    }
}

/// The page's Overlay panel.
fn overlay_panel(app: &App) -> OverlayModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Overlay(model) => Some(*model),
            _ => None,
        })
        .expect("Voice & video has the Overlay section")
}

/// `assert_eq!` through `Debug`: `UserAction` has no `PartialEq`.
macro_rules! assert_dbg {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
    ($left:expr, $right:expr, $($arg:tt)+) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right), $($arg)+)
    };
}

/// What the settings screen asks of the store for an overlay message.
fn outcome(app: &App, message: OverlayMessage) -> Option<UserAction> {
    match settings::update(Message::Overlay(message), app) {
        Outcome::Action(action) => Some(action),
        Outcome::None => None,
        other => panic!("expected one action or none, got {other:?}"),
    }
}

/// The labels of a dropdown's entries.
fn labels<T>(choices: &[settings::Choice<T>]) -> Vec<String> {
    choices.iter().map(|choice| choice.label.clone()).collect()
}

/// Every setting change the page's controls make, but the main switch.
fn control_changes() -> Vec<OverlaySettingChange> {
    vec![
        OverlaySettingChange::Corner(OverlayCorner::BottomRight),
        OverlaySettingChange::Size(OverlaySize::Large),
        OverlaySettingChange::Opacity(60),
        OverlaySettingChange::OffsetX(120),
        OverlaySettingChange::OffsetY(35),
        OverlaySettingChange::Output(Some("HDMI-A-1".to_owned())),
        OverlaySettingChange::List(OverlayList::SpeakingOnly),
        OverlaySettingChange::ShowWhen(ShowWhen::Always),
        OverlaySettingChange::ShowSelf(false),
        OverlaySettingChange::MediaMarks(false),
        OverlaySettingChange::JoinLeaveNotes(false),
        OverlaySettingChange::InCaptures(true),
    ]
}

#[test]
fn section_follows_audio_and_video() {
    let app = voice_tab();
    let panels = settings::model(&app).panels;
    let audio = panels
        .iter()
        .position(|panel| matches!(panel, Panel::VoiceVideo(_)))
        .expect("audio");
    let video = panels
        .iter()
        .position(|panel| matches!(panel, Panel::ScreenShare(_)))
        .expect("video");
    let overlay = panels
        .iter()
        .position(|panel| matches!(panel, Panel::Overlay(_)))
        .expect("overlay");
    assert!(audio < video && video < overlay, "{panels:?}");
    assert!(
        !panels.iter().any(|panel| matches!(
            panel,
            Panel::Placeholder {
                section: Some("Overlay"),
                ..
            }
        )),
        "the overlay section is built"
    );
}

#[test]
fn controls_disabled_while_off() {
    let mut app = voice_tab();
    let model = overlay_panel(&app);
    assert!(!model.enabled, "off by default (spec §18 Q1)");
    assert!(model.switch_enabled, "the switch itself can be turned on");
    assert!(!model.controls_enabled);
    // The store hears nothing of the disabled controls.
    for change in control_changes() {
        assert_dbg!(
            outcome(&app, OverlayMessage::Set(change.clone())),
            None::<UserAction>,
            "{change:?} while off"
        );
    }
    set(&mut app, OverlaySettingChange::Enabled(true));
    let model = overlay_panel(&app);
    assert!(model.enabled && model.controls_enabled);
}

#[test]
fn each_control_emits_its_change() {
    let mut app = voice_tab();
    set(&mut app, OverlaySettingChange::Enabled(true));
    app.apply(CoreEvent::Overlay(OverlayEvent::Outputs(vec![
        output("DP-1", 0),
        output("HDMI-A-1", 1920),
    ])));
    for change in control_changes() {
        assert_dbg!(
            outcome(&app, OverlayMessage::Set(change.clone())),
            Some(UserAction::Overlay(OverlayAction::Set(change.clone()))),
        );
        set(&mut app, change);
    }
    let model = overlay_panel(&app);
    assert_eq!(model.corner, OverlayCorner::BottomRight);
    assert_eq!(model.size, OverlaySize::Large);
    assert_eq!(model.opacity, 60);
    assert_eq!((model.offset_x, model.offset_y), (120, 35));
    assert_eq!(model.output, Some("HDMI-A-1".to_owned()));
    assert_eq!(model.list, OverlayList::SpeakingOnly);
    assert_eq!(model.show_when, ShowWhen::Always);
    assert!(!model.show_self && !model.media_marks && !model.join_leave_notes);
    assert!(model.in_captures);
    // The switch turns it off again.
    assert_dbg!(
        outcome(
            &app,
            OverlayMessage::Set(OverlaySettingChange::Enabled(false))
        ),
        Some(UserAction::Overlay(OverlayAction::Set(
            OverlaySettingChange::Enabled(false)
        ))),
    );
    // The lists' entries, in the order of the page.
    assert_eq!(
        labels(&model.corners),
        ["Top left", "Top right", "Bottom left", "Bottom right"]
    );
    assert_eq!(labels(&model.sizes), ["Small", "Medium", "Large"]);
    assert_eq!(
        labels(&model.lists),
        ["Everyone in the call", "Only people speaking"]
    );
    assert_eq!(
        labels(&model.whens),
        [
            "Only while Aurora is not focused",
            "Whenever I am in a call",
            "Only while a game is running"
        ]
    );
}

#[test]
fn opacity_outside_the_range_is_not_sent() {
    let mut app = voice_tab();
    set(&mut app, OverlaySettingChange::Enabled(true));
    assert_dbg!(
        outcome(&app, OverlayMessage::Set(OverlaySettingChange::Opacity(10))),
        Some(UserAction::Overlay(OverlayAction::Set(
            OverlaySettingChange::Opacity(30)
        ))),
    );
}

#[test]
fn offset_beyond_the_slider_is_not_sent() {
    let mut app = voice_tab();
    set(&mut app, OverlaySettingChange::Enabled(true));
    assert_dbg!(
        outcome(
            &app,
            OverlayMessage::Set(OverlaySettingChange::OffsetX(u16::MAX))
        ),
        Some(UserAction::Overlay(OverlayAction::Set(
            OverlaySettingChange::OffsetX(OFFSET_MAX)
        ))),
    );
}

#[test]
fn preview_button_emits_preview() {
    let mut app = voice_tab();
    // The preview is how a user sees the placement before turning it on: it works while off.
    let action = outcome(&app, OverlayMessage::Preview).expect("an action");
    assert_dbg!(
        Some(&action),
        Some(&UserAction::Overlay(OverlayAction::Preview))
    );
    assert!(overlay_panel(&app).preview_enabled);
    let effects = app.apply(CoreEvent::User(action));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Overlay(_))),
        "{effects:?}"
    );
}

#[test]
fn unavailable_shows_reason_and_disables_the_switch() {
    for reason in Unavailable::ALL {
        let mut app = voice_tab();
        availability(&mut app, OverlayAvailability::Unavailable(reason));
        let model = overlay_panel(&app);
        assert_eq!(
            model.notice.as_deref(),
            Some(reason.sentence()),
            "{reason:?}"
        );
        assert!(!model.switch_enabled, "{reason:?}");
        assert!(!model.preview_enabled, "{reason:?}");
        assert_dbg!(
            outcome(
                &app,
                OverlayMessage::Set(OverlaySettingChange::Enabled(true))
            ),
            None::<UserAction>
        );
        assert_dbg!(outcome(&app, OverlayMessage::Preview), None::<UserAction>);
        // Turned on before the runtime said so: it can still be turned off.
        set(&mut app, OverlaySettingChange::Enabled(true));
        let model = overlay_panel(&app);
        assert!(model.switch_enabled, "{reason:?}: on can be turned off");
        assert_dbg!(
            outcome(
                &app,
                OverlayMessage::Set(OverlaySettingChange::Enabled(false))
            ),
            Some(UserAction::Overlay(OverlayAction::Set(
                OverlaySettingChange::Enabled(false)
            ))),
        );
    }
    // A failed back end says so, and the switch stays: toggling it is the retry.
    let mut app = voice_tab();
    set(&mut app, OverlaySettingChange::Enabled(true));
    availability(
        &mut app,
        OverlayAvailability::Failed("the surface was lost".to_owned()),
    );
    let model = overlay_panel(&app);
    let notice = model.notice.expect("a notice");
    assert!(notice.contains("the surface was lost"), "{notice}");
    assert!(model.switch_enabled);
    // Not looked yet, or ready: no notice.
    let mut app = voice_tab();
    assert_eq!(overlay_panel(&app).notice, None);
    availability(
        &mut app,
        ready(
            OverlayBackend::LayerShell,
            false,
            CaptureExclusion::NotSupported,
        ),
    );
    assert_eq!(overlay_panel(&app).notice, None);
}

#[test]
fn experimental_note_only_when_flagged() {
    let mut app = voice_tab();
    availability(
        &mut app,
        ready(OverlayBackend::X11, false, CaptureExclusion::NotSupported),
    );
    assert!(!overlay_panel(&app).experimental);
    availability(
        &mut app,
        ready(OverlayBackend::X11, true, CaptureExclusion::NotSupported),
    );
    let model = overlay_panel(&app);
    assert!(model.experimental);
    assert_eq!(EXPERIMENTAL_NOTE, "Experimental on GNOME");
    // The exclusive fullscreen note is Windows', always.
    assert!(!model.fullscreen_note);
    let windows = overlay::model_for(&voice_tab(), Platform::Windows);
    assert!(windows.fullscreen_note);
    assert_eq!(
        FULLSCREEN_NOTE,
        "Not shown over games in exclusive fullscreen. Use borderless or windowed mode."
    );
    availability(
        &mut app,
        ready(OverlayBackend::Windows, false, CaptureExclusion::Excluded),
    );
    let model = overlay_panel(&app);
    assert!(model.fullscreen_note && !model.experimental);
}

#[test]
fn display_list_hidden_with_one_output() {
    let mut app = voice_tab();
    set(&mut app, OverlaySettingChange::Enabled(true));
    assert_eq!(overlay_panel(&app).displays, None, "no output known");
    app.apply(CoreEvent::Overlay(OverlayEvent::Outputs(vec![output(
        "DP-1", 0,
    )])));
    assert_eq!(overlay_panel(&app).displays, None, "one output");
    app.apply(CoreEvent::Overlay(OverlayEvent::Outputs(vec![
        output("DP-1", 0),
        output("HDMI-A-1", 1920),
    ])));
    let model = overlay_panel(&app);
    let displays = model.displays.expect("two outputs: the list");
    let entries: Vec<(Option<String>, String)> = displays
        .iter()
        .map(|choice| (choice.value.clone(), choice.label.clone()))
        .collect();
    assert_eq!(
        entries,
        [
            (None, "Automatic".to_owned()),
            (Some("DP-1".to_owned()), "DP-1".to_owned()),
            (Some("HDMI-A-1".to_owned()), "HDMI-A-1".to_owned()),
        ]
    );
    assert_eq!(model.output, None, "Automatic");
}

#[test]
fn shortcut_hint_shows_combo_or_none() {
    let mut app = voice_tab();
    let model = overlay_panel(&app);
    assert_eq!(model.shortcut.text, "Toggle with Ctrl+Shift+O");
    assert!(
        !format!("{model:?}").contains("Ctrl"),
        "keys are never logged"
    );
    // The link opens Settings → Shortcuts.
    assert_dbg!(
        outcome(&app, OverlayMessage::OpenShortcuts),
        Some(UserAction::OpenSettings(Some(SettingsTab::Keybinds)))
    );
    // Unbound.
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .keybinds
        .custom
        .insert(ShortcutAction::ToggleOverlay, Vec::new());
    assert_eq!(overlay_panel(&app).shortcut.text, NO_SHORTCUT);
    assert_eq!(NO_SHORTCUT, "No shortcut set");
}

#[test]
fn capture_description_per_platform() {
    let app = voice_tab();
    assert_eq!(
        overlay::model_for(&app, Platform::Linux).capture_description,
        CAPTURE_LINUX
    );
    assert!(CAPTURE_LINUX.contains("other apps that record your whole screen"));
    // Windows before the back end said whether it can exclude: what happens without it.
    assert_eq!(
        overlay::model_for(&app, Platform::Windows).capture_description,
        CAPTURE_WINDOWS_HIDDEN
    );
    let mut app = voice_tab();
    availability(
        &mut app,
        ready(OverlayBackend::Windows, false, CaptureExclusion::Excluded),
    );
    let model = overlay_panel(&app);
    assert_eq!(model.platform, Platform::Windows);
    assert_eq!(model.capture_description, CAPTURE_WINDOWS_EXCLUDED);
    availability(
        &mut app,
        ready(OverlayBackend::Windows, false, CaptureExclusion::Unknown),
    );
    assert_eq!(
        overlay_panel(&app).capture_description,
        CAPTURE_WINDOWS_HIDDEN
    );
    for backend in [OverlayBackend::LayerShell, OverlayBackend::X11] {
        availability(
            &mut app,
            ready(backend, false, CaptureExclusion::NotSupported),
        );
        let model = overlay_panel(&app);
        assert_eq!(model.platform, Platform::Linux, "{backend:?}");
        assert_eq!(model.capture_description, CAPTURE_LINUX);
    }
}
