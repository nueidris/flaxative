//! Settings → Notifications (Desktop shell plan, Task 39; spec §9): General, Mention
//! preference and Sounds drawn from `flaxative_core::shell::notif_prefs::notifications_page`,
//! their controls sending the store's actions. The store is driven through `App::apply`
//! with the fixtures.

use flaxative_core::shell::notif_prefs::{MentionPreference, NotificationSound};
use flaxative_core::shell::{
    NotificationPrefsAction, ShellAction, ShellSettingChange, SoundPackOverride,
};
use flaxative_core::voice::{AudioCommand, Chime, NotificationSoundPack};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp,
    PersistResult, SettingsTab, UserAction,
};
use flaxative_ui::screens::settings::notifications::{
    self, NotificationsModel, NotificationsSection,
};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel, State};
use fluxer_proto::GatewayEvent;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

/// `UserAction` has no `PartialEq`: two actions are the same when they print the same.
macro_rules! assert_same {
    ($got:expr, $want:expr $(, $($context:tt)+)?) => {{
        let got: Option<UserAction> = $got;
        let want: Option<UserAction> = $want;
        assert_eq!(format!("{got:?}"), format!("{want:?}") $(, $($context)+)?);
    }};
}

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// Logged in as charlie with the local settings loaded, Settings → Notifications open.
fn notifications_tab() -> App {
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
        SettingsTab::Notifications,
    ))));
    app
}

/// The page's Notifications panels, in their order.
fn sections(app: &App) -> Vec<NotificationsModel> {
    settings::model(app)
        .panels
        .into_iter()
        .filter_map(|panel| match panel {
            Panel::Notifications(model) => Some(model),
            _ => None,
        })
        .collect()
}

fn general(app: &App) -> flaxative_core::shell::notif_prefs::GeneralSection {
    sections(app)
        .into_iter()
        .find_map(|model| match model {
            NotificationsModel::General(general) => Some(*general),
            _ => None,
        })
        .expect("the General section")
}

fn sounds(app: &App) -> flaxative_core::shell::notif_prefs::SoundsSection {
    sections(app)
        .into_iter()
        .find_map(|model| match model {
            NotificationsModel::Sounds(sounds) => Some(*sounds),
            _ => None,
        })
        .expect("the Sounds section")
}

fn mention(app: &App) -> flaxative_core::shell::notif_prefs::MentionSection {
    sections(app)
        .into_iter()
        .find_map(|model| match model {
            NotificationsModel::MentionPreference(mention) => Some(*mention),
            _ => None,
        })
        .expect("the Mention preference section")
}

fn note(message: notifications::Message) -> Message {
    Message::Notifications(message)
}

/// The store's action for a settings message; `None` when the page ignores it.
fn action(app: &App, message: Message) -> Option<UserAction> {
    match settings::update(message, app) {
        Outcome::Action(action) => Some(action),
        Outcome::None => None,
        other => panic!("expected an action, got {other:?}"),
    }
}

/// Runs a settings message through `update` and the store; returns the store's effects.
fn act(app: &mut App, message: Message) -> Vec<Effect> {
    action(app, message).map_or_else(Vec::new, |action| app.apply(CoreEvent::User(action)))
}

fn prefs(action: NotificationPrefsAction) -> UserAction {
    UserAction::Shell(ShellAction::NotificationPrefs(action))
}

fn saves_settings(effects: &[Effect]) -> bool {
    effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Persist(PersistOp::SaveMachineSettings(_) | PersistOp::SaveAccountLocal(_))
        )
    })
}

#[test]
fn sections_and_rows() {
    let app = notifications_tab();
    let panels = settings::model(&app).panels;
    // General, Mention preference, Sounds, Text-to-speech (read aloud Task 15) in the
    // original's order; every section built, the placeholder of the tab's other settings
    // (the custom sounds, row 61) follows.
    assert!(
        matches!(
            panels.as_slice(),
            [
                Panel::Notifications(NotificationsModel::General(_)),
                Panel::Notifications(NotificationsModel::MentionPreference(_)),
                Panel::Notifications(NotificationsModel::Sounds(_)),
                Panel::Notifications(NotificationsModel::TextToSpeech(_)),
                Panel::Placeholder { section: None, .. },
            ]
        ),
        "{panels:?}"
    );

    let general = general(&app);
    assert_eq!(general.title, "General");
    assert_eq!(
        general.desktop_notifications.label,
        "Enable desktop notifications"
    );
    assert!(general.desktop_notifications.on, "on by default");
    assert_eq!(general.unread_badge.label, "Enable unread message badge");
    assert!(general.unread_badge.on);
    assert_eq!(
        general.inactive_timeout.label,
        "Push notification inactive timeout"
    );

    let mention = mention(&app);
    assert_eq!(mention.title, "Mention preference");
    let names: Vec<_> = mention.options.iter().map(|option| option.name).collect();
    assert_eq!(
        names,
        [
            "No preference",
            "Prefer @mention",
            "Prefer @mention, no warning",
            "Prefer no @mention",
            "Prefer no @mention, no warning"
        ]
    );
    assert_eq!(
        mention
            .options
            .iter()
            .filter(|option| option.selected)
            .count(),
        1
    );

    let sounds = sounds(&app);
    assert_eq!(sounds.title, "Sounds");
    assert_eq!(sounds.master_label, "Master volume");
    assert_eq!(sounds.master_volume, 100);
    assert!(!sounds.can_reset_master, "at the default");
    assert_eq!(sounds.disable_all.label, "Disable all notification sounds");
    assert_eq!(sounds.sounds.len(), NotificationSound::ALL.len());
    assert!(sounds.sounds.iter().all(|row| row.on && !row.disabled));
    assert_eq!(
        sounds
            .sounds
            .iter()
            .filter(|row| row.common)
            .map(|row| row.label)
            .collect::<Vec<_>>(),
        [
            "Voice mute",
            "Voice unmute",
            "Voice deafen",
            "Voice undeafen",
            "Incoming call"
        ]
    );

    // A section by its skeleton id.
    assert_eq!(
        NotificationsSection::from_id("mention-preference"),
        Some(NotificationsSection::MentionPreference)
    );
    assert_eq!(
        NotificationsSection::from_id("text-to-speech"),
        Some(NotificationsSection::TextToSpeech)
    );
    assert_eq!(NotificationsSection::from_id("unknown"), None);

    // Before the local settings are loaded, the page has nothing to show.
    let mut fresh = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    fresh.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Notifications,
    ))));
    assert!(sections(&fresh).is_empty());
}

#[test]
fn slider_and_switches_emit() {
    let mut app = notifications_tab();

    // The master volume slider.
    assert_same!(
        action(&app, note(notifications::Message::MasterVolume(150))),
        Some(prefs(NotificationPrefsAction::SetMasterVolume(150)))
    );
    let effects = act(&mut app, note(notifications::Message::MasterVolume(150)));
    assert!(saves_settings(&effects), "{effects:?}");
    let model = sounds(&app);
    assert_eq!(model.master_volume, 150);
    assert!(model.can_reset_master);
    // Its reset button puts the default back.
    assert_same!(
        action(&app, note(notifications::Message::ResetMasterVolume)),
        Some(prefs(NotificationPrefsAction::SetMasterVolume(100)))
    );

    // "Enable desktop notifications" and "Enable unread message badge".
    assert_same!(
        action(&app, Message::NotificationsToggled(false)),
        Some(UserAction::SetNotificationsEnabled(false))
    );
    assert_same!(
        action(&app, note(notifications::Message::UnreadBadge(false))),
        Some(UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::UnreadBadge(false)
        )))
    );
    act(&mut app, note(notifications::Message::UnreadBadge(false)));
    assert!(!general(&app).unread_badge.on);

    // A sound's switch and its preview.
    act(
        &mut app,
        note(notifications::Message::Sound(
            NotificationSound::Mute,
            false,
        )),
    );
    let model = sounds(&app);
    assert!(!model.sounds[0].on, "{:?}", model.sounds[0]);
    let effects = act(
        &mut app,
        note(notifications::Message::Preview(NotificationSound::Deafen)),
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Audio(AudioCommand::PlayChimeAt {
                chime: Chime::Deafen,
                ..
            })
        )),
        "{effects:?}"
    );

    // The mention preference radio.
    let effects = act(
        &mut app,
        note(notifications::Message::MentionPreference(
            MentionPreference::PreferNoMention,
        )),
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::PatchMe(_),
                ..
            }
        )),
        "{effects:?}"
    );
    let selected: Vec<_> = mention(&app)
        .options
        .into_iter()
        .filter(|option| option.selected)
        .map(|option| option.value)
        .collect();
    assert_eq!(selected, [MentionPreference::PreferNoMention]);

    // "Disable all notification sounds": the slider, the switches and the previews are
    // disabled, and what they send is ignored.
    act(
        &mut app,
        note(notifications::Message::AllSoundsDisabled(true)),
    );
    let model = sounds(&app);
    assert!(model.disable_all.on);
    assert!(model.master_disabled);
    assert!(model.sounds.iter().all(|row| row.disabled && !row.on));
    for message in [
        notifications::Message::MasterVolume(20),
        notifications::Message::ResetMasterVolume,
        notifications::Message::Sound(NotificationSound::Mute, true),
        notifications::Message::Preview(NotificationSound::Mute),
    ] {
        assert_same!(action(&app, note(message)), None, "{message:?}");
    }
    // The switches keep what they were (`Your existing notification sound settings will be
    // preserved.`).
    act(
        &mut app,
        note(notifications::Message::AllSoundsDisabled(false)),
    );
    let model = sounds(&app);
    assert!(!model.sounds[0].on);
    assert!(model.sounds[1].on);

    // "Show more sound effects" is the screen's own: no action, the state flips.
    let mut state = State::default();
    let more = note(notifications::Message::ToggleMoreSounds);
    settings::apply_local(&mut state, &more);
    assert!(state.notification_sounds_expanded);
    assert_same!(action(&app, more.clone()), None);
    settings::apply_local(&mut state, &more);
    assert!(!state.notification_sounds_expanded);
}

#[test]
fn timeout_choices() {
    let mut app = notifications_tab();
    let row = general(&app).inactive_timeout;
    let labels: Vec<_> = row
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "1 minute",
            "2 minutes",
            "3 minutes",
            "4 minutes",
            "5 minutes",
            "6 minutes",
            "7 minutes",
            "8 minutes",
            "9 minutes",
            "10 minutes"
        ]
    );
    // The fixture's user settings carry no `afk_timeout`: 600 s until they do, as the
    // original (`LocalPresence.ts`).
    assert_eq!(row.selected_minutes, 10);

    assert_same!(
        action(&app, note(notifications::Message::InactiveTimeout(120))),
        Some(prefs(NotificationPrefsAction::SetAfkTimeout(120)))
    );
    let effects = act(&mut app, note(notifications::Message::InactiveTimeout(120)));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::PatchUserSettings(_),
                ..
            }
        )),
        "{effects:?}"
    );
    assert_eq!(general(&app).inactive_timeout.selected_minutes, 2);
    // A value the page does not offer is not sent.
    assert_same!(
        action(&app, note(notifications::Message::InactiveTimeout(45))),
        None
    );
}

mod headless;

/// The switches of the stream sounds (#1527): on by default, behind "Show more sound
/// effects" after the screen share's, each switching its own sound only, kept in the
/// machine's `[notifications.sounds]` table like the others.
#[test]
fn stream_sound_rows() {
    use flaxative_core::shell::notif_prefs::NotificationPrefs;
    use headless::Harness;

    let mut app = notifications_tab();
    let rows: Vec<_> = sounds(&app)
        .sounds
        .iter()
        .filter(|row| {
            matches!(
                row.sound,
                NotificationSound::UserStreamStart | NotificationSound::UserStreamStop
            )
        })
        .map(|row| (row.label, row.common, row.on))
        .collect();
    assert_eq!(
        rows,
        [
            ("User starts streaming", false, true),
            ("User stops streaming", false, true)
        ]
    );

    // Drawn only with the full list, after the screen share's sounds.
    let model = notifications::model(&app, NotificationsSection::Sounds).expect("loaded");
    let mut harness = Harness::new();
    let mut frame = harness.frame(notifications::view(&model, false));
    let texts = harness.texts(&mut frame);
    assert!(
        !texts.iter().any(|text| text == "User starts streaming"),
        "not a common sound: {texts:?}"
    );
    let mut frame = harness.frame(notifications::view(&model, true));
    let texts = harness.texts(&mut frame);
    let at = |label: &str| {
        texts
            .iter()
            .position(|text| text == label)
            .unwrap_or_else(|| panic!("{label} is drawn: {texts:?}"))
    };
    assert!(
        at("Screen share stop") < at("User starts streaming"),
        "{texts:?}"
    );
    assert!(
        at("User starts streaming") < at("User stops streaming"),
        "{texts:?}"
    );

    // Its switch sends the store's action, which is saved and changes that row only.
    assert_same!(
        action(
            &app,
            note(notifications::Message::Sound(
                NotificationSound::UserStreamStart,
                false
            ))
        ),
        Some(prefs(NotificationPrefsAction::SetSoundEnabled(
            NotificationSound::UserStreamStart,
            false
        )))
    );
    let effects = act(
        &mut app,
        note(notifications::Message::Sound(
            NotificationSound::UserStreamStart,
            false,
        )),
    );
    let saved = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => {
                Some(settings.notification_sounds.clone())
            }
            _ => None,
        })
        .expect("saved with the machine's settings");
    let back = NotificationPrefs::from_stored(&saved);
    assert!(!back.enabled(NotificationSound::UserStreamStart));
    assert!(back.enabled(NotificationSound::UserStreamStop));
    let on = |sound| {
        sounds(&app)
            .sounds
            .iter()
            .find(|row| row.sound == sound)
            .map(|row| row.on)
    };
    assert_eq!(on(NotificationSound::UserStreamStart), Some(false));
    assert_eq!(on(NotificationSound::UserStreamStop), Some(true));
}

#[test]
fn sound_pack_controls_keep_original_default_and_route_choices() {
    let mut app = notifications_tab();
    assert_eq!(sounds(&app).sound_pack, NotificationSoundPack::Original);
    assert_same!(
        action(&app, note(notifications::Message::SoundPack(NotificationSoundPack::Crystal))),
        Some(prefs(NotificationPrefsAction::SetSoundPack(NotificationSoundPack::Crystal)))
    );
    act(&mut app, note(notifications::Message::SoundPack(NotificationSoundPack::Crystal)));
    assert_eq!(sounds(&app).sound_pack, NotificationSoundPack::Crystal);

    assert_same!(
        action(
            &app,
            note(notifications::Message::SoundPackOverride(
                NotificationSound::Mute,
                SoundPackOverride::Original,
            )),
        ),
        Some(prefs(NotificationPrefsAction::SetSoundPackOverride(
            NotificationSound::Mute,
            SoundPackOverride::Original,
        )))
    );
    assert_same!(
        action(&app, note(notifications::Message::PreviewSoundPack)),
        Some(prefs(NotificationPrefsAction::PreviewSoundPack(
            NotificationSoundPack::Crystal,
        )))
    );
    assert_same!(
        action(&app, note(notifications::Message::ResetSoundPack)),
        Some(prefs(NotificationPrefsAction::ResetSoundPack))
    );
}

#[test]
fn custom_notification_sound_controls_route_picker_read_save_and_remove() {
    let app = notifications_tab();
    let mut state = State::default();
    let sound = NotificationSound::IncomingCall;
    assert!(matches!(
        settings::update_with(
            &mut state,
            note(notifications::Message::UploadCustomSound(sound)),
            &app,
        ),
        Outcome::PickCustomNotificationSound(cue) if cue == sound
    ));
    let file = flaxative_ui::files::PickedFile {
        path: std::path::PathBuf::from("/synthetic/ring.wav"),
        name: "ring.wav".to_owned(),
        size: 4,
        content_type: "audio/wav".to_owned(),
    };
    assert!(matches!(
        settings::update_with(
            &mut state,
            Message::CustomNotificationSoundPicked {
                sound,
                file: Some(file),
            },
            &app,
        ),
        Outcome::ReadCustomNotificationSound { sound: cue, .. } if cue == sound
    ));
    assert!(matches!(
        settings::update_with(
            &mut state,
            Message::CustomNotificationSoundRead {
                sound,
                file_name: "ring.wav".to_owned(),
                content_type: "audio/wav".to_owned(),
                result: Ok(vec![1, 2, 3, 4].into()),
            },
            &app,
        ),
        Outcome::SaveCustomNotificationSound { sound: cue, file_name, bytes, .. }
            if cue == sound && file_name == "ring.wav" && bytes.as_slice() == [1, 2, 3, 4]
    ));
    assert!(!state.custom_notification_sounds.contains_key(&sound));
    assert!(state.custom_notification_sounds_pending.contains(&sound));
    settings::update_with(
        &mut state,
        Message::CustomNotificationSoundSaveFinished {
            sound,
            file_name: Some("/private/user/ring.wav".into()),
            result: Ok(()),
        },
        &app,
    );
    assert_eq!(state.custom_notification_sounds.get(&sound).map(String::as_str), Some("ring.wav"));
    assert!(!state.custom_notification_sounds_pending.contains(&sound));
    settings::update_with(
        &mut state,
        note(notifications::Message::ResetSoundPack),
        &app,
    );
    assert_eq!(state.custom_notification_sounds.get(&sound).map(String::as_str), Some("ring.wav"));

    // Failed replacement leaves the confirmed filename and remove action intact.
    settings::update_with(
        &mut state,
        note(notifications::Message::UploadCustomSound(sound)),
        &app,
    );
    settings::update_with(
        &mut state,
        Message::CustomNotificationSoundSaveFinished {
            sound,
            file_name: Some("replacement.wav".into()),
            result: Err(flaxative_ui::files::FileError::Unsupported),
        },
        &app,
    );
    assert_eq!(state.custom_notification_sounds.get(&sound).map(String::as_str), Some("ring.wav"));
    assert!(state.custom_notification_sound_error.is_some());
    assert!(matches!(
        settings::update_with(
            &mut state,
            note(notifications::Message::DeleteCustomSound(sound)),
            &app,
        ),
        Outcome::DeleteCustomNotificationSound(cue) if cue == sound
    ));
    settings::update_with(
        &mut state,
        Message::CustomNotificationSoundSaveFinished {
            sound,
            file_name: None,
            result: Ok(()),
        },
        &app,
    );
    assert!(!state.custom_notification_sounds.contains_key(&sound));
}

#[test]
fn sound_volume_slider_and_reset() {
    use headless::Harness;
    use iced::{Size, mouse};

    let mute = NotificationSound::Mute;
    let set = |percent| note(notifications::Message::SoundVolume(mute, percent));
    let reset = || note(notifications::Message::ResetSoundVolume(mute));
    let mut app = notifications_tab();
    assert_same!(action(&app, reset()), None, "nothing to reset");
    assert_same!(
        action(&app, set(37)),
        Some(prefs(NotificationPrefsAction::SetSoundVolume(mute, 37)))
    );
    assert!(saves_settings(&act(&mut app, set(37))));
    let model = sounds(&app);
    assert_eq!(model.sounds[0].volume, 37);
    assert!(model.sounds[0].can_reset_volume);
    assert_eq!((model.sounds[1].volume, model.sounds[1].can_reset_volume), (100, false));

    // Drawn: the count, and on the sound's row the slider, its value and the reset button.
    let model = notifications::model(&app, NotificationsSection::Sounds).expect("loaded");
    let mut harness = Harness::sized(Size::new(900.0, 1600.0));
    let mut frame = harness.frame(notifications::view(&model, false));
    let placed = harness.placed(&mut frame);
    assert!(
        placed.iter().any(|(text, _)| text == "1 sound with its own volume"),
        "{placed:?}"
    );
    assert!(placed.iter().any(|(text, _)| text == "37%"));
    let tracks = harness.containers(&mut frame, notifications::SOUND_VOLUME_TRACK_ID);
    assert!(!tracks.is_empty(), "actual per-cue tracks");
    let first = tracks[0];
    assert!(first.width > 0.0 && first.height > 0.0);
    let published = harness.click(
        &mut frame,
        first.center(),
        mouse::Button::Left,
    );
    assert!(published.iter().any(|message| matches!(
        message, Message::Notifications(notifications::Message::SoundVolume(sound, percent))
            if *sound == mute && *percent > 37
    )), "{published:?}");
    let resets = harness.containers(&mut frame, notifications::SOUND_VOLUME_RESET_ID);
    assert_eq!(resets.len(), 1, "only overridden cue has a reset");
    let published = harness.click(&mut frame, resets[0].center(), mouse::Button::Left);
    assert!(published.iter().any(|message| matches!(
        message, Message::Notifications(notifications::Message::ResetSoundVolume(sound)) if *sound == mute
    )), "{published:?}");

    // Nothing is sent while every sound is off; the volume is kept.
    act(&mut app, note(notifications::Message::AllSoundsDisabled(true)));
    assert_same!(action(&app, set(80)), None);
    assert_same!(action(&app, reset()), None);
    act(&mut app, note(notifications::Message::AllSoundsDisabled(false)));
    assert_same!(
        action(&app, reset()),
        Some(prefs(NotificationPrefsAction::ResetSoundVolume(mute)))
    );
    act(&mut app, reset());
    assert_eq!(sounds(&app).sounds[0].volume, 100);
    assert_eq!(sounds(&app).volume_overrides_label, None);
}
