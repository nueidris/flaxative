//! The user settings' ports (Settings plan, Task 5; spec §5.3, §5.4): a change through the
//! store shows at once and goes out as one queued write; the four local tables have their
//! defaults, clamp what is out of range, read a file from before them as the defaults, and
//! are written when changed. The queue's own rules are the unit tests of
//! `settings::queue`; the identity check's account owner those of `settings`.

use flaxative_core::MachineSettings;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::settings::local::{
    AccessibilityKey, AppearanceKey, ChatLocalKey, StreamerKey, ZOOM_MAX, ZOOM_MIN,
};
use flaxative_core::settings::{
    AccessibilityLocal, AppearanceLocal, ChatLocal, LocalChange, SettingsAction, StreamerLocal,
};
use flaxative_core::voice::StoredValue;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, PersistOp, UserAction,
};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Theme, WellKnown};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready")
}

fn loaded(app: &mut App, settings: LocalSettings) {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
}

fn store() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

/// A store with its settings loaded, logged in, after `READY`.
fn app() -> App {
    let mut app = store();
    loaded(
        &mut app,
        LocalSettings::new(Uuid::nil(), "token".to_owned()),
    );
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "someone@example.com".to_owned(),
        password: SecretString::from("made up"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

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

fn saved(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

fn local(app: &mut App, change: LocalChange) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Local(change),
    )))
}

#[test]
fn change_applies_to_the_store_at_once() {
    let mut app = app();
    assert_eq!(
        app.user_settings.account_theme(),
        Theme::Dark,
        "the fixture's"
    );
    let effects = app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Write(Box::new(UserSettingsPatch {
            theme: Some(Theme::Light),
            ..UserSettingsPatch::default()
        })),
    )));
    assert_eq!(
        app.user_settings.account_theme(),
        Theme::Light,
        "shown before any answer"
    );
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1, "queued and sent: nothing else is on its way");
    assert_eq!(sent[0].theme, Some(Theme::Light));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Schedule { .. })),
        "the spacing starts"
    );
    // Every other member is the account's, as `READY` gave it.
    let shown = app.user_settings.queue.settings().expect("shown");
    assert_eq!(shown.guild_positions().len(), 2);
}

#[test]
fn local_tables_default_and_clamp() {
    let defaults = LocalSettings::new(Uuid::nil(), String::new());
    assert_eq!(*defaults.appearance, AppearanceLocal::default());
    assert_eq!(defaults.appearance.zoom, 100);
    assert!(defaults.appearance.theme_sync);
    assert_eq!(defaults.appearance.local_theme, Theme::Dark);
    assert!(defaults.accessibility.sync_reduced_motion);
    assert!(!defaults.accessibility.reduced_motion);
    assert!(!defaults.chat_local.hide_blocked_messages);
    let streamer = *defaults.streamer;
    assert!(!streamer.enabled);
    assert!(!streamer.auto_enable, "off here: it reads the process list");
    assert!(streamer.hide_personal_information);
    assert!(streamer.hide_invite_links);
    assert!(streamer.disable_sounds);
    assert!(streamer.disable_notifications);

    // The key lists, in order.
    let names = |stored: Vec<(&'static str, StoredValue)>| -> Vec<&'static str> {
        stored.into_iter().map(|(name, _)| name).collect()
    };
    assert_eq!(
        names(defaults.appearance.stored()),
        ["zoom", "theme_sync", "local_theme"]
    );
    assert_eq!(
        names(defaults.accessibility.stored()),
        [
            "sync_reduced_motion",
            "reduced_motion",
            "keep_animated_emoji_under_reduced_motion",
            "keep_gif_auto_play_under_reduced_motion",
            "keep_sticker_animation_under_reduced_motion"
        ]
    );
    assert_eq!(
        names(defaults.chat_local.stored()),
        ["hide_blocked_messages"]
    );
    assert_eq!(
        names(defaults.streamer.stored()),
        [
            "enabled",
            "auto_enable",
            "hide_personal_information",
            "hide_invite_links",
            "disable_sounds",
            "disable_notifications"
        ]
    );
    assert_eq!(AppearanceLocal::TABLE, "appearance");
    assert_eq!(AccessibilityLocal::TABLE, "accessibility");
    assert_eq!(ChatLocal::TABLE, "chat");
    assert_eq!(StreamerLocal::TABLE, "streamer");
    // The fourth, `system_title_bar` (#1500), is written only once chosen.
    assert_eq!(AppearanceKey::ALL.len(), 5);
    // The sixth, `show_member_name_styles` (member cosmetics plan Task 23), is written only
    // while it is off, so the defaults list the five above; so is the seventh,
    // `show_community_tags` (#1530).
    assert_eq!(AccessibilityKey::ALL.len(), 8);
    // The six popout sizes (#414, #395) are written only once a popout is resized.
    assert_eq!(ChatLocalKey::ALL.len(), 7);
    assert_eq!(StreamerKey::ALL.len(), 6);

    // Out of range on load is clamped, by the reader and by the store's load.
    let mut appearance = AppearanceLocal::default();
    appearance.apply_stored([("zoom", StoredValue::Int(500))]);
    assert_eq!(appearance.zoom, ZOOM_MAX);
    appearance.apply_stored([("zoom", StoredValue::Int(-4))]);
    assert_eq!(appearance.zoom, ZOOM_MIN);
    let mut file = LocalSettings::new(Uuid::nil(), String::new());
    file.appearance.zoom = 999;
    let mut app = store();
    loaded(&mut app, file);
    assert_eq!(
        app.machine
            .settings
            .as_ref()
            .expect("loaded")
            .appearance
            .zoom,
        ZOOM_MAX
    );

    // A change is written at once, clamped.
    let effects = local(&mut app, LocalChange::Zoom(20));
    assert_eq!(saved(&effects).expect("saved").appearance.zoom, ZOOM_MIN);
    let effects = local(&mut app, LocalChange::Zoom(130));
    assert_eq!(saved(&effects).expect("saved").appearance.zoom, 130);
    let effects = local(&mut app, LocalChange::ThemeSync(false));
    assert!(!saved(&effects).expect("saved").appearance.theme_sync);
    let effects = local(&mut app, LocalChange::LocalTheme(Theme::Coal));
    assert_eq!(
        saved(&effects).expect("saved").appearance.local_theme,
        Theme::Coal
    );
    let effects = local(&mut app, LocalChange::ReducedMotion(true));
    assert!(saved(&effects).expect("saved").accessibility.reduced_motion);
    let effects = local(&mut app, LocalChange::SyncReducedMotion(false));
    assert!(
        !saved(&effects)
            .expect("saved")
            .accessibility
            .sync_reduced_motion
    );
    let effects = local(&mut app, LocalChange::HideBlockedMessages(true));
    assert!(
        saved(&effects)
            .expect("saved")
            .chat_local
            .hide_blocked_messages
    );
    let effects = local(
        &mut app,
        LocalChange::Streamer(StreamerKey::AutoEnable, true),
    );
    assert!(saved(&effects).expect("saved").streamer.auto_enable);
    // The same value again writes nothing.
    let effects = local(
        &mut app,
        LocalChange::Streamer(StreamerKey::AutoEnable, true),
    );
    assert!(saved(&effects).is_none());
}

#[test]
fn old_settings_file_reads_as_defaults() {
    // A file from before this sub-project: none of the tables, so nothing to apply.
    let mut appearance = AppearanceLocal::default();
    appearance.apply_stored(std::iter::empty());
    assert_eq!(appearance, AppearanceLocal::default());
    let mut accessibility = AccessibilityLocal::default();
    accessibility.apply_stored(std::iter::empty());
    assert_eq!(accessibility, AccessibilityLocal::default());
    let mut streamer = StreamerLocal::default();
    streamer.apply_stored(std::iter::empty());
    assert_eq!(streamer, StreamerLocal::default());

    // The `[chat]` table of an earlier version holds only the keys of the chat settings:
    // they are not this table's and change nothing.
    let mut chat = ChatLocal::default();
    chat.apply_stored([
        ("convert_emoticons", StoredValue::Bool(true)),
        ("hide_crosspost_nudge", StoredValue::Bool(true)),
    ]);
    assert_eq!(chat, ChatLocal::default());

    // A newer version's key, a value of the wrong type or an unknown theme leaves the
    // setting as it was, never the others.
    let mut appearance = AppearanceLocal::default();
    appearance.apply_stored([
        ("zoom", StoredValue::Text("large".to_owned())),
        ("theme_sync", StoredValue::Int(0)),
        ("local_theme", StoredValue::Text("solarized".to_owned())),
        ("from_the_future", StoredValue::Bool(true)),
        ("local_theme", StoredValue::Text("light".to_owned())),
    ]);
    assert_eq!(appearance.zoom, 100);
    assert!(appearance.theme_sync);
    assert_eq!(appearance.local_theme, Theme::Light);
    let mut streamer = StreamerLocal::default();
    streamer.apply_stored([
        ("enabled", StoredValue::Text("yes".to_owned())),
        ("disable_sounds", StoredValue::Bool(false)),
    ]);
    assert!(!streamer.enabled);
    assert!(!streamer.disable_sounds);

    // What is stored reads back as itself.
    let mut changed = StreamerLocal {
        enabled: true,
        hide_invite_links: false,
        ..StreamerLocal::default()
    };
    let stored = changed.stored();
    changed = StreamerLocal::default();
    changed.apply_stored(stored.iter().map(|(name, value)| (*name, value.clone())));
    assert!(changed.enabled);
    assert!(!changed.hide_invite_links);

    // And the store loads such a file with the defaults.
    let mut app = store();
    loaded(&mut app, LocalSettings::new(Uuid::nil(), String::new()));
    let settings = app.machine.settings.as_ref().expect("loaded");
    assert_eq!(*settings.appearance, AppearanceLocal::default());
    assert_eq!(*settings.accessibility, AccessibilityLocal::default());
    assert_eq!(*settings.chat_local, ChatLocal::default());
    assert_eq!(*settings.streamer, StreamerLocal::default());
}
