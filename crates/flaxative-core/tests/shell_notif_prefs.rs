//! Settings → Notifications (Desktop shell plan, Task 14; spec §9): the sounds' master volume
//! and switches applied to every sound the store plays, their preview, the inactive timeout
//! (`PATCH /users/@me/settings {afk_timeout}`) and the mention preference
//! (`PATCH /users/@me {mention_flags}`), both shown at once and undone when the write fails,
//! the page's model and the `[notifications.sounds]` table: `LocalSettings::notification_sounds`
//! (Task 7's carrier) is the only thing stored, `NotificationPrefs` a view of it, and a change
//! writes only the names it touches, so a newer version's names survive this one's save.

use std::time::Duration;

use flaxative_core::MachineSettings;
use flaxative_core::persist::{LocalSettings, PersistOp, PersistResult};
use flaxative_core::profile_edit::refusal_text;
use flaxative_core::shell::{ShellAction, ShellEvent};
use flaxative_core::shell::notif_prefs::{
    self, MASTER_VOLUME_MAX, MentionPreference, NotificationPrefs, NotificationPrefsAction,
    NotificationSound, SoundPackOverride, sound_volume,
};
use flaxative_core::shell::settings::StoredNotificationSounds;
use flaxative_core::voice::{
    AudioCommand, Chime, NotificationSoundPack, StoredValue,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    IdleState, UserAction,
};
use fluxer_proto::models::{UserPatch, UserSettingsPatch};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, UserPrivate, WellKnown};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const USER_ME: &str = include_str!("../../../fixtures/rest/user_me.json");

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready")
}

/// A store with its settings loaded, logged in, after `READY` (whose settings have no
/// `afk_timeout` and whose user has no `mention_flags`).
fn app() -> App {
    app_with(LocalSettings::new(Uuid::nil(), "token".to_owned()))
}

/// [`app`] with these settings loaded.
fn app_with(settings: LocalSettings) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

fn prefs_action(app: &mut App, action: NotificationPrefsAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Shell(
        ShellAction::NotificationPrefs(action),
    )))
}

fn sounds(effects: &[Effect]) -> Vec<AudioCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Audio(
                command
                @ (AudioCommand::PlayChime(_)
                | AudioCommand::PlayChimeAt { .. }
                | AudioCommand::PlayChimeInPackAt { .. }
                | AudioCommand::PreviewNotificationSoundPack { .. }),
            ) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

/// The sound the mute switch plays (it emits a chime for every press).
fn toggle_mute(app: &mut App) -> Vec<AudioCommand> {
    sounds(&app.apply(CoreEvent::User(UserAction::ToggleSelfMute)))
}

/// The sound settings as the page and the sounds see them: the view of the stored table.
fn prefs(app: &App) -> NotificationPrefs {
    NotificationPrefs::from_stored(
        &app.machine
            .settings
            .as_ref()
            .expect("loaded")
            .notification_sounds,
    )
}

/// The settings a [`PersistOp::SaveMachineSettings`] among `effects` writes.
fn saved(effects: &[Effect]) -> Option<MachineSettings> {
    effects.iter().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => {
            Some(settings.as_ref().clone())
        }
        _ => None,
    })
}

fn failed(id: EffectId) -> CoreEvent {
    CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    }
}

#[test]
fn master_volume_scales_and_clamps() {
    let mut app = app();
    // 100 %: the chime as the voice reducers asked for it.
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChime(Chime::Mute)]
    );

    prefs_action(&mut app, NotificationPrefsAction::SetMasterVolume(150));
    assert_eq!(prefs(&app).master_volume, 150);
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChimeAt {
            chime: Chime::Unmute,
            gain: 1.5
        }]
    );
    assert_eq!(
        sound_volume(&app.machine, NotificationSound::Mute),
        Some(1.5)
    );

    prefs_action(&mut app, NotificationPrefsAction::SetMasterVolume(250));
    assert_eq!(prefs(&app).master_volume, MASTER_VOLUME_MAX);
    assert_eq!(
        sound_volume(&app.machine, NotificationSound::UserJoin),
        Some(2.0)
    );

    prefs_action(&mut app, NotificationPrefsAction::SetMasterVolume(0));
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChimeAt {
            chime: Chime::Mute,
            gain: 0.0
        }]
    );

    // The preview plays at the master volume, even with its own switch off.
    prefs_action(&mut app, NotificationPrefsAction::SetMasterVolume(50));
    prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundEnabled(NotificationSound::IncomingCall, false),
    );
    assert_eq!(
        sounds(&prefs_action(
            &mut app,
            NotificationPrefsAction::PreviewSound(NotificationSound::IncomingCall)
        )),
        vec![AudioCommand::PlayChimeAt {
            chime: Chime::IncomingCall,
            gain: 0.5
        }]
    );
    // Before the settings are loaded, the defaults play.
    let unloaded = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert_eq!(
        sound_volume(&unloaded.machine, NotificationSound::Mute),
        Some(1.0)
    );
}

#[test]
fn disable_all_and_per_sound() {
    let mut app = app();
    prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundEnabled(NotificationSound::Mute, false),
    );
    assert!(prefs(&app).disabled.contains(&NotificationSound::Mute));
    // Muting is silent; unmuting still plays.
    assert!(toggle_mute(&mut app).is_empty());
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChime(Chime::Unmute)]
    );
    assert_eq!(sound_volume(&app.machine, NotificationSound::Mute), None);

    // Everything off: no sound plays, no preview, and the switches are kept.
    prefs_action(
        &mut app,
        NotificationPrefsAction::SetAllSoundsDisabled(true),
    );
    assert!(toggle_mute(&mut app).is_empty());
    assert!(toggle_mute(&mut app).is_empty());
    assert!(
        sounds(&prefs_action(
            &mut app,
            NotificationPrefsAction::PreviewSound(NotificationSound::Unmute)
        ))
        .is_empty()
    );
    let page = notif_prefs::notifications_page(&app);
    assert!(page.sounds.disable_all.on);
    assert!(page.sounds.master_disabled);
    assert!(page.sounds.sounds.iter().all(|row| !row.on && row.disabled));

    prefs_action(
        &mut app,
        NotificationPrefsAction::SetAllSoundsDisabled(false),
    );
    assert!(prefs(&app).disabled.contains(&NotificationSound::Mute));
    assert!(toggle_mute(&mut app).is_empty());
    prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundEnabled(NotificationSound::Mute, true),
    );
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChime(Chime::Unmute)]
    );
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChime(Chime::Mute)]
    );

    // The system's "do not disturb" silences every sound too.
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .sound_allowed = false;
    assert!(toggle_mute(&mut app).is_empty());
    assert_eq!(
        sound_volume(&app.machine, NotificationSound::UserJoin),
        None
    );
}

#[test]
fn sound_packs_inherit_override_original_preview_and_reset() {
    let mut app = app();
    prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundPack(NotificationSoundPack::Crystal),
    );
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChimeInPackAt {
            chime: Chime::Mute,
            pack: NotificationSoundPack::Crystal,
            gain: 1.0,
        }]
    );

    prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundPackOverride(
            NotificationSound::Mute,
            SoundPackOverride::Original,
        ),
    );
    // A second press unmutes: its cue still inherits Crystal. The next mute
    // uses the explicitly selected Original cue, not the inherited pack.
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChimeInPackAt {
            chime: Chime::Unmute,
            pack: NotificationSoundPack::Crystal,
            gain: 1.0,
        }]
    );
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChime(Chime::Mute)]
    );
    prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundPackOverride(
            NotificationSound::Mute,
            SoundPackOverride::Cozy,
        ),
    );
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChimeInPackAt {
            chime: Chime::Unmute,
            pack: NotificationSoundPack::Crystal,
            gain: 1.0,
        }]
    );
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChimeInPackAt {
            chime: Chime::Mute,
            pack: NotificationSoundPack::Cozy,
            gain: 1.0,
        }]
    );
    prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundPackOverride(
            NotificationSound::Mute,
            SoundPackOverride::Inherit,
        ),
    );
    assert_eq!(prefs(&app).pack_for(NotificationSound::Mute), NotificationSoundPack::Crystal);

    prefs_action(&mut app, NotificationPrefsAction::SetMasterVolume(50));
    assert_eq!(
        sounds(&prefs_action(
            &mut app,
            NotificationPrefsAction::PreviewSoundPack(NotificationSoundPack::Retro),
        )),
        vec![AudioCommand::PreviewNotificationSoundPack {
            pack: NotificationSoundPack::Retro,
            gain: 0.5,
        }]
    );
    prefs_action(
        &mut app,
        NotificationPrefsAction::SetAllSoundsDisabled(true),
    );
    assert!(sounds(&prefs_action(
        &mut app,
        NotificationPrefsAction::PreviewSoundPack(NotificationSoundPack::Retro),
    ))
    .is_empty());

    prefs_action(&mut app, NotificationPrefsAction::ResetSoundPack);
    let reset = prefs(&app);
    assert_eq!(reset.sound_pack, NotificationSoundPack::Original);
    assert!(reset.sound_pack_overrides.is_empty());
    assert!(reset.all_disabled);
    assert_eq!(reset.master_volume, 50);
}

#[test]
fn sound_changes_are_saved() {
    let mut app = app();
    let effects = prefs_action(&mut app, NotificationPrefsAction::SetMasterVolume(80));
    let saved = saved(&effects).expect("saved");
    assert_eq!(
        saved.notification_sounds.get("master_volume"),
        Some(&StoredValue::Int(80)),
        "the change is written to the stored table"
    );
    assert_eq!(
        NotificationPrefs::from_stored(&saved.notification_sounds).master_volume,
        80
    );
    // The preview, the timeout and the mention preference write no local settings.
    for action in [
        NotificationPrefsAction::PreviewSound(NotificationSound::Mute),
        NotificationPrefsAction::SetAfkTimeout(120),
        NotificationPrefsAction::SetMentionPreference(MentionPreference::PreferMention),
    ] {
        let effects = prefs_action(&mut app, action);
        assert!(
            !effects.iter().any(|effect| matches!(
                effect,
                Effect::Persist(PersistOp::SaveMachineSettings(_) | PersistOp::SaveAccountLocal(_))
            )),
            "{action:?} saved the settings"
        );
    }
}

/// The settings writes among `effects`.
fn settings_patches(effects: &[Effect]) -> Vec<(EffectId, UserSettingsPatch)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PatchUserSettings(patch),
            } => Some((*id, (**patch).clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn afk_timeout_patch_and_revert() {
    let mut app = app();
    assert_eq!(app.presence.afk_timeout(), 600);
    assert_eq!(
        notif_prefs::notifications_page(&app)
            .general
            .inactive_timeout
            .selected_minutes,
        10
    );

    let effects = prefs_action(&mut app, NotificationPrefsAction::SetAfkTimeout(300));
    let patches = settings_patches(&effects);
    assert_eq!(patches.len(), 1);
    assert_eq!(
        patches[0].1,
        UserSettingsPatch {
            afk_timeout: Some(300),
            ..UserSettingsPatch::default()
        },
        "only the timeout goes out"
    );
    // Shown at once, and the presence goes afk after it.
    assert_eq!(app.presence.afk_timeout(), 300);
    assert_eq!(
        notif_prefs::notifications_page(&app)
            .general
            .inactive_timeout
            .selected_minutes,
        5
    );
    app.apply(CoreEvent::Idle(IdleState {
        idle_for: Duration::from_secs(301),
    }));
    assert!(app.presence.me.afk);

    // The write fails: back to the server's word.
    app.apply(failed(patches[0].0));
    assert_eq!(app.presence.afk_timeout(), 600);
    assert!(!app.presence.me.afk);

    // Out of range values are brought into 60–600.
    let effects = prefs_action(&mut app, NotificationPrefsAction::SetAfkTimeout(30));
    assert_eq!(settings_patches(&effects)[0].1.afk_timeout, Some(60));
    let effects = prefs_action(&mut app, NotificationPrefsAction::SetAfkTimeout(3600));
    assert_eq!(settings_patches(&effects)[0].1.afk_timeout, Some(600));
}

/// The `PATCH /users/@me` among `effects`.
fn user_patches(effects: &[Effect]) -> Vec<(EffectId, UserPatch)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PatchMe(patch),
            } => Some((*id, (**patch).clone())),
            _ => None,
        })
        .collect()
}

fn selected(app: &App) -> MentionPreference {
    let page = notif_prefs::notifications_page(app);
    let chosen: Vec<_> = page
        .mention
        .options
        .iter()
        .filter(|option| option.selected)
        .map(|option| option.value)
        .collect();
    assert_eq!(chosen.len(), 1, "one radio is selected");
    assert_eq!(chosen[0], notif_prefs::mention_preference(app));
    chosen[0]
}

#[test]
fn mention_preference_patch_and_revert() {
    let mut app = app();
    assert_eq!(selected(&app), MentionPreference::NoPreference);

    let effects = prefs_action(
        &mut app,
        NotificationPrefsAction::SetMentionPreference(MentionPreference::PreferNoMention),
    );
    let patches = user_patches(&effects);
    assert_eq!(
        patches.iter().map(|(_, patch)| patch).collect::<Vec<_>>(),
        vec![&UserPatch {
            mention_flags: Some(2),
            ..UserPatch::default()
        }]
    );
    assert_eq!(selected(&app), MentionPreference::PreferNoMention);

    // The answer is the user as changed: the session takes it, the write is done.
    let mut me: UserPrivate = serde_json::from_str(USER_ME).expect("user_me fixture");
    me.mention_flags = Some(2);
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
    assert!(app.machine.shell.notif_prefs.mention_writes.is_empty());
    assert_eq!(
        app.session.user().and_then(|user| user.mention_flags),
        Some(2)
    );
    assert_eq!(selected(&app), MentionPreference::PreferNoMention);

    // A failed write puts the server's value back.
    let effects = prefs_action(
        &mut app,
        NotificationPrefsAction::SetMentionPreference(MentionPreference::PreferMention),
    );
    assert_eq!(selected(&app), MentionPreference::PreferMention);
    let (id, patch) = user_patches(&effects).remove(0);
    assert_eq!(patch.mention_flags, Some(1));
    assert_eq!(app.admin.toast, None, "nothing failed yet");
    app.apply(failed(id));
    assert_eq!(selected(&app), MentionPreference::PreferNoMention);
    let offline = CoreError::Network("offline".to_owned());
    assert_eq!(app.admin.toast, Some(refusal_text(&offline)));

    for preference in MentionPreference::ALL {
        assert_eq!(
            MentionPreference::from_flags(preference.flags()),
            preference
        );
    }
}

/// The own user with these mention fields, as `USER_UPDATE` carries it.
fn me_with(mention_flags: Option<u32>, mention_reply_flags: Option<u32>) -> CoreEvent {
    let mut me: UserPrivate = serde_json::from_str(USER_ME).expect("user_me fixture");
    me.mention_flags = mention_flags;
    me.mention_reply_flags = mention_reply_flags;
    CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(me)))
}

#[test]
fn mention_preference_reads_both_fields_and_older_values() {
    use MentionPreference::{
        NoPreference, PreferMention, PreferMentionNoWarning, PreferNoMention,
        PreferNoMentionNoWarning,
    };
    let mut app = app();
    for (older, whole, shown) in [
        (Some(1), Some(5), PreferMentionNoWarning),
        (Some(2), Some(6), PreferNoMentionNoWarning),
        (Some(1), Some(1), PreferMention),
        // An older server: 3 and 4 are its choices without a warning.
        (Some(3), None, PreferMentionNoWarning),
        (Some(4), None, PreferNoMentionNoWarning),
        (Some(2), None, PreferNoMention),
        // The whole value decides, 0 included, and both are left out at 0.
        (Some(2), Some(0), NoPreference),
        (Some(1), Some(1), PreferMention),
        (None, None, NoPreference),
        // Bits this client does not know.
        (Some(2), Some(2 | 8), PreferNoMention),
        (None, Some(8), NoPreference),
        (None, Some(4), NoPreference),
    ] {
        let effects = app.apply(me_with(older, whole));
        assert_eq!(selected(&app), shown, "{older:?} {whole:?}");
        assert!(
            user_patches(&effects).is_empty(),
            "reading writes nothing back"
        );
    }
}

#[test]
fn choices_without_a_warning_are_written_whole_in_mention_flags() {
    let mut app = app();
    app.apply(me_with(Some(2), Some(2)));
    for (preference, flags) in [
        (MentionPreference::PreferMentionNoWarning, 5),
        (MentionPreference::PreferNoMentionNoWarning, 6),
    ] {
        let effects = prefs_action(
            &mut app,
            NotificationPrefsAction::SetMentionPreference(preference),
        );
        let (id, patch) = user_patches(&effects).remove(0);
        assert_eq!(
            serde_json::to_value(&patch).expect("serialises"),
            serde_json::json!({ "mention_flags": flags })
        );
        assert_eq!(selected(&app), preference);
        // A server that refuses it puts its own value back: the user is told, once per
        // refusal, and nothing is sent again.
        let toasts = app.admin.toasts;
        let effects = app.apply(CoreEvent::EffectFailed {
            id,
            error: CoreError::Http {
                status: 400,
                code: Some("INVALID_FORM_BODY".to_owned()),
                message: "Invalid mention flags".to_owned(),
            },
        });
        assert_eq!(selected(&app), MentionPreference::PreferNoMention);
        assert_eq!(app.admin.toast.as_deref(), Some("Invalid mention flags"));
        assert_eq!(app.admin.toasts, toasts + 1);
        assert!(user_patches(&effects).is_empty(), "{effects:?}");
    }
}

#[test]
fn page_model_strings() {
    let app = app();
    let page = notif_prefs::notifications_page(&app);

    let general = &page.general;
    assert_eq!(general.title, "General");
    assert_eq!(
        general.desktop_notifications.label,
        "Enable desktop notifications"
    );
    assert_eq!(
        general.desktop_notifications.description,
        Some(
            "Uses the OS notification center. For per-channel/per-community controls, \
             right-click a community icon and open notification settings."
        )
    );
    assert!(general.desktop_notifications.on);
    assert_eq!(general.unread_badge.label, "Enable unread message badge");
    assert!(general.unread_badge.on);
    let timeout = &general.inactive_timeout;
    assert_eq!(timeout.label, "Push notification inactive timeout");
    assert_eq!(
        timeout.description,
        "Fluxer avoids sending push notifications to your mobile devices when you are at your \
         computer. Choose how long you need to be inactive on desktop before you receive push \
         notifications."
    );
    let labels: Vec<&str> = timeout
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
    assert_eq!(timeout.options[0].seconds, 60);
    assert_eq!(timeout.options[9].seconds, 600);

    let mention = &page.mention;
    assert_eq!(mention.title, "Mention preference");
    assert_eq!(mention.group_label, "Reply mention preference");
    let radios: Vec<(&str, &str)> = mention
        .options
        .iter()
        .map(|option| (option.name, option.description))
        .collect();
    assert_eq!(
        radios,
        [
            (
                "No preference",
                "Respect the sender's intent, with no warning when they toggle the @mention"
            ),
            (
                "Prefer @mention",
                "Default replies to @mention you, and warn the sender if they disable it"
            ),
            (
                "Prefer @mention, no warning",
                "Default replies to @mention you, with no warning when the sender disables it"
            ),
            (
                "Prefer no @mention",
                "Default replies to omit the @mention, and warn the sender if they enable it"
            ),
            (
                "Prefer no @mention, no warning",
                "Default replies to omit the @mention, with no warning when the sender enables it"
            ),
        ]
    );

    let sounds = &page.sounds;
    assert_eq!(sounds.title, "Sounds");
    assert_eq!(sounds.master_label, "Master volume");
    assert_eq!(
        sounds.master_description,
        "Sets the level for every sound effect. Per-sound overrides ignore this."
    );
    assert_eq!(sounds.master_volume, 100);
    assert_eq!(sounds.master_max, 200);
    assert_eq!(sounds.master_markers, [0, 50, 100, 150, 200]);
    assert!(!sounds.can_reset_master);
    assert_eq!(sounds.reset_label, "Reset to default volume");
    assert_eq!(sounds.disable_all.label, "Disable all notification sounds");
    assert_eq!(
        sounds.disable_all.description,
        Some("Your existing notification sound settings will be preserved.")
    );
    assert!(!sounds.disable_all.on);
    let rows: Vec<(&str, bool)> = sounds
        .sounds
        .iter()
        .map(|row| (row.label, row.common))
        .collect();
    assert_eq!(
        rows,
        [
            ("Voice mute", true),
            ("Voice unmute", true),
            ("Voice deafen", true),
            ("Voice undeafen", true),
            ("User joins channel", false),
            ("User leaves channel", false),
            ("User moves channel", false),
            ("Viewer joins stream", false),
            ("Viewer leaves stream", false),
            ("Voice disconnected", false),
            ("Incoming call", true),
            ("Screen share start", false),
            ("Screen share stop", false),
            ("Camera on", false),
            ("Camera off", false),
            ("User starts streaming", false),
            ("User stops streaming", false),
        ]
    );
    assert!(sounds.sounds.iter().all(|row| row.on && !row.disabled));
    assert!(
        sounds
            .sounds
            .iter()
            .all(|row| row.preview_label == "Preview sound")
    );
    assert_eq!(sounds.show_more_label, "Show more sound effects");
    assert_eq!(sounds.show_fewer_label, "Show fewer sound effects");

    // The timeout rounds to whole minutes in 1–10, as the original.
    assert_eq!(notif_prefs::timeout_minutes(60), 1);
    assert_eq!(notif_prefs::timeout_minutes(89), 1);
    assert_eq!(notif_prefs::timeout_minutes(90), 2);
    assert_eq!(notif_prefs::timeout_minutes(0), 1);
    assert_eq!(notif_prefs::timeout_minutes(6000), 10);
}

#[test]
fn stored_round_trip() {
    let mut prefs = NotificationPrefs::default();
    prefs.apply(NotificationPrefsAction::SetMasterVolume(135));
    prefs.apply(NotificationPrefsAction::SetAllSoundsDisabled(true));
    prefs.apply(NotificationPrefsAction::SetSoundEnabled(
        NotificationSound::UserJoin,
        false,
    ));
    prefs.apply(NotificationPrefsAction::SetSoundEnabled(
        NotificationSound::ScreenShareStop,
        false,
    ));
    prefs.apply(NotificationPrefsAction::SetSoundPack(NotificationSoundPack::Cozy));
    prefs.apply(NotificationPrefsAction::SetSoundPackOverride(
        NotificationSound::Mute,
        SoundPackOverride::Original,
    ));
    prefs.apply(NotificationPrefsAction::SetSoundPackOverride(
        NotificationSound::IncomingCall,
        SoundPackOverride::Inherit,
    ));

    let stored = prefs.stored();
    // Every value is written: the volume, "Disable all", switches, default pack and mix.
    assert_eq!(stored.len(), 3 + 2 * NotificationSound::ALL.len());
    assert_eq!(stored[0], ("master_volume".to_owned(), StoredValue::Int(135)));
    assert_eq!(stored[1], ("disabled".to_owned(), StoredValue::Bool(true)));
    assert!(stored.contains(&("user-join".to_owned(), StoredValue::Bool(false))));
    assert!(stored.contains(&("incoming-ring".to_owned(), StoredValue::Bool(true))));
    assert!(stored.contains(&("sound_pack".to_owned(), StoredValue::Text("cozy".to_owned()))));
    assert!(stored.contains(&(
        "sound_pack_override_mute".to_owned(),
        StoredValue::Text("original".to_owned()),
    )));
    assert!(stored.contains(&(
        "sound_pack_override_incoming-ring".to_owned(),
        StoredValue::Text("inherit".to_owned()),
    )));

    let mut back = NotificationPrefs::default();
    back.apply_stored(stored.iter().map(|(name, value)| (name.as_str(), value.clone())));
    assert_eq!(back, prefs);

    // A value of the wrong type costs only itself; unknown names are ignored; a volume out
    // of range is brought into 0–200.
    let mut partial = NotificationPrefs::default();
    partial.apply_stored([
        ("master_volume", StoredValue::Text("loud".to_owned())),
        ("disabled", StoredValue::Int(1)),
        ("deaf", StoredValue::Bool(false)),
        ("camera-on", StoredValue::Bool(false)),
        ("future-sound", StoredValue::Bool(false)),
    ]);
    assert_eq!(partial.master_volume, 100);
    assert!(!partial.all_disabled);
    // `camera-on` is a sound since the camera (Camera plan, Task 5).
    assert_eq!(
        partial.disabled.iter().copied().collect::<Vec<_>>(),
        vec![NotificationSound::Deafen, NotificationSound::CameraOn]
    );
    let mut loud = NotificationPrefs::default();
    loud.apply_stored([("master_volume", StoredValue::Int(900))]);
    assert_eq!(loud.master_volume, 200);
    loud.apply_stored([("master_volume", StoredValue::Int(-5))]);
    assert_eq!(loud.master_volume, 0);
}

#[test]
fn view_of_the_stored_table() {
    // Nothing stored: the original's defaults (100 %, nothing off).
    assert_eq!(
        NotificationPrefs::from_stored(&StoredNotificationSounds::default()),
        NotificationPrefs::default()
    );

    let mut stored = StoredNotificationSounds::default();
    stored.set("master_volume", StoredValue::Int(900));
    stored.set("disabled", StoredValue::Text("yes".to_owned()));
    stored.set("deaf", StoredValue::Bool(false));
    stored.set("future-sound", StoredValue::Bool(false));
    let view = NotificationPrefs::from_stored(&stored);
    // Clamped, the wrong type ignored, unknown names ignored, the rest the defaults.
    assert_eq!(view.master_volume, MASTER_VOLUME_MAX);
    assert!(!view.all_disabled);
    assert_eq!(
        view.disabled.iter().copied().collect::<Vec<_>>(),
        vec![NotificationSound::Deafen]
    );

    // The whole view written back: every known name, the unknown ones untouched.
    let mut changed = view.clone();
    changed.apply(NotificationPrefsAction::SetSoundEnabled(
        NotificationSound::UserJoin,
        false,
    ));
    changed.apply_to(&mut stored);
    assert_eq!(stored.get("future-sound"), Some(&StoredValue::Bool(false)));
    assert_eq!(stored.get("master_volume"), Some(&StoredValue::Int(200)));
    assert_eq!(stored.get("user-join"), Some(&StoredValue::Bool(false)));
    assert_eq!(NotificationPrefs::from_stored(&stored), changed);
}

#[test]
fn a_change_writes_only_its_own_name() {
    let mut stored = StoredNotificationSounds::default();
    stored.set("master_volume", StoredValue::Int(120));
    stored.set("deaf", StoredValue::Bool(false));
    // A newer version's: a sound this one does not play, a value it does not know.
    stored.set("future-sound", StoredValue::Bool(false));
    stored.set("message_volume", StoredValue::Int(40));
    stored.set("theme", StoredValue::Text("chime".to_owned()));
    let planted = stored.clone();

    let mut app = app_with({
        let mut settings = LocalSettings::new(Uuid::nil(), "token".to_owned());
        *settings.notification_sounds = stored;
        settings
    });
    assert_eq!(prefs(&app).master_volume, 120);
    assert!(!prefs(&app).enabled(NotificationSound::Deafen));
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChimeAt {
            chime: Chime::Mute,
            gain: 1.2
        }]
    );

    let effects = prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundEnabled(NotificationSound::Unmute, false),
    );
    let written = saved(&effects).expect("saved").notification_sounds;
    let mut expected = planted.clone();
    expected.set("unmute", StoredValue::Bool(false));
    assert_eq!(*written, expected, "only `unmute` changed");

    let effects = prefs_action(&mut app, NotificationPrefsAction::SetMasterVolume(250));
    let written = saved(&effects).expect("saved").notification_sounds;
    expected.set("master_volume", StoredValue::Int(200));
    assert_eq!(*written, expected, "only `master_volume` changed");

    let effects = prefs_action(
        &mut app,
        NotificationPrefsAction::SetAllSoundsDisabled(true),
    );
    let written = saved(&effects).expect("saved").notification_sounds;
    expected.set("disabled", StoredValue::Bool(true));
    assert_eq!(*written, expected, "only `disabled` changed");
    assert_eq!(
        *app.machine
            .settings
            .as_ref()
            .expect("loaded")
            .notification_sounds,
        expected
    );

    // The preview, the timeout and the mention preference leave the table alone.
    for action in [
        NotificationPrefsAction::PreviewSound(NotificationSound::Mute),
        NotificationPrefsAction::SetAfkTimeout(120),
        NotificationPrefsAction::SetMentionPreference(MentionPreference::PreferMention),
    ] {
        let mut table = expected.clone();
        action.apply_to(&mut table);
        assert_eq!(table, expected, "{action:?} wrote the table");
    }
}

#[test]
fn a_sounds_own_volume_replaces_the_master() {
    let own = |percent| NotificationPrefsAction::SetSoundVolume(NotificationSound::Mute, percent);
    let mut app = app();
    prefs_action(&mut app, NotificationPrefsAction::SetMasterVolume(50));
    prefs_action(&mut app, own(150));
    // 150 %, not 150 % of 50 %; a sound without its own volume follows the master.
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChimeAt {
            chime: Chime::Mute,
            gain: 1.5
        }]
    );
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChimeAt {
            chime: Chime::Unmute,
            gain: 0.5
        }]
    );

    prefs_action(&mut app, NotificationPrefsAction::SetMasterVolume(80));
    assert_eq!(sound_volume(&app.machine, NotificationSound::Mute), Some(1.5));
    assert_eq!(sound_volume(&app.machine, NotificationSound::Unmute), Some(0.8));

    prefs_action(&mut app, own(100));
    assert_eq!(
        toggle_mute(&mut app),
        vec![AudioCommand::PlayChime(Chime::Mute)]
    );
    prefs_action(&mut app, own(250));
    assert_eq!(sound_volume(&app.machine, NotificationSound::Mute), Some(2.0));
    prefs_action(
        &mut app,
        NotificationPrefsAction::ResetSoundVolume(NotificationSound::Mute),
    );
    assert_eq!(sound_volume(&app.machine, NotificationSound::Mute), Some(0.8));
}

#[test]
fn own_volume_with_preview_switches_and_packs() {
    let call = NotificationSound::IncomingCall;
    let preview = NotificationPrefsAction::PreviewSound(call);
    let mut app = app();
    let row = |app: &App| {
        notif_prefs::notifications_page(app)
            .sounds
            .sounds
            .into_iter()
            .find(|row| row.sound == call)
            .expect("the row")
    };
    let label = |app: &App| {
        notif_prefs::notifications_page(app)
            .sounds
            .volume_overrides_label
    };
    prefs_action(&mut app, NotificationPrefsAction::SetMasterVolume(50));
    assert_eq!((row(&app).volume, row(&app).can_reset_volume), (50, false));
    assert_eq!(label(&app), None);

    // The preview plays at the sound's own volume, even with its switch off.
    prefs_action(&mut app, NotificationPrefsAction::SetSoundVolume(call, 120));
    prefs_action(&mut app, NotificationPrefsAction::SetSoundEnabled(call, false));
    let at_own_volume = vec![AudioCommand::PlayChimeAt {
        chime: Chime::IncomingCall,
        gain: 1.2,
    }];
    assert_eq!(sounds(&prefs_action(&mut app, preview)), at_own_volume);
    assert_eq!(sound_volume(&app.machine, call), None);
    assert_eq!((row(&app).volume, row(&app).can_reset_volume), (120, true));
    assert_eq!(label(&app).as_deref(), Some("1 sound with its own volume"));

    // Everything off: silent, and the volume is kept.
    prefs_action(&mut app, NotificationPrefsAction::SetSoundEnabled(call, true));
    prefs_action(&mut app, NotificationPrefsAction::SetAllSoundsDisabled(true));
    assert!(sounds(&prefs_action(&mut app, preview)).is_empty());
    assert_eq!(sound_volume(&app.machine, call), None);
    assert_eq!((row(&app).volume, row(&app).can_reset_volume), (120, false));
    prefs_action(&mut app, NotificationPrefsAction::SetAllSoundsDisabled(false));
    assert_eq!(sound_volume(&app.machine, call), Some(1.2));

    // A pack's cue plays at it too, and "Reset pack and mix" leaves it alone.
    prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundPack(NotificationSoundPack::Crystal),
    );
    assert_eq!(
        sounds(&prefs_action(&mut app, preview)),
        vec![AudioCommand::PlayChimeInPackAt {
            chime: Chime::IncomingCall,
            pack: NotificationSoundPack::Crystal,
            gain: 1.2,
        }]
    );
    assert_eq!(
        sounds(&prefs_action(&mut app, NotificationPrefsAction::PreviewSoundPack(NotificationSoundPack::Crystal))),
        vec![AudioCommand::PreviewNotificationSoundPack {
            pack: NotificationSoundPack::Crystal,
            gain: 0.5,
        }],
        "whole-pack audition uses master gain; individual cue audition uses its own",
    );
    prefs_action(&mut app, NotificationPrefsAction::ResetSoundPack);
    assert_eq!(sounds(&prefs_action(&mut app, preview)), at_own_volume);

    prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundVolume(NotificationSound::UserJoin, 10),
    );
    assert_eq!(label(&app).as_deref(), Some("2 sounds with their own volume"));
    app.apply(CoreEvent::Shell(ShellEvent::SoundAllowed(false)));
    assert!(!app.machine.shell.sound_allowed);
    assert_eq!(sound_volume(&app.machine, call), None);
    // A deliberate single-cue audition retains the existing system-DND
    // exception; ordinary sounds and whole-pack audition remain gated.
    assert_eq!(sounds(&prefs_action(&mut app, preview)), at_own_volume);
    assert!(sounds(&prefs_action(
        &mut app,
        NotificationPrefsAction::PreviewSoundPack(NotificationSoundPack::Crystal),
    )).is_empty());
    app.apply(CoreEvent::Shell(ShellEvent::SoundAllowed(true)));
    assert_eq!(sound_volume(&app.machine, call), Some(1.2));
}

#[test]
fn own_volumes_in_the_stored_table() {
    let mut stored = StoredNotificationSounds::default();
    stored.set("master_volume", StoredValue::Int(120));
    // An older version's table: every sound follows the master.
    let older = NotificationPrefs::from_stored(&stored);
    assert!(older.sound_volumes.is_empty());
    assert!(NotificationSound::ALL.into_iter().all(|sound| older.percent(sound) == 120));

    stored.set("sound_volume_mute", StoredValue::Int(900));
    stored.set("sound_volume_unmute", StoredValue::Int(-5));
    stored.set("sound_volume_deaf", StoredValue::Text("loud".to_owned()));
    stored.set("sound_volume_future-sound", StoredValue::Int(40));
    let mut view = NotificationPrefs::from_stored(&stored);
    assert_eq!(
        view.sound_volumes.clone().into_iter().collect::<Vec<_>>(),
        vec![(NotificationSound::Mute, 200), (NotificationSound::Unmute, 0)]
    );
    assert_eq!(view.percent(NotificationSound::Deafen), 120);

    // A change writes its own name, a reset deletes it; every other entry stays.
    let mut expected = stored.clone();
    let mut app = app_with({
        let mut settings = LocalSettings::new(Uuid::nil(), "token".to_owned());
        *settings.notification_sounds = stored.clone();
        settings
    });
    let effects = prefs_action(
        &mut app,
        NotificationPrefsAction::SetSoundVolume(NotificationSound::UserJoin, 250),
    );
    expected.set("sound_volume_user-join", StoredValue::Int(200));
    assert_eq!(*saved(&effects).expect("saved").notification_sounds, expected);
    let effects = prefs_action(
        &mut app,
        NotificationPrefsAction::ResetSoundVolume(NotificationSound::Mute),
    );
    expected.remove("sound_volume_mute");
    assert_eq!(expected.get("sound_volume_mute"), None);
    assert_eq!(*saved(&effects).expect("saved").notification_sounds, expected);

    // The whole view written back drops a volume it no longer has.
    view.apply(NotificationPrefsAction::ResetSoundVolume(NotificationSound::Unmute));
    view.apply_to(&mut stored);
    assert_eq!(stored.get("sound_volume_unmute"), None);
    assert_eq!(stored.get("sound_volume_mute"), Some(&StoredValue::Int(200)));
    assert_eq!(stored.get("sound_volume_future-sound"), Some(&StoredValue::Int(40)));
    assert_eq!(stored.get("sound_volume_deaf"), Some(&StoredValue::Text("loud".to_owned())));
    NotificationPrefsAction::ResetSoundVolume(NotificationSound::Deafen).apply_to(&mut stored);
    assert_eq!(stored.get("sound_volume_deaf"), Some(&StoredValue::Text("loud".to_owned())));
    assert_eq!(NotificationPrefs::from_stored(&stored), view);
}

fn sound_index(sound: NotificationSound) -> usize {
    match sound {
        NotificationSound::Mute => 0,
        NotificationSound::Unmute => 1,
        NotificationSound::Deafen => 2,
        NotificationSound::Undeafen => 3,
        NotificationSound::UserJoin => 4,
        NotificationSound::UserLeave => 5,
        NotificationSound::UserMove => 6,
        NotificationSound::ViewerJoin => 7,
        NotificationSound::ViewerLeave => 8,
        NotificationSound::VoiceDisconnect => 9,
        NotificationSound::IncomingCall => 10,
        NotificationSound::ScreenShareStart => 11,
        NotificationSound::ScreenShareStop => 12,
        NotificationSound::CameraOn => 13,
        NotificationSound::CameraOff => 14,
        NotificationSound::UserStreamStart => 15,
        NotificationSound::UserStreamStop => 16,
    }
}

#[test]
fn all_arrays_are_exhaustive() {
    let indices: Vec<usize> = NotificationSound::ALL.map(sound_index).to_vec();
    assert_eq!(
        indices,
        (0..NotificationSound::ALL.len()).collect::<Vec<_>>()
    );
    for sound in NotificationSound::ALL {
        assert_eq!(NotificationSound::parse(sound.as_str()), Some(sound));
        assert_eq!(NotificationSound::of_chime(sound.chime()), sound);
    }
    let preferences: Vec<u32> = MentionPreference::ALL
        .map(|preference| preference.flags().bits())
        .to_vec();
    assert_eq!(preferences, vec![0, 1, 5, 2, 6]);
}
