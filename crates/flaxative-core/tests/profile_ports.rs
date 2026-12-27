//! Profile editing's ports (Profile plan, Task 3; spec §5.4, §6.1, §10): the save's own
//! answer `ProfileSaved`, which the session and the users take as they take `Me` and which a
//! mention-preference write never mistakes for its own; the own profile forgotten after a
//! change; `UpdateProfile` going through the identity check; the selectors' shapes; and no
//! text or path in the `Debug` of anything new.

use std::path::PathBuf;

use flaxative_core::admin::form::{Form, ImageValue};
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::profile_edit::{
    FieldErrors, ImageNotice, ImageSlot, ProfileAction, ProfileDraft, ProfileEdit, ProfileField,
    UsernameAction, UsernameChange,
};
use flaxative_core::selectors::profile_edit as selectors;
use flaxative_core::shell::ShellAction;
use flaxative_core::shell::notif_prefs::{MentionPreference, NotificationPrefsAction};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, EffectId, ProfileAnchor,
    ProfileEntry, ProfileKey, UserAction,
};
use fluxer_proto::models::UserPatch;
use fluxer_proto::{
    GatewayEvent, LoginResponse, ReadyPayload, Snowflake, UserPrivate, UserProfileResponse,
    WellKnown,
};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const USER_PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");

/// A mark that must never show in `Debug` output.
const MARK: &str = "ZZ-SECRET-MARK";

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready")
}

/// A store with its settings loaded, logged in, after `READY`.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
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

fn me(app: &App) -> UserPrivate {
    app.session.user().expect("logged in").clone()
}

/// The own user with a changed display name, bio and pronouns.
fn changed_me(app: &App) -> UserPrivate {
    let mut user = me(app);
    user.global_name = Some("New Name".to_owned());
    user.bio = Some("A new bio".to_owned());
    user.pronouns = Some("they/them".to_owned());
    user.accent_color = Some(0x00AB_CDEF);
    user
}

fn profile_answer(user_id: Snowflake, guild_id: Option<Snowflake>) -> CoreEvent {
    let mut profile: UserProfileResponse =
        serde_json::from_str(USER_PROFILE).expect("user_profile fixture");
    profile.user.id = user_id;
    CoreEvent::Api(ApiResult::Profile {
        user_id,
        guild_id,
        profile: Box::new(profile),
    })
}

fn loaded(app: &App, user_id: Snowflake, guild_id: Option<Snowflake>) -> bool {
    matches!(
        app.profiles.entry(ProfileKey { user_id, guild_id }),
        Some(ProfileEntry::Loaded(_))
    )
}

fn marked_file() -> FileRef {
    FileRef {
        id: 7,
        source: FileSource::Path(PathBuf::from(format!("/home/someone/{MARK}/avatar.png"))),
        name: "avatar.png".to_owned(),
        size: 1234,
        content_type: "image/png".to_owned(),
    }
}

fn marked_draft() -> ProfileDraft {
    ProfileDraft {
        global_name: format!("{MARK} name"),
        pronouns: format!("{MARK} pronouns"),
        bio: format!("{MARK} bio"),
        accent_color: Some(0x0012_3456),
        avatar: ImageValue::Picked(marked_file()),
        banner: ImageValue::Server(Some("e47d52a8".to_owned())),
        timezone: Some(format!("{MARK}/Zone")),
        timezone_privacy: 1,
        hidden_badges: vec!["staff".to_owned()],
        badge_variants: Default::default(),
    }
}

/// The two ways the own user changes: this client's save, and `USER_UPDATE`.
const OWN_CHANGES: [fn(UserPrivate) -> CoreEvent; 2] = [
    |user| CoreEvent::Api(ApiResult::ProfileSaved(Box::new(user))),
    |user| CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(user))),
];

fn profile_fetches(effects: &[Effect]) -> Vec<(Snowflake, Option<Snowflake>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::FetchCachedProfile { user_id, guild_id },
                ..
            } => Some((*user_id, *guild_id)),
            _ => None,
        })
        .collect()
}

#[test]
fn profile_saved_updates_session_and_users() {
    let mut app = app();
    let user = changed_me(&app);
    app.apply(CoreEvent::Api(ApiResult::ProfileSaved(Box::new(
        user.clone(),
    ))));

    let session_user = me(&app);
    assert_eq!(session_user.global_name.as_deref(), Some("New Name"));
    assert_eq!(session_user.bio.as_deref(), Some("A new bio"));
    assert_eq!(session_user.pronouns.as_deref(), Some("they/them"));
    assert_eq!(session_user.accent_color, Some(0x00AB_CDEF));
    let public = app.users.get(user.id).expect("the own user is known");
    assert_eq!(public.global_name.as_deref(), Some("New Name"));
}

#[test]
fn profile_saved_does_not_settle_a_mention_write() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::Shell(
        ShellAction::NotificationPrefs(NotificationPrefsAction::SetMentionPreference(
            MentionPreference::PreferNoMention,
        )),
    )));
    assert_eq!(app.machine.shell.notif_prefs.mention_writes.len(), 1);

    let user = changed_me(&app);
    app.apply(CoreEvent::Api(ApiResult::ProfileSaved(Box::new(user))));
    assert_eq!(
        app.machine.shell.notif_prefs.mention_writes.len(),
        1,
        "a profile save's answer is not the mention write's"
    );

    // The mention write's own answer settles it.
    let mut answer = me(&app);
    answer.mention_flags = Some(2);
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(answer))));
    assert!(app.machine.shell.notif_prefs.mention_writes.is_empty());
}

#[test]
fn me_does_not_touch_the_profile_form() {
    let mut app = app();
    let server = ProfileDraft::from_user(&me(&app));
    let mut form = Form::new(server);
    form.draft.bio = "edited".to_owned();
    assert!(form.begin_save());
    form.draft.pronouns = "edited after save".to_owned();
    app.profile_edit = ProfileEdit {
        form: Some(form),
        flash: 3,
        write: Some(EffectId(4242)),
        username: None,
        notice: None,
        errors: FieldErrors::default(),
        badges: Default::default(),
        ..ProfileEdit::default()
    };
    let before = app.profile_edit.clone();

    let mut answer = changed_me(&app);
    answer.mention_flags = Some(2);
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(answer))));

    assert_eq!(
        app.profile_edit, before,
        "`Me` is the mention preference's answer, never the profile save's"
    );
}

#[test]
fn own_profile_forgotten_on_save_and_on_user_update() {
    let guild = Snowflake(9_000_000_000_000_001);
    for event in OWN_CHANGES {
        let mut app = app();
        let own = me(&app).id;
        app.apply(profile_answer(own, None));
        app.apply(profile_answer(own, Some(guild)));
        assert!(loaded(&app, own, None) && loaded(&app, own, Some(guild)));

        let effects = app.apply(event(changed_me(&app)));
        assert!(!loaded(&app, own, None), "the own profile is forgotten");
        assert!(
            !loaded(&app, own, Some(guild)),
            "and so is every guild's view of it"
        );
        assert!(
            profile_fetches(&effects).is_empty(),
            "nothing shows it: nothing is fetched"
        );
    }
}

#[test]
fn other_profiles_kept() {
    let other = Snowflake(1_554_240_000_000_000_999);
    for event in OWN_CHANGES {
        let mut app = app();
        app.apply(profile_answer(other, None));
        app.apply(event(changed_me(&app)));
        assert!(loaded(&app, other, None), "someone else's profile stays");
    }
}

#[test]
fn open_own_popout_is_fetched_again() {
    let mut app = app();
    let own = me(&app).id;
    let effects = app.apply(CoreEvent::User(UserAction::OpenProfile {
        user_id: own,
        guild_id: None,
        anchor: ProfileAnchor::default(),
    }));
    assert_eq!(profile_fetches(&effects), vec![(own, None)]);
    app.apply(profile_answer(own, None));

    let effects = app.apply(CoreEvent::Api(ApiResult::ProfileSaved(Box::new(
        changed_me(&app),
    ))));
    assert_eq!(
        profile_fetches(&effects),
        vec![(own, None)],
        "the open popout asks for the new profile"
    );
}

#[test]
fn update_profile_is_sudo_capable() {
    let update = ApiRequest::UpdateProfile {
        patch: Box::new(UserPatch {
            username: Some("ada".to_owned()),
            ..UserPatch::default()
        }),
        avatar: None,
        banner: None,
        sudo: None,
    };
    assert!(update.is_sudo_capable());
    assert!(!ApiRequest::PatchMe(Box::default()).is_sudo_capable());
}

#[test]
fn reducer_sends_nothing_yet() {
    let mut app = app();
    for action in [
        ProfileAction::Edit(ProfileField::Bio("text".to_owned())),
        ProfileAction::Reset,
        ProfileAction::Save,
        ProfileAction::DismissNotice,
        ProfileAction::Username(UsernameAction::Open),
    ] {
        let effects = app.apply(CoreEvent::User(UserAction::Profile(action)));
        assert!(
            !effects.iter().any(|effect| matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::UpdateProfile { .. },
                    ..
                }
            )),
            "Task 3's reducer sends nothing"
        );
    }
}

#[test]
fn logout_drops_the_profile_state() {
    let mut app = app();
    app.profile_edit.form = Some(Form::new(marked_draft()));
    app.profile_edit.username = Some(UsernameChange::default());
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.profile_edit, ProfileEdit::default());
}

#[test]
fn selectors_follow_the_form() {
    let mut app = app();
    assert_eq!(selectors::bar(&app), None, "no form, no bar");
    assert!(selectors::username(&app).is_none());

    let user = me(&app);
    let page = selectors::page(&app);
    assert_eq!(page.global_name_placeholder, user.username);
    assert_eq!(page.has_avatar, user.avatar.is_some());

    let mut form = Form::new(ProfileDraft::from_user(&user));
    assert_eq!(
        {
            app.profile_edit.form = Some(form.clone());
            selectors::bar(&app)
        },
        None,
        "a clean form has no bar"
    );
    form.draft.bio = "a bio 😀".to_owned();
    form.draft.global_name = "  Shown  ".to_owned();
    app.profile_edit.form = Some(form);
    app.profile_edit.flash = 2;
    let bar = selectors::bar(&app).expect("a dirty form shows the bar");
    assert_eq!((bar.saving, bar.error, bar.flash), (false, None, 2));

    let page = selectors::page(&app);
    assert_eq!(page.bio, "a bio 😀");
    assert_eq!(page.bio_length, 8, "UTF-16 units: the emoji counts two");

    let card = selectors::preview(&app);
    assert!(card.is_self);
    assert_eq!(card.display_name, "Shown");
    assert_eq!(card.bio.as_deref(), Some("a bio 😀"));

    app.profile_edit.username = Some(UsernameChange {
        draft: user.username.clone(),
        discriminator: user.discriminator.clone(),
        ..UsernameChange::default()
    });
    let model = selectors::username(&app).expect("the modal is open");
    assert!(!model.can_submit, "the same name cannot be submitted");
}

#[test]
fn debug_of_new_types_hides_text_and_paths() {
    let mut app = app();
    let draft = marked_draft();
    let mut form = Form::new(ProfileDraft::default());
    form.draft = draft.clone();
    let state = ProfileEdit {
        form: Some(form),
        flash: 1,
        write: Some(EffectId(1)),
        username: Some(UsernameChange {
            draft: format!("{MARK}_user"),
            saving: true,
            error: Some(format!("{MARK} refused")),
            reroll: Some(format!("{MARK}_user#0042")),
            ..UsernameChange::default()
        }),
        notice: Some(ImageNotice::TooLarge {
            slot: ImageSlot::Avatar,
            max: 10,
        }),
        errors: FieldErrors {
            bio: Some(format!("{MARK} is not allowed")),
            ..FieldErrors::default()
        },
        badges: Default::default(),
        ..ProfileEdit::default()
    };
    app.profile_edit = state.clone();

    let mut saved = changed_me(&app);
    saved.bio = Some(format!("{MARK} bio"));
    saved.pronouns = Some(format!("{MARK} pronouns"));

    let mut outputs = vec![
        format!("{draft:?}"),
        format!("{state:?}"),
        format!("{:?}", state.username),
        format!(
            "{:?}",
            ImageNotice::InvalidImage {
                slot: ImageSlot::Banner
            }
        ),
        format!("{:?}", selectors::page(&app)),
        format!("{:?}", selectors::username(&app)),
        format!("{:?}", selectors::bar(&app)),
        format!("{:?}", ApiResult::ProfileSaved(Box::new(saved))),
        format!(
            "{:?}",
            ApiRequest::UpdateProfile {
                patch: Box::new(UserPatch {
                    bio: Some(Some(format!("{MARK} bio"))),
                    pronouns: Some(Some(format!("{MARK} pronouns"))),
                    global_name: Some(Some(format!("{MARK} name"))),
                    username: Some(format!("{MARK}_user")),
                    avatar: Some(Some(format!("data:image/png;base64,{MARK}"))),
                    ..UserPatch::default()
                }),
                avatar: Some(marked_file()),
                banner: Some(marked_file()),
                sudo: None,
            }
        ),
    ];
    for field in [
        ProfileField::GlobalName(format!("{MARK} name")),
        ProfileField::Pronouns(format!("{MARK} pronouns")),
        ProfileField::Bio(format!("{MARK} bio")),
        ProfileField::AccentColor(None),
        ProfileField::Avatar(Some(marked_file())),
        ProfileField::Banner(Some(marked_file())),
    ] {
        outputs.push(format!(
            "{:?}",
            CoreEvent::User(UserAction::Profile(ProfileAction::Edit(field)))
        ));
    }
    outputs.push(format!(
        "{:?}",
        UserAction::Profile(ProfileAction::Username(UsernameAction::Edit(format!(
            "{MARK}_user"
        ))))
    ));
    for output in outputs {
        assert!(!output.contains(MARK), "content in Debug output: {output}");
    }
}
