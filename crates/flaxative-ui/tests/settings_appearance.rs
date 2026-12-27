//! Settings → Themes, Appearance and Language (Settings plan Task 12; spec §3.2 rows 1, 2, 7,
//! 9–14, 16, 21, 22; §6.3, §7): the pages' rows in the original's order with its strings,
//! what each control sends, and the preview drawn from the store as it is shown (the writes on
//! their way included). The store is driven through `App::apply` with the fixtures; the views
//! run through iced's widget protocol with the software renderer.

use flaxative_core::MachineSettings;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::appearance::{
    AppearanceAction, FONT_SIZE_STOPS, GROUP_SPACING_STOPS,
};
use flaxative_core::{ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, PersistOp};
use flaxative_core::{SettingsTab, UserAction};
use flaxative_ui::screens::settings::appearance::{self, AppearancePanel};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel, State, language, themes};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::prefs::{ChannelTypingIndicatorMode, ChannelTypingMode, SyncedPreferences};
use fluxer_proto::{GatewayEvent, Theme as ThemeChoice, TimeFormat, TimestampFormat};
use iced::keyboard::{self, key};
use iced::{Event, Point, mouse};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

mod headless;
use headless::Harness;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// Logged in as charlie with the local settings loaded, the settings open on `tab`.
fn app_on(tab: SettingsTab) -> App {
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
        password: SecretString::from("made up"),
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
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(tab))));
    app
}

/// Runs a settings message through the screen's state, `update_with` and the store; returns
/// the store's effects.
fn act(app: &mut App, state: &mut State, message: Message) -> Vec<Effect> {
    settings::apply_local(state, &message);
    match settings::update_with(state, message, app) {
        Outcome::Action(action) => app.apply(CoreEvent::User(action)),
        Outcome::Actions(actions) => actions
            .into_iter()
            .flat_map(|action| app.apply(CoreEvent::User(action)))
            .collect(),
        Outcome::None => Vec::new(),
        other => panic!("expected an action, got {other:?}"),
    }
}

/// [`act`], then the server takes every write it sent as it is, so that the next write
/// goes out (the queue keeps one request in flight).
fn act_saved(app: &mut App, state: &mut State, message: Message) -> Vec<Effect> {
    let effects = act(app, state, message);
    for effect in &effects {
        if let Effect::Api {
            req: ApiRequest::WriteUserSettings { seq, .. },
            ..
        } = effect
        {
            let settings = app
                .user_settings
                .queue
                .settings()
                .cloned()
                .expect("the account's settings");
            app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
                seq: *seq,
                settings: Box::new(settings),
            }));
        }
    }
    // The queue's spacing between two sends runs out.
    for effect in &effects {
        if let Effect::Schedule { id, .. } = effect {
            app.apply(CoreEvent::Timer(*id));
        }
    }
    effects
}

/// The account writes among `effects`.
fn writes(effects: &[Effect]) -> Vec<&UserSettingsPatch> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::WriteUserSettings { patch, .. },
                ..
            } => Some(&**patch),
            _ => None,
        })
        .collect()
}

/// The synced preferences a write sends.
fn prefs_sent(patch: &UserSettingsPatch) -> SyncedPreferences {
    SyncedPreferences::decode(
        patch
            .synced_preferences
            .as_ref()
            .expect("a synced member")
            .as_deref()
            .unwrap_or(""),
    )
    .expect("decodes")
}

/// The local settings saved among `effects`.
fn saved(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

/// Another device changed the account's synced preferences to `prefs`.
fn remote_prefs(app: &mut App, prefs: &SyncedPreferences) {
    let mut settings = app
        .user_settings
        .queue
        .settings()
        .cloned()
        .expect("the account's settings");
    settings.apply(&UserSettingsPatch {
        synced_preferences: Some(Some(prefs.encode())),
        ..UserSettingsPatch::default()
    });
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        settings,
    )));
}

/// The texts of the settings screen as it is drawn now.
fn screen_texts(app: &App, state: &State) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(app, state));
    harness.texts(&mut frame)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

fn press(named: key::Named) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(named),
        modified_key: keyboard::Key::Named(named),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

/// Where swatch `index` of the Themes page, drawn alone, has its middle: the section's
/// title (18 px × 1.3), the 16 px gap, the tick's 4 px outset, then 56 px swatches 12 px
/// apart.
fn swatch_at(index: u8) -> Point {
    let x = f32::from(index) * 68.0 + 28.0;
    Point::new(x, 18.0 * 1.3 + 16.0 + 4.0 + 28.0)
}

fn appearance_panels(app: &App) -> Vec<Panel> {
    settings::model(app).panels
}

fn messages_page(app: &App) -> settings_pages::AppearancePage {
    appearance_panels(app)
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Appearance(AppearancePanel::Messages(page)) => Some(page),
            _ => None,
        })
        .expect("the Messages section")
}

// --- Themes ------------------------------------------------------------------------------

#[test]
fn five_swatches_with_the_originals_tooltips() {
    // `ThemeSelector.tsx:82-133`, in its order; System as the desktop prefers.
    let dark = themes::swatches(true);
    assert_eq!(dark.map(|swatch| swatch.theme), themes::ORDER);
    assert_eq!(
        dark.map(|swatch| swatch.tooltip),
        [
            "Use dark theme",
            "Use legacy dark theme (original neutral gray palette)",
            "Use coal theme (pitch-black surfaces)",
            "Use light theme",
            "System: dark theme (automatically sync with your system's dark/light preference)",
        ]
    );
    assert_eq!(
        dark.map(|swatch| swatch.label),
        [
            "Dark theme",
            "Dark (legacy) theme",
            "Coal theme",
            "Light theme",
            "System theme",
        ]
    );
    assert_eq!(
        dark.map(|swatch| swatch.light),
        [false, false, false, true, false]
    );
    let light = themes::swatches(false);
    assert_eq!(
        light[4].tooltip,
        "System: light theme (automatically sync with your system's dark/light preference)"
    );
    assert!(light[4].light);
    // Nothing reported (Linux today, #1201) is dark, as the shell resolves "System".
    assert!(themes::system_is_dark(None));
    assert!(themes::system_is_dark(Some(iced::theme::Mode::Dark)));
    assert!(!themes::system_is_dark(Some(iced::theme::Mode::Light)));
    assert!(!themes::system_is_dark(Some(iced::theme::Mode::None)));

    // Resting on a swatch opens its tooltip; between two swatches, nothing.
    let app = app_on(SettingsTab::Themes);
    let model = themes::model(&app);
    let mut harness = Harness::new();
    let rest = |harness: &mut Harness, at: Point| {
        let mut frame = harness.frame(themes::view(&model, &app));
        harness.event(
            &mut frame,
            at,
            &Event::Mouse(mouse::Event::CursorMoved { position: at }),
        );
        harness.overlay(&mut frame).is_some()
    };
    for index in 0..5 {
        assert!(rest(&mut harness, swatch_at(index)), "swatch {index}");
    }
    let between = Point::new(64.0, swatch_at(0).y);
    assert!(!rest(&mut harness, between));
}

#[test]
fn arrow_keys_cycle_the_swatches() {
    assert_eq!(
        themes::cycle(ThemeChoice::Dark, true),
        ThemeChoice::DarkLegacy
    );
    assert_eq!(themes::cycle(ThemeChoice::Light, true), ThemeChoice::System);
    assert_eq!(themes::cycle(ThemeChoice::System, true), ThemeChoice::Dark);
    assert_eq!(themes::cycle(ThemeChoice::Dark, false), ThemeChoice::System);

    let app = app_on(SettingsTab::Themes);
    let mut harness = Harness::new();
    let model = themes::model(&app);
    assert_eq!(model.selected, ThemeChoice::Dark);
    let mut frame = harness.frame(themes::view(&model, &app));
    // Before a swatch has been pressed, the keys are not the group's.
    assert!(
        harness
            .event(&mut frame, swatch_at(0), &press(key::Named::ArrowRight))
            .is_empty()
    );
    let clicked = harness.click(&mut frame, swatch_at(2), mouse::Button::Left);
    assert_eq!(clicked, [themes::Message::Pick(ThemeChoice::Coal)]);
    assert_eq!(
        harness.event(&mut frame, swatch_at(2), &press(key::Named::ArrowRight)),
        [themes::Message::Pick(ThemeChoice::DarkLegacy)],
        "from the swatch chosen in the store"
    );
    assert_eq!(
        harness.event(&mut frame, swatch_at(2), &press(key::Named::ArrowLeft)),
        [themes::Message::Pick(ThemeChoice::System)],
        "wrapping around"
    );
    // The next frame (System chosen) keeps the keyboard.
    let tree = frame.into_tree();
    let model = themes::ThemesModel {
        selected: ThemeChoice::System,
        ..model
    };
    let mut frame = harness.frame_after(themes::view(&model, &app), tree);
    assert_eq!(
        harness.event(&mut frame, swatch_at(4), &press(key::Named::ArrowRight)),
        [themes::Message::Pick(ThemeChoice::Dark)]
    );
    // A press elsewhere takes it away.
    harness.click(&mut frame, Point::new(600.0, 500.0), mouse::Button::Left);
    assert!(
        harness
            .event(&mut frame, swatch_at(4), &press(key::Named::ArrowRight))
            .is_empty()
    );
}

#[test]
fn picking_a_swatch_emits_the_theme_change() {
    let mut app = app_on(SettingsTab::Themes);
    let mut state = State::default();
    assert!(matches!(
        settings::update(
            Message::Themes(themes::Message::Pick(ThemeChoice::Coal)),
            &app
        ),
        Outcome::Action(UserAction::Settings(SettingsAction::Appearance(
            AppearanceAction::SetTheme(ThemeChoice::Coal)
        )))
    ));
    let effects = act(
        &mut app,
        &mut state,
        Message::Themes(themes::Message::Pick(ThemeChoice::Coal)),
    );
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].theme, Some(ThemeChoice::Coal));
    assert_eq!(themes::model(&app).selected, ThemeChoice::Coal);
    assert_eq!(
        flaxative_ui::app::app_theme(&app, None).id(),
        flaxative_ui::theme::ThemeId::Coal
    );
    // The swatch already chosen sends nothing.
    assert!(matches!(
        settings::update(
            Message::Themes(themes::Message::Pick(ThemeChoice::Coal)),
            &app
        ),
        Outcome::None
    ));
    // System is selectable; with no scheme reported it draws Dark (#1201).
    act(
        &mut app,
        &mut state,
        Message::Themes(themes::Message::Pick(ThemeChoice::System)),
    );
    assert_eq!(themes::model(&app).selected, ThemeChoice::System);
    assert_eq!(
        flaxative_ui::app::app_theme(&app, None).id(),
        flaxative_ui::theme::ThemeId::Dark
    );
}

#[test]
fn sync_switch_emits_and_explains() {
    let mut app = app_on(SettingsTab::Themes);
    let mut state = State::default();
    let texts = screen_texts(&app, &state);
    assert!(has(&texts, "Sync theme across devices"), "{texts:?}");
    assert!(has(
        &texts,
        "Theme changes sync to all your devices. Off keeps this device on its own theme."
    ));
    assert!(themes::model(&app).sync);

    let effects = act(
        &mut app,
        &mut state,
        Message::Themes(themes::Message::Sync(false)),
    );
    let local = saved(&effects).expect("the local settings are saved");
    assert!(!local.appearance.theme_sync);
    assert_eq!(local.appearance.local_theme, ThemeChoice::Dark);
    assert!(!themes::model(&app).sync);
    // Off, a swatch is this machine's only.
    let effects = act(
        &mut app,
        &mut state,
        Message::Themes(themes::Message::Pick(ThemeChoice::Light)),
    );
    assert!(writes(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        saved(&effects).map(|local| local.appearance.local_theme),
        Some(ThemeChoice::Light)
    );
    assert_eq!(themes::model(&app).selected, ThemeChoice::Light);
}

#[test]
fn custom_themes_sentence_is_shown_and_nothing_else() {
    let app = app_on(SettingsTab::Themes);
    let panels = settings::model(&app).panels;
    assert_eq!(panels, [Panel::Themes(themes::model(&app))]);
    let mut harness = Harness::new();
    let mut frame = harness.frame(themes::view(&themes::model(&app), &app));
    assert_eq!(
        harness.texts(&mut frame),
        [
            "Base theme",
            "Sync theme across devices",
            "Theme changes sync to all your devices. Off keeps this device on its own theme.",
            "Custom themes are not available in Aurora yet.",
        ]
    );
    let texts = screen_texts(&app, &State::default());
    for later in [
        "Your themes",
        "This account",
        "Colors and fonts",
        "Quick CSS",
    ] {
        assert!(!has(&texts, later), "{later}: {texts:?}");
    }
}

// --- Appearance --------------------------------------------------------------------------

#[test]
fn active_now_toggle_drives_the_friends_sidebar_and_syncs() {
    use flaxative_ui::screens::main::{friends, media};

    let mut app = app_on(SettingsTab::Appearance);
    let mut state = State::default();
    assert!(has(
        &screen_texts(&app, &state),
        appearance::SHOW_ACTIVE_NOW
    ));
    assert_eq!(
        appearance::model(&app, "active-now"),
        Some(AppearancePanel::ActiveNow {
            shown: true,
            writable: true
        }),
    );

    let page = friends::State::default();
    let mut images = media::State::default();
    let mut harness = Harness::new();
    images.window_width = Some(1100.0);
    let mut frame = harness.frame(friends::view(&app, &page, &images));
    assert!(!has(&harness.texts(&mut frame), "Active Now"));
    drop(frame);
    images.window_width = Some(1280.0);
    let mut frame = harness.frame(friends::view(&app, &page, &images));
    assert!(has(&harness.texts(&mut frame), "Active Now"));
    drop(frame);

    let effects = act_saved(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::ShowActiveNow(false)),
    );
    let changes = writes(&effects);
    assert_eq!(changes.len(), 1);
    assert!(!prefs_sent(changes[0]).privacy.show_active_now_value());
    let mut frame = harness.frame(friends::view(&app, &page, &images));
    assert!(!has(&harness.texts(&mut frame), "Active Now"));
    drop(frame);

    let mut preferences = app.user_settings.queue.prefs().expect("prefs").clone();
    preferences.privacy.set_show_active_now(true);
    remote_prefs(&mut app, &preferences);
    let mut frame = harness.frame(friends::view(&app, &page, &images));
    assert!(has(&harness.texts(&mut frame), "Active Now"));
}

#[test]
fn active_now_card_joins_silently_and_rejects_stale_activity() {
    use flaxative_ui::screens::main::friends;
    use fluxer_proto::Snowflake;
    use serde_json::json;

    let mut app = app_on(SettingsTab::Appearance);
    app.ui.selected_guild = None;
    app.ui.selected_channel = None;
    let friend = Snowflake(1554240000000000002);
    let channel = Snowflake(1554246065299914752);
    let mut page = friends::State::default();
    let relationship = |share| {
        ApiResult::Relationships(
            serde_json::from_value(json!([
                { "id": friend, "type": 1, "friend_shares_voice_activity": share },
            ]))
            .expect("synthetic relationship"),
        )
    };
    app.apply(CoreEvent::Api(relationship(true)));
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "VOICE_STATE_UPDATE",
            json!({
                "user_id": friend, "channel_id": channel, "connection_id": "test-active-now",
            }),
        )
        .expect("synthetic voice update"),
    ));
    let actions = friends::update(
        &mut page,
        friends::Message::JoinActivity(channel),
        &app,
        false,
    );
    assert!(matches!(actions.as_slice(), [
        UserAction::SelectGuild(None),
        UserAction::SelectChannel(open),
        UserAction::JoinVoice { guild_id: None, channel_id },
    ] if *open == channel && *channel_id == channel));
    app.apply(CoreEvent::Api(relationship(false)));
    assert!(
        friends::update(
            &mut page,
            friends::Message::JoinActivity(channel),
            &app,
            false
        )
        .is_empty()
    );
}

#[test]
fn appearance_app_font_is_a_device_setting_and_not_an_account_write() {
    use flaxative_core::settings::local::AppFontKind;
    let mut app = app_on(SettingsTab::Appearance);
    let mut state = State::default();
    assert_eq!(settings_pages::app_font(&app), AppFontKind::FluxerSans);
    for (on, expected) in [
        (true, AppFontKind::System),
        (false, AppFontKind::FluxerSans),
    ] {
        let effects = act(
            &mut app,
            &mut state,
            Message::Appearance(appearance::Message::UseSystemFont(on)),
        );
        assert!(writes(&effects).is_empty());
        assert_eq!(
            saved(&effects).expect("machine save").appearance.app_font,
            expected
        );
        assert_eq!(
            appearance::model(&app, "app-font"),
            Some(AppearancePanel::AppFont {
                kind: expected,
                writable: true,
            })
        );
        assert!(
            act(
                &mut app,
                &mut state,
                Message::Appearance(appearance::Message::UseSystemFont(on)),
            )
            .is_empty()
        );
    }
    let mut harness = Harness::new();
    let panel = appearance::model(&app, "app-font").expect("built");
    let mut frame = harness.frame(appearance::view(&panel, &app, &state.appearance, None));
    let texts = harness.texts(&mut frame);
    assert!(has(&texts, "App font"));
    assert!(has(&texts, "Use system font"));
}

#[test]
fn appearance_links_to_themes() {
    let app = app_on(SettingsTab::Appearance);
    let panels = appearance_panels(&app);
    // The original's order; no High dynamic range, the font size inside Messages.
    let shape: Vec<String> = panels
        .iter()
        .map(|panel| match panel {
            Panel::Appearance(AppearancePanel::Theme) => "theme".to_owned(),
            Panel::Appearance(AppearancePanel::Zoom { .. }) => "zoom".to_owned(),
            Panel::Appearance(AppearancePanel::AppFont { .. }) => "app font".to_owned(),
            Panel::Appearance(AppearancePanel::Messages(_)) => "messages".to_owned(),
            Panel::Appearance(AppearancePanel::Interface { .. }) => "interface".to_owned(),
            Panel::Appearance(AppearancePanel::ChannelList { .. }) => "channel list".to_owned(),
            Panel::Appearance(AppearancePanel::ActiveNow { .. }) => "active now".to_owned(),
            Panel::Placeholder { section, .. } => format!("later: {section:?}"),
            // Settings plan Task 22.
            Panel::StreamingPrivacy(_) => "streaming privacy".to_owned(),
            // #1500.
            Panel::Appearance(AppearancePanel::Window { .. }) => "window".to_owned(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        shape,
        [
            "theme",
            "zoom",
            "app font",
            "messages",
            "interface",
            "channel list",
            "active now",
            "streaming privacy",
            "window",
        ]
    );
    assert_eq!(
        format!(
            "{}{}{}",
            appearance::THEMES_LINK_BEFORE,
            appearance::THEMES_LINK,
            appearance::THEMES_LINK_AFTER
        ),
        "You can pick a dark or light theme and change colors and quick CSS in \"Themes\"."
    );
    assert!(matches!(
        settings::update(Message::Appearance(appearance::Message::OpenThemes), &app),
        Outcome::Action(UserAction::OpenSettings(Some(SettingsTab::Themes)))
    ));
    let mut state = State::default();
    assert!(matches!(
        settings::update_with(
            &mut state,
            Message::Appearance(appearance::Message::OpenThemes),
            &app
        ),
        Outcome::Action(UserAction::OpenSettings(Some(SettingsTab::Themes)))
    ));
    let texts = screen_texts(&app, &state);
    assert!(has(&texts, "Theme"), "{texts:?}");
    assert!(
        !texts
            .iter()
            .any(|text| text.contains("Dark is the only theme")),
        "the Foundation sentence is gone"
    );
}

#[test]
fn zoom_slider_sends_on_release_and_reset_works() {
    let mut app = app_on(SettingsTab::Appearance);
    let mut state = State::default();
    // Dragging sends nothing; letting go sends the value.
    assert!(
        act(
            &mut app,
            &mut state,
            Message::Appearance(appearance::Message::Zoom(140))
        )
        .is_empty()
    );
    assert!(
        act(
            &mut app,
            &mut state,
            Message::Appearance(appearance::Message::Zoom(150))
        )
        .is_empty()
    );
    assert_eq!(state.appearance.zoom_drag, Some(150));
    let effects = act(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::ZoomReleased),
    );
    assert_eq!(
        saved(&effects).map(|local| local.appearance.zoom),
        Some(150)
    );
    assert_eq!(state.appearance.zoom_drag, None);
    assert!((flaxative_ui::app::scale_factor(&app) - 1.5).abs() < f32::EPSILON);
    assert!(
        appearance_panels(&app).contains(&Panel::Appearance(AppearancePanel::Zoom { zoom: 150 }))
    );
    // Reset.
    let effects = act(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::ZoomReset),
    );
    assert_eq!(
        saved(&effects).map(|local| local.appearance.zoom),
        Some(100)
    );
    assert!((flaxative_ui::app::scale_factor(&app) - 1.0).abs() < f32::EPSILON);

    // Through the widget: a press on the track, then letting go.
    let panel = AppearancePanel::Zoom { zoom: 100 };
    let mut harness = Harness::new();
    let mut frame = harness.frame(appearance::view(
        &panel,
        &app,
        &appearance::State::default(),
        None,
    ));
    // The title (18 px × 1.3), the 16 px gap, the 26 px control.
    let on_track = Point::new(harness.size().width - 1.0, 18.0 * 1.3 + 16.0 + 13.0);
    let pressed = harness.event(
        &mut frame,
        on_track,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    assert!(
        matches!(pressed.as_slice(), [appearance::Message::Zoom(zoom)] if *zoom >= 195),
        "{pressed:?}"
    );
    let released = harness.event(
        &mut frame,
        on_track,
        &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    );
    assert_eq!(released, [appearance::Message::ZoomReleased]);
    // The markers: 50 % to 200 % by 25.
    let texts = harness.texts(&mut frame);
    for marker in ["50%", "75%", "100%", "125%", "150%", "175%", "200%"] {
        assert!(has(&texts, marker), "{marker}: {texts:?}");
    }
    assert!(has(&texts, "App zoom level"));
}

#[test]
fn dense_shows_hide_avatars() {
    let mut app = app_on(SettingsTab::Appearance);
    let mut state = State::default();
    assert_eq!(messages_page(&app).hide_avatars, None);
    assert!(!has(&screen_texts(&app, &state), "Hide user avatars"));

    let effects = act_saved(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::Compact(true)),
    );
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].message_display_compact, Some(true));
    assert_eq!(messages_page(&app).hide_avatars, Some(true));
    assert_eq!((appearance::COMFY, appearance::DENSE), ("Comfy", "Dense"));
    let texts = screen_texts(&app, &state);
    for wanted in [
        "Spacious layout with clear visual separation between messages.",
        "Maximizes visible messages with minimal spacing.",
        "Hide user avatars",
    ] {
        assert!(has(&texts, wanted), "{wanted}: {texts:?}");
    }

    // Turning it off shows avatars in Dense.
    let effects = act(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::HideAvatars(false)),
    );
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(
        prefs_sent(sent[0])
            .accessibility
            .show_user_avatars_in_compact_mode,
        Some(true)
    );
    assert_eq!(messages_page(&app).hide_avatars, Some(false));
    assert!(settings_pages::message_display(&app).show_avatars);
}

#[test]
fn spacing_and_font_sliders_have_the_originals_stops() {
    assert_eq!(FONT_SIZE_STOPS, [12, 14, 15, 16, 18, 20, 24]);
    assert_eq!(GROUP_SPACING_STOPS, [0, 4, 8, 16, 24]);
    let mut app = app_on(SettingsTab::Appearance);
    let mut state = State::default();

    // The values and labelled stops (`ScalingTab.tsx:45`, `MessagesTab.tsx:272`).
    let page = messages_page(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(appearance::view(
        &AppearancePanel::Messages(page),
        &app,
        &appearance::State::default(),
        None,
    ));
    let texts = harness.texts(&mut frame);
    for wanted in [
        "Messages",
        "Chat font size",
        "Space between message groups",
        "12px",
        "24px",
        "0px",
    ] {
        assert!(has(&texts, wanted), "{wanted}: {texts:?}");
    }
    for unlabelled in ["14px", "15px", "18px", "20px", "4px", "8px"] {
        assert!(!has(&texts, unlabelled), "{unlabelled}: {texts:?}");
    }
    // 16px: the font size's value and default mark, the spacing's value and default mark.
    assert_eq!(texts.iter().filter(|text| *text == "16px").count(), 4);

    // A stop is sent as it is reached.
    let effects = act_saved(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::FontSize(20)),
    );
    assert_eq!(
        prefs_sent(writes(&effects)[0]).accessibility.font_size,
        Some(20.0)
    );
    let effects = act_saved(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::Spacing(8)),
    );
    assert_eq!(
        prefs_sent(writes(&effects)[0])
            .accessibility
            .message_group_spacing,
        Some(8.0)
    );
    let page = messages_page(&app);
    assert_eq!((page.font_size, page.group_spacing), (20, 8));
    // Resets: 16 px, and the mode's default.
    act_saved(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::FontSizeReset),
    );
    act_saved(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::SpacingReset),
    );
    let page = messages_page(&app);
    assert_eq!((page.font_size, page.group_spacing), (16, 16));
    // The spacing is the mode's: Dense starts at 0, its default.
    act_saved(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::Compact(true)),
    );
    let page = messages_page(&app);
    assert_eq!((page.group_spacing, page.group_spacing_default), (0, 0));

    // A value between stops, from another device: the page writes the stop once.
    let mut prefs = SyncedPreferences::default();
    prefs.accessibility.font_size = Some(17.0);
    prefs.accessibility.compact_message_group_spacing = Some(10.0);
    remote_prefs(&mut app, &prefs);
    let told = settings::sync(&mut state, &app);
    assert!(
        matches!(
            told.as_slice(),
            [
                UserAction::Settings(SettingsAction::Appearance(AppearanceAction::SetFontSize(
                    font
                ))),
                UserAction::Settings(SettingsAction::Appearance(
                    AppearanceAction::SetGroupSpacing(spacing)
                )),
            ] if (*font - 16.0).abs() < f64::EPSILON && (*spacing - 8.0).abs() < f64::EPSILON
        ),
        "{told:?}"
    );
    assert!(
        settings::sync(&mut state, &app).is_empty(),
        "once per value"
    );
    // Not while another tab is open.
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Themes,
    ))));
    assert!(settings::sync(&mut State::default(), &app).is_empty());
}

#[test]
fn preview_follows_every_change_before_it_is_saved() {
    let mut app = app_on(SettingsTab::Appearance);
    let mut state = State::default();
    let preview_texts = |app: &App| {
        let mut harness = Harness::new();
        let mut frame = harness.frame(appearance::view(
            &AppearancePanel::Theme,
            app,
            &appearance::State::default(),
            None,
        ));
        harness.placed(&mut frame)
    };
    // The author's name is on the first row of a group in Comfy, on every row in Dense.
    let names = |placed: &[(String, iced::Rectangle)]| -> Vec<iced::Rectangle> {
        placed
            .iter()
            .filter(|(text, _)| text == "Charlie")
            .map(|(_, bounds)| *bounds)
            .collect()
    };
    let comfy = preview_texts(&app);
    // Comfy: three messages in a group, then two ten minutes later.
    let records = appearance::preview_records(&app);
    assert_eq!(
        records
            .iter()
            .map(|(_, grouped)| *grouped)
            .collect::<Vec<_>>(),
        [false, true, true, false, true]
    );
    assert_eq!(names(&comfy).len(), 2, "{comfy:?}");
    assert!(
        comfy.iter().any(|(text, _)| text == "Today at 2:30 PM"),
        "{comfy:?}"
    );

    // Dense, before the server answers: every row has its name and its time.
    let effects = act(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::Compact(true)),
    );
    assert_eq!(writes(&effects).len(), 1);
    assert!(settings_pages::message_display(&app).compact);
    let dense = preview_texts(&app);
    assert_eq!(names(&dense).len(), 5, "{dense:?}");
    for time in ["2:30 PM", "2:31 PM", "2:32 PM", "2:40 PM", "2:41 PM"] {
        assert!(
            dense.iter().any(|(text, _)| text == time),
            "{time}: {dense:?}"
        );
    }

    // The font size (queued behind the first write, shown at once): the rows grow.
    let before = names(&dense)[1];
    act(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::FontSize(24)),
    );
    assert!((settings_pages::message_display(&app).font_size - 24.0).abs() < f32::EPSILON);
    let after = names(&preview_texts(&app))[1];
    assert!(after.y > before.y, "{before:?} -> {after:?}");

    // The time format (Language), also before it is saved.
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Language,
    ))));
    act(
        &mut app,
        &mut state,
        Message::Language(language::Message::TimeFormat(TimeFormat::TwentyFourHour)),
    );
    let placed = preview_texts(&app);
    assert!(placed.iter().any(|(text, _)| text == "14:30"), "{placed:?}");
}

#[test]
fn channel_typing_radio_writes_and_follows_server() {
    let mut app = app_on(SettingsTab::Appearance);
    let mut state = State::default();
    let panel = |app: &App| appearance::model(app, "interface").expect("Interface is built");
    assert_eq!(
        panel(&app),
        AppearancePanel::Interface {
            mode: ChannelTypingMode::Avatars
        }
    );
    let texts = screen_texts(&app, &state);
    assert!(has(&texts, appearance::TYPING_INDICATORS));
    // Radio draws its own label; the text-widget collector only sees descriptions.
    // Test the actual isolated interface controls by clicking each of them.
    for (mode, label, description) in appearance::TYPING_OPTIONS {
        let description = description.expect("description");
        assert!(has(&texts, description), "{label}: {texts:?}");
        let mut harness = Harness::new();
        let mut frame = harness.frame(appearance::view(
            &panel(&app),
            &app,
            &state.appearance,
            None,
        ));
        let position = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == description)
            .map(|(_, bounds)| Point::new(bounds.x + 4.0, bounds.y - 12.0))
            .expect("description under its radio");
        let clicked = harness.click(&mut frame, position, mouse::Button::Left);
        assert!(matches!(
            clicked.as_slice(),
            [appearance::Message::ChannelTyping(picked)] if *picked == mode
        ), "{label}: {clicked:?}");
    }
    for mode in [
        ChannelTypingMode::IndicatorOnly,
        ChannelTypingMode::Hidden,
        ChannelTypingMode::Avatars,
    ] {
        let effects = act_saved(
            &mut app,
            &mut state,
            Message::Appearance(appearance::Message::ChannelTyping(mode)),
        );
        let sent = writes(&effects);
        assert_eq!(sent.len(), 1);
        assert_eq!(
            prefs_sent(sent[0])
                .accessibility
                .channel_typing_indicator_mode,
            mode.into()
        );
        assert_eq!(panel(&app), AppearancePanel::Interface { mode });
        // A successful settings PATCH is also echoed on the gateway (in server order).
        // Pair it with its HTTP response before simulating a distinct remote write.
        let echo = app.user_settings.queue.settings().expect("settings").clone();
        app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(echo)));
        assert!(!app.user_settings.queue.busy());
        assert!(
            act(
                &mut app,
                &mut state,
                Message::Appearance(appearance::Message::ChannelTyping(mode))
            )
            .is_empty()
        );
    }
    let mut prefs = SyncedPreferences::default();
    prefs.accessibility.channel_typing_indicator_mode = ChannelTypingIndicatorMode::Hidden;
    remote_prefs(&mut app, &prefs);
    assert_eq!(
        panel(&app),
        AppearancePanel::Interface {
            mode: ChannelTypingMode::Hidden
        }
    );
}

#[test]
fn faded_unread_switch() {
    let mut app = app_on(SettingsTab::Appearance);
    let mut state = State::default();
    let texts = screen_texts(&app, &state);
    assert!(has(&texts, "Channel list"), "{texts:?}");
    assert!(has(&texts, "Show unread indicator on muted channels"));
    let shown = |app: &App| {
        appearance_panels(app)
            .into_iter()
            .find_map(|panel| match panel {
                Panel::Appearance(AppearancePanel::ChannelList { faded_unread }) => {
                    Some(faded_unread)
                }
                _ => None,
            })
    };
    let before = shown(&app).expect("the Channel list section");
    let effects = act(
        &mut app,
        &mut state,
        Message::Appearance(appearance::Message::FadedUnread(!before)),
    );
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(
        prefs_sent(sent[0])
            .accessibility
            .show_faded_unread_on_muted_channels,
        Some(!before)
    );
    assert_eq!(shown(&app), Some(!before));
}

// --- Language ----------------------------------------------------------------------------

#[test]
fn time_and_date_radios_show_a_sample() {
    let mut app = app_on(SettingsTab::Language);
    let mut state = State::default();
    let texts = screen_texts(&app, &state);
    for wanted in [
        "Time format",
        "Regional format: 2:30 PM",
        "2:30 PM",
        "14:30",
        "Date format",
        "Regional format: 11/24/2026, 2:30 PM",
        "2026-11-24 14:30",
        "24/11/2026 2:30 PM",
        "11/24/2026 2:30 PM",
    ] {
        assert!(has(&texts, wanted), "{wanted}: {texts:?}");
    }
    // The radios' names (drawn by the radio widgets themselves).
    let model = language::model(&app);
    assert_eq!(
        model
            .time_choices
            .iter()
            .map(|choice| (choice.label, choice.sample.as_str()))
            .collect::<Vec<_>>(),
        [
            ("Auto", "Regional format: 2:30 PM"),
            ("12-hour", "2:30 PM"),
            ("24-hour", "14:30"),
        ]
    );
    assert_eq!(
        model
            .date_choices
            .iter()
            .map(|choice| choice.label)
            .collect::<Vec<_>>(),
        ["Auto", "ISO 8601", "Day first", "Month first"]
    );
    // A radio writes the account's member; the samples follow.
    let effects = act_saved(
        &mut app,
        &mut state,
        Message::Language(language::Message::TimeFormat(TimeFormat::TwentyFourHour)),
    );
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].time_format, Some(TimeFormat::TwentyFourHour));
    assert!(has(&screen_texts(&app, &state), "24/11/2026 14:30"));
    let effects = act(
        &mut app,
        &mut state,
        Message::Language(language::Message::DateFormat(TimestampFormat::DayMonthYear)),
    );
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(
        sent[0].timestamp_format,
        Some(TimestampFormat::DayMonthYear)
    );
    assert_eq!(
        language::model(&app).timestamp_format,
        TimestampFormat::DayMonthYear
    );
    // The choice already made sends nothing.
    assert!(matches!(
        settings::update(
            Message::Language(language::Message::DateFormat(TimestampFormat::DayMonthYear)),
            &app
        ),
        Outcome::None
    ));
}

#[test]
fn language_page_has_no_locale_picker() {
    let app = app_on(SettingsTab::Language);
    let panels = settings::model(&app).panels;
    assert_eq!(
        panels,
        [
            // Interface language and spellcheck (17, Settings spec §4.2).
            Panel::Placeholder {
                section: Some("Interface language"),
                owner: 17
            },
            Panel::Language(Box::new(language::model(&app))),
            Panel::Placeholder {
                section: Some("Spellcheck"),
                owner: 17
            },
        ]
    );
    let texts = screen_texts(&app, &State::default());
    for absent in [
        "Search languages…",
        "Select interface language",
        "Regional format",
        "Same as language",
        "English (US)",
    ] {
        assert!(!has(&texts, absent), "{absent}: {texts:?}");
    }
}
