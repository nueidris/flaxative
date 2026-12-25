//! Community profiles plan Task 6 (#1092; spec §5.1, §5.2, §5.6, §5.7, §5.9, §5.11): the
//! community profile's reducer — the scope, the load, the save, the guard, and the changes
//! made elsewhere — and a property test that no sequence writes the other profile.

#[path = "support/profile.rs"]
mod support;

use flaxative_core::admin::form::{Form, ImageValue};
use flaxative_core::admin::{AdminAction, MemberAction};
use flaxative_core::chat::port::FileRef;
use flaxative_core::event::SettingsTab;
use flaxative_core::profile_edit::community::{
    AssetChoice, AssetMode, COMMUNITY_AVATAR_NOT_CHANGED, COMMUNITY_PROFILE_UPDATED,
    CommunityDraft, CommunityEdit, CommunityField, CommunityFieldErrors, CommunityLoad,
    ProfileScope,
};
use flaxative_core::profile_edit::{self, ImageNotice, ImageSlot, ProfileAction, ProfileField};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreError, CoreEvent, Effect, EffectId, UserAction,
};
use fluxer_proto::errors::ApiFieldError;
use fluxer_proto::limits::LimitConfig;
use fluxer_proto::models::MemberProfilePatch;
use fluxer_proto::{GatewayEvent, GuildMember, Snowflake, UserProfileResponse};
use proptest::prelude::*;
use serde_json::{Value, json};
use support::*;

/// The first community of the READY fixture (the own user owns it).
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The second community of the READY fixture.
const OTHER: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// A community the user is not in.
const STRANGER: Snowflake = Snowflake(42);
/// The own user's global accent colour (`support::app`).
const GLOBAL_ACCENT: u32 = 0x0011_2233;

/// The instance's limits: per-community profiles on or off, banners allowed, avatars up to
/// `avatar_max` bytes.
fn limits(app: &mut App, per_guild: bool, avatar_max: u64) {
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "avatar_max_size": avatar_max,
            "feature_animated_avatar": 1,
            "feature_animated_banner": 1,
            "max_bio_length": 320,
            "feature_per_guild_profiles": u8::from(per_guild)
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
}

/// A logged-in store with per-community profiles, on Settings → Profile.
fn on_tab() -> App {
    let mut app = support::app();
    limits(&mut app, true, 10 * MIB);
    open_tab(&mut app);
    app
}

fn me_id(app: &App) -> Snowflake {
    me(app).id
}

fn select(app: &mut App, scope: ProfileScope) -> Vec<Effect> {
    app.apply(profile(ProfileAction::SelectScope(scope)))
}

fn cedit(app: &mut App, field: CommunityField) -> Vec<Effect> {
    app.apply(profile(ProfileAction::Community(field)))
}

fn community(app: &App) -> &CommunityEdit {
    app.profile_edit
        .community
        .as_ref()
        .expect("a community form")
}

fn cform(app: &App) -> &Form<CommunityDraft> {
    community(app)
        .form
        .as_ref()
        .expect("the community form is loaded")
}

/// The `FetchProfile` requests among `effects`: `(id, user, guild)`.
fn fetches(effects: &[Effect]) -> Vec<(EffectId, Snowflake, Option<Snowflake>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchProfile { user_id, guild_id },
            } => Some((*id, *user_id, *guild_id)),
            _ => None,
        })
        .collect()
}

/// One `UpdateOwnMemberProfile` request.
#[derive(Debug)]
struct MemberSave {
    id: EffectId,
    guild_id: Snowflake,
    patch: MemberProfilePatch,
    avatar: Option<FileRef>,
}

fn member_saves(effects: &[Effect]) -> Vec<MemberSave> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::UpdateOwnMemberProfile {
                        guild_id,
                        patch,
                        avatar,
                        ..
                    },
            } => Some(MemberSave {
                id: *id,
                guild_id: *guild_id,
                patch: (**patch).clone(),
                avatar: avatar.clone(),
            }),
            _ => None,
        })
        .collect()
}

fn only_member_save(effects: &[Effect]) -> MemberSave {
    let mut saves = member_saves(effects);
    assert_eq!(saves.len(), 1, "one UpdateOwnMemberProfile: {effects:?}");
    saves.remove(0)
}

fn user_json(id: Snowflake) -> Value {
    json!({ "id": id.0.to_string(), "username": "charles", "discriminator": "0001", "flags": 0 })
}

/// A member of `user` with `fields` over the bare minimum.
fn member_of(user: Snowflake, fields: &Value) -> GuildMember {
    let mut member = json!({
        "user": user_json(user),
        "roles": [],
        "joined_at": "2026-10-02T18:04:11.000Z",
    });
    for (key, value) in fields.as_object().expect("an object") {
        member[key] = value.clone();
    }
    serde_json::from_value(member).expect("member")
}

fn member(app: &App, fields: &Value) -> GuildMember {
    member_of(me_id(app), fields)
}

/// The profile answer for `user` in `guild` with this member (`None`: absent) and member
/// profile.
fn answer_for(
    user: Snowflake,
    guild: Snowflake,
    member_fields: Option<&Value>,
    member_profile: &Value,
) -> CoreEvent {
    let mut answer = json!({
        "user": user_json(user),
        "user_profile": { "bio": "Hello there", "pronouns": "they/them", "banner": null,
                          "banner_color": null, "accent_color": GLOBAL_ACCENT },
        "profile_badges": [],
        "operator_pass_since": null,
        "timezone_offset": null,
        "guild_member_profile": member_profile,
    });
    if let Some(fields) = member_fields {
        let mut member = json!({
            "user": user_json(user),
            "roles": [],
            "joined_at": "2026-10-02T18:04:11.000Z",
        });
        for (key, value) in fields.as_object().expect("an object") {
            member[key] = value.clone();
        }
        answer["guild_member"] = member;
    }
    let profile: UserProfileResponse = serde_json::from_value(answer).expect("profile answer");
    CoreEvent::Api(ApiResult::Profile {
        user_id: user,
        guild_id: Some(guild),
        profile: Box::new(profile),
    })
}

/// The member of the usual answer.
fn usual_member() -> Value {
    json!({ "nick": "Nick", "avatar": "aaaa1111" })
}

fn usual_member_profile() -> Value {
    json!({ "bio": "Community bio", "pronouns": "she/her", "banner": null, "accent_color": null })
}

/// The usual answer for the own user in `guild`.
fn usual_answer(app: &App, guild: Snowflake) -> CoreEvent {
    answer_for(
        me_id(app),
        guild,
        Some(&usual_member()),
        &usual_member_profile(),
    )
}

/// The draft the usual answer fills.
fn usual_draft() -> CommunityDraft {
    CommunityDraft {
        nick: "Nick".to_owned(),
        pronouns: "she/her".to_owned(),
        bio: "Community bio".to_owned(),
        accent_color: Some(GLOBAL_ACCENT),
        avatar: AssetChoice::Custom(ImageValue::Server(Some("aaaa1111".to_owned()))),
        banner: AssetChoice::Inherit,
    }
}

/// On the tab, `GUILD` chosen and its profile in.
fn loaded() -> App {
    let mut app = on_tab();
    select(&mut app, ProfileScope::Community(GUILD));
    let answer = usual_answer(&app, GUILD);
    app.apply(answer);
    assert_eq!(community(&app).load, CommunityLoad::Ready);
    app
}

fn fail(id: EffectId, error: CoreError) -> CoreEvent {
    CoreEvent::EffectFailed { id, error }
}

fn http_error() -> CoreError {
    CoreError::Http {
        status: 500,
        code: None,
        message: String::new(),
    }
}

fn saved_event(guild: Snowflake, member: GuildMember) -> CoreEvent {
    CoreEvent::Api(ApiResult::OwnMemberProfileSaved {
        guild_id: guild,
        member: Box::new(member),
    })
}

fn member_update(guild: Snowflake, member: GuildMember) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate {
        guild_id: guild,
        member: Box::new(member),
    })
}

#[test]
fn select_scope_loads_afresh() {
    let mut app = on_tab();
    let me = me_id(&app);
    // A profile for that key already answered (the popouts' cache has it): asked again all
    // the same.
    let cached = usual_answer(&app, GUILD);
    app.apply(cached);
    let effects = select(&mut app, ProfileScope::Community(GUILD));
    let asked = fetches(&effects);
    assert_eq!(asked.len(), 1, "{effects:?}");
    let (id, user, guild) = asked[0];
    assert_eq!((user, guild), (me, Some(GUILD)));
    assert_eq!(app.profile_edit.scope, ProfileScope::Community(GUILD));
    assert_eq!(community(&app).guild_id, GUILD);
    assert_eq!(community(&app).load, CommunityLoad::Loading(id));
    assert!(community(&app).form.is_none());

    // A community the user is not in changes nothing.
    let mut app = on_tab();
    let before = app.profile_edit.clone();
    let effects = select(&mut app, ProfileScope::Community(STRANGER));
    assert!(fetches(&effects).is_empty());
    assert_eq!(app.profile_edit, before);

    // Off the tab, "Profile type" does nothing.
    let mut app = support::app();
    limits(&mut app, true, 10 * MIB);
    let effects = select(&mut app, ProfileScope::Community(GUILD));
    assert!(fetches(&effects).is_empty());
    assert_eq!(app.profile_edit.scope, ProfileScope::Global);
}

#[test]
fn the_answer_fills_the_form() {
    let app = loaded();
    let form = cform(&app);
    assert_eq!(form.server, usual_draft());
    assert_eq!(form.draft, form.server);
    assert!(!profile_edit::community::draft::dirty(form));
    // The community's own colour wins over the global one.
    let mut app = on_tab();
    select(&mut app, ProfileScope::Community(GUILD));
    let answer = answer_for(
        me_id(&app),
        GUILD,
        Some(&usual_member()),
        &json!({ "bio": null, "pronouns": null, "banner": null, "accent_color": 0x00ff00 }),
    );
    app.apply(answer);
    assert_eq!(cform(&app).server.accent_color, Some(0x00ff00));
    assert_eq!(cform(&app).server.bio, "");
}

#[test]
fn answers_for_another_guild_are_ignored() {
    let mut app = on_tab();
    select(&mut app, ProfileScope::Community(GUILD));
    let other_guild = usual_answer(&app, OTHER);
    app.apply(other_guild);
    assert!(matches!(community(&app).load, CommunityLoad::Loading(_)));
    assert!(community(&app).form.is_none());
    let other_user = answer_for(
        Snowflake(7),
        GUILD,
        Some(&usual_member()),
        &usual_member_profile(),
    );
    app.apply(other_user);
    assert!(matches!(community(&app).load, CommunityLoad::Loading(_)));
    // The global profile's answer neither.
    let me = me_id(&app);
    let global = match usual_answer(&app, GUILD) {
        CoreEvent::Api(ApiResult::Profile { profile, .. }) => CoreEvent::Api(ApiResult::Profile {
            user_id: me,
            guild_id: None,
            profile,
        }),
        _ => unreachable!(),
    };
    app.apply(global);
    assert!(matches!(community(&app).load, CommunityLoad::Loading(_)));
    let right = usual_answer(&app, GUILD);
    app.apply(right);
    assert_eq!(cform(&app).server, usual_draft());
    // Once loaded, another community's answer does not touch the form.
    let late = answer_for(
        me,
        OTHER,
        Some(&json!({ "nick": "Elsewhere" })),
        &usual_member_profile(),
    );
    app.apply(late);
    assert_eq!(cform(&app).server, usual_draft());
    assert_eq!(cform(&app).draft, usual_draft());
}

#[test]
fn an_answer_without_a_member_fails() {
    let mut app = on_tab();
    select(&mut app, ProfileScope::Community(GUILD));
    let answer = answer_for(me_id(&app), GUILD, None, &usual_member_profile());
    app.apply(answer);
    assert_eq!(community(&app).load, CommunityLoad::Failed);
    assert!(community(&app).form.is_none());
}

#[test]
fn a_failed_fetch_and_try_again() {
    let mut app = on_tab();
    let effects = select(&mut app, ProfileScope::Community(GUILD));
    let (id, ..) = fetches(&effects)[0];
    app.apply(fail(id, http_error()));
    assert_eq!(community(&app).load, CommunityLoad::Failed);
    let effects = app.apply(profile(ProfileAction::RetryCommunity));
    let asked = fetches(&effects);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].2, Some(GUILD));
    assert_eq!(community(&app).load, CommunityLoad::Loading(asked[0].0));
    // Once more while it is out: nothing.
    let effects = app.apply(profile(ProfileAction::RetryCommunity));
    assert!(fetches(&effects).is_empty());
    let answer = usual_answer(&app, GUILD);
    app.apply(answer);
    assert_eq!(community(&app).load, CommunityLoad::Ready);
    // A failure of an unrelated request leaves the loaded form.
    app.apply(fail(EffectId(999_999), http_error()));
    assert_eq!(community(&app).load, CommunityLoad::Ready);
}

#[test]
fn select_scope_refused_while_dirty_or_saving() {
    // The global form is dirty: no community.
    let mut app = on_tab();
    edit(&mut app, ProfileField::Bio("A draft".to_owned()));
    let flash = app.profile_edit.flash;
    let effects = select(&mut app, ProfileScope::Community(GUILD));
    assert!(fetches(&effects).is_empty());
    assert_eq!(app.profile_edit.flash, flash + 1);
    assert_eq!(app.profile_edit.scope, ProfileScope::Global);
    assert!(app.profile_edit.community.is_none());

    // The community form is dirty: neither the global profile nor another community.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Pronouns("he/him".to_owned()));
    for scope in [ProfileScope::Global, ProfileScope::Community(OTHER)] {
        let flash = app.profile_edit.flash;
        let effects = select(&mut app, scope);
        assert!(fetches(&effects).is_empty(), "{scope:?}");
        assert_eq!(app.profile_edit.flash, flash + 1, "{scope:?}");
        assert_eq!(app.profile_edit.scope, ProfileScope::Community(GUILD));
        assert_eq!(cform(&app).draft.pronouns, "he/him");
    }

    // A save is out, the draft back to the server's: still refused.
    app.apply(profile(ProfileAction::Save));
    cedit(&mut app, CommunityField::Pronouns("she/her".to_owned()));
    assert!(!profile_edit::community::draft::dirty(cform(&app)));
    let flash = app.profile_edit.flash;
    select(&mut app, ProfileScope::Global);
    assert_eq!(app.profile_edit.flash, flash + 1);
    assert_eq!(app.profile_edit.scope, ProfileScope::Community(GUILD));

    // Clean: back to the global profile, the community's state gone.
    let mut app = loaded();
    let effects = select(&mut app, ProfileScope::Global);
    assert!(!any_request(&effects));
    assert_eq!(app.profile_edit.scope, ProfileScope::Global);
    assert!(app.profile_edit.community.is_none());
}

#[test]
fn save_goes_to_the_scope() {
    let mut app = loaded();
    // Clean: nothing.
    let effects = app.apply(profile(ProfileAction::Save));
    assert!(!any_request(&effects));
    cedit(&mut app, CommunityField::Pronouns(" he/him ".to_owned()));
    let effects = app.apply(profile(ProfileAction::Save));
    assert!(sent(&effects).is_empty(), "no UpdateProfile in a community");
    let write = only_member_save(&effects);
    assert_eq!(write.guild_id, GUILD);
    assert_eq!(
        write.patch,
        MemberProfilePatch {
            pronouns: Some(Some("he/him".to_owned())),
            ..MemberProfilePatch::default()
        }
    );
    assert_eq!(community(&app).write, Some(write.id));
    assert!(cform(&app).saving);
    // While it is out: nothing more.
    cedit(&mut app, CommunityField::Bio("More".to_owned()));
    let effects = app.apply(profile(ProfileAction::Save));
    assert!(!any_request(&effects));

    // In the global scope, the reverse.
    let mut app = on_tab();
    edit(&mut app, ProfileField::Bio("Global".to_owned()));
    let effects = save(&mut app);
    assert!(member_saves(&effects).is_empty());
    assert_eq!(sent(&effects).len(), 1);
}

#[test]
fn saved() {
    let mut app = loaded();
    let global_before = app.profile_edit.form.clone();
    cedit(&mut app, CommunityField::Pronouns(" he/him ".to_owned()));
    cedit(&mut app, CommunityField::Bio("New bio".to_owned()));
    let effects = app.apply(profile(ProfileAction::Save));
    only_member_save(&effects);
    // Edited after "Save changes": the user's value stays.
    cedit(&mut app, CommunityField::Nick("Later".to_owned()));
    let toasts = app.admin.toasts;
    let answer = member(&app, &json!({ "nick": "Nick", "avatar": "aaaa1111" }));
    app.apply(saved_event(GUILD, answer));
    let form = cform(&app);
    assert_eq!(
        form.server,
        CommunityDraft {
            pronouns: "he/him".to_owned(),
            bio: "New bio".to_owned(),
            ..usual_draft()
        }
    );
    assert_eq!(form.draft.nick, "Later");
    assert_eq!(form.draft.pronouns, "he/him");
    assert_eq!(form.draft.bio, "New bio");
    assert!(!form.saving);
    assert!(community(&app).write.is_none());
    assert_eq!(community(&app).errors, CommunityFieldErrors::default());
    assert_eq!(app.admin.toast.as_deref(), Some(COMMUNITY_PROFILE_UPDATED));
    assert_eq!(app.admin.toasts, toasts + 1);
    assert_eq!(
        app.profile_edit.form, global_before,
        "the global form is untouched"
    );

    // A new picture: the form settles on the member's hash.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Avatar(png(5)));
    let effects = app.apply(profile(ProfileAction::Save));
    let save = only_member_save(&effects);
    assert_eq!(save.avatar.map(|file| file.id), Some(5));
    let answer = member(&app, &json!({ "nick": "Nick", "avatar": "bbbb2222" }));
    app.apply(saved_event(GUILD, answer));
    let hash = AssetChoice::Custom(ImageValue::Server(Some("bbbb2222".to_owned())));
    assert_eq!(cform(&app).server.avatar, hash);
    assert_eq!(cform(&app).draft.avatar, hash);
    assert!(!profile_edit::community::draft::dirty(cform(&app)));

    // "Don't show": the flags come back.
    let mut app = loaded();
    cedit(&mut app, CommunityField::AvatarMode(AssetMode::Unset));
    let effects = app.apply(profile(ProfileAction::Save));
    let save = only_member_save(&effects);
    assert_eq!(save.patch.avatar, Some(None));
    assert_eq!(save.patch.profile_flags, Some(Some(1)));
    let answer = member(&app, &json!({ "nick": "Nick", "profile_flags": 1 }));
    app.apply(saved_event(GUILD, answer));
    assert_eq!(cform(&app).server.avatar, AssetChoice::Unset);
    assert!(!profile_edit::community::draft::dirty(cform(&app)));
}

#[test]
fn failed() {
    let mut app = loaded();
    cedit(&mut app, CommunityField::Bio("Too long".to_owned()));
    let effects = app.apply(profile(ProfileAction::Save));
    let id = only_member_save(&effects).id;
    let refusal = CoreError::Invalid {
        message: "bad".to_owned(),
        fields: vec![
            ApiFieldError {
                path: "bio".to_owned(),
                code: None,
                message: "Bio is too long".to_owned(),
            },
            ApiFieldError {
                path: "avatar".to_owned(),
                code: None,
                message: "Slow down".to_owned(),
            },
        ],
    };
    app.apply(fail(id, refusal));
    let edit_state = community(&app);
    assert_eq!(edit_state.errors.bio.as_deref(), Some("Bio is too long"));
    assert_eq!(edit_state.errors.avatar.as_deref(), Some("Slow down"));
    assert!(edit_state.write.is_none());
    let form = cform(&app);
    assert_eq!(form.error, None, "the bar has no error");
    assert!(!form.saving);
    assert_eq!(form.draft.bio, "Too long");
    // Editing a field clears its message only.
    cedit(&mut app, CommunityField::Bio("Shorter".to_owned()));
    assert_eq!(community(&app).errors.bio, None);
    assert_eq!(community(&app).errors.avatar.as_deref(), Some("Slow down"));

    // A refusal naming nothing the form knows: the bar.
    let effects = app.apply(profile(ProfileAction::Save));
    let id = only_member_save(&effects).id;
    assert_eq!(community(&app).errors, CommunityFieldErrors::default());
    let refusal = CoreError::Invalid {
        message: "Unknown community".to_owned(),
        fields: vec![ApiFieldError {
            path: "guild_id".to_owned(),
            code: None,
            message: "Unknown community".to_owned(),
        }],
    };
    let text = profile_edit::refusal_text(&refusal);
    app.apply(fail(id, refusal));
    assert_eq!(cform(&app).error.as_deref(), Some(text.as_str()));
    assert_eq!(cform(&app).draft.bio, "Shorter");
    assert_eq!(community(&app).errors, CommunityFieldErrors::default());

    // Any other failure: the bar too.
    let effects = app.apply(profile(ProfileAction::Save));
    let id = only_member_save(&effects).id;
    app.apply(fail(id, http_error()));
    assert_eq!(
        cform(&app).error.as_deref(),
        Some(profile_edit::refusal_text(&http_error()).as_str())
    );
}

#[test]
fn reset_restores_the_server_values_and_the_notice_goes() {
    let mut app = support::app();
    limits(&mut app, true, MIB);
    open_tab(&mut app);
    select(&mut app, ProfileScope::Community(GUILD));
    let answer = usual_answer(&app, GUILD);
    app.apply(answer);
    cedit(&mut app, CommunityField::Pronouns("he/him".to_owned()));
    cedit(&mut app, CommunityField::BannerMode(AssetMode::Unset));
    // Too large: the alert, the draft left.
    cedit(
        &mut app,
        CommunityField::Avatar(file(9, "big.png", "image/png", 2 * MIB)),
    );
    assert_eq!(
        community(&app).notice,
        Some(ImageNotice::TooLarge {
            slot: ImageSlot::Avatar,
            max: MIB
        })
    );
    assert_eq!(cform(&app).draft.avatar, usual_draft().avatar);
    app.apply(profile(ProfileAction::Reset));
    assert_eq!(cform(&app).draft, usual_draft());
    assert_eq!(community(&app).notice, None);
    // "DismissNotice" closes the alert of the scope's form.
    cedit(
        &mut app,
        CommunityField::Avatar(file(9, "big.png", "image/png", 2 * MIB)),
    );
    assert!(community(&app).notice.is_some());
    app.apply(profile(ProfileAction::DismissNotice));
    assert_eq!(community(&app).notice, None);
}

#[test]
fn guard_with_a_dirty_community_form() {
    let mut app = loaded();
    cedit(&mut app, CommunityField::Pronouns("he/him".to_owned()));
    let before = app.profile_edit.clone();
    let effects = app.apply(user(UserAction::OpenSettings(Some(
        SettingsTab::VoiceVideo,
    ))));
    assert!(effects.is_empty());
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
    assert_eq!(app.profile_edit.flash, before.flash + 1);
    let effects = app.apply(user(UserAction::CloseSettings));
    assert!(effects.is_empty());
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
    assert_eq!(app.profile_edit.flash, before.flash + 2);
    assert_eq!(app.profile_edit.community, before.community);
}

#[test]
fn leaving_the_tab_clean_resets_the_scope() {
    let mut app = loaded();
    app.apply(user(UserAction::OpenSettings(Some(
        SettingsTab::VoiceVideo,
    ))));
    assert_eq!(app.profile_edit.scope, ProfileScope::Global);
    assert!(app.profile_edit.community.is_none());
    assert!(app.profile_edit.form.is_none());
    // While loading too.
    let mut app = on_tab();
    select(&mut app, ProfileScope::Community(GUILD));
    app.apply(user(UserAction::CloseSettings));
    assert_eq!(app.profile_edit.scope, ProfileScope::Global);
    assert!(app.profile_edit.community.is_none());
}

#[test]
fn leaving_dirty_keeps_scope_and_draft() {
    let mut app = loaded();
    cedit(&mut app, CommunityField::Pronouns("he/him".to_owned()));
    // Left by another route than the screen's own navigation (spec §13 D5).
    app.ui.settings = None;
    app.apply(user(UserAction::OpenSettings(Some(
        SettingsTab::VoiceVideo,
    ))));
    assert_eq!(app.profile_edit.scope, ProfileScope::Community(GUILD));
    assert_eq!(cform(&app).draft.pronouns, "he/him");
    assert!(app.profile_edit.form.is_some(), "the global form waits too");
    open_tab(&mut app);
    assert_eq!(app.profile_edit.scope, ProfileScope::Community(GUILD));
    assert_eq!(cform(&app).draft.pronouns, "he/him");
    assert!(profile_edit::community::draft::dirty(cform(&app)));
}

#[test]
fn open_community_profile() {
    // Clean: the tab, the scope, the fetch.
    let mut app = support::app();
    limits(&mut app, true, 10 * MIB);
    let effects = app.apply(user(UserAction::OpenCommunityProfile(GUILD)));
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
    assert_eq!(app.profile_edit.scope, ProfileScope::Community(GUILD));
    let asked = fetches(&effects);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].2, Some(GUILD));
    assert!(app.profile_edit.form.is_some(), "the global form is built");
    // Again for the same community while it is shown: nothing more.
    let effects = app.apply(user(UserAction::OpenCommunityProfile(GUILD)));
    assert!(fetches(&effects).is_empty());

    // A dirty form waits: the tab opens on it, the bar flashes, the scope stays.
    let mut app = on_tab();
    edit(&mut app, ProfileField::Bio("A draft".to_owned()));
    app.ui.settings = None;
    let flash = app.profile_edit.flash;
    let effects = app.apply(user(UserAction::OpenCommunityProfile(GUILD)));
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
    assert_eq!(app.profile_edit.flash, flash + 1);
    assert_eq!(app.profile_edit.scope, ProfileScope::Global);
    assert!(fetches(&effects).is_empty());
    assert_eq!(
        app.profile_edit.form.as_ref().expect("form").draft.bio,
        "A draft"
    );

    // A dirty community draft for another community: the same.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Pronouns("he/him".to_owned()));
    app.ui.settings = None;
    let flash = app.profile_edit.flash;
    app.apply(user(UserAction::OpenCommunityProfile(OTHER)));
    assert_eq!(app.profile_edit.flash, flash + 1);
    assert_eq!(app.profile_edit.scope, ProfileScope::Community(GUILD));

    // A community the user is not in: the tab opens on the global profile.
    let mut app = support::app();
    let effects = app.apply(user(UserAction::OpenCommunityProfile(STRANGER)));
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
    assert_eq!(app.profile_edit.scope, ProfileScope::Global);
    assert!(fetches(&effects).is_empty());
}

#[test]
fn own_member_update_from_elsewhere() {
    let mut app = loaded();
    let me = me_id(&app);
    // Another member's update: nothing.
    let effects = app.apply(member_update(
        GUILD,
        member_of(Snowflake(7), &json!({ "nick": "Someone" })),
    ));
    assert!(fetches(&effects).is_empty());
    assert_eq!(cform(&app).server, usual_draft());
    // The own member in another community: nothing.
    let update = member(&app, &json!({ "nick": "Elsewhere" }));
    let effects = app.apply(member_update(OTHER, update));
    assert!(fetches(&effects).is_empty());
    assert_eq!(cform(&app).server, usual_draft());

    // A clean form follows, and the profile is asked for again.
    let update = member(&app, &json!({ "nick": "Elsewhere", "avatar": "aaaa1111" }));
    let effects = app.apply(member_update(GUILD, update));
    assert_eq!(cform(&app).draft.nick, "Elsewhere");
    assert_eq!(cform(&app).server.nick, "Elsewhere");
    let asked = fetches(&effects);
    assert_eq!(asked.len(), 1);
    assert_eq!((asked[0].1, asked[0].2), (me, Some(GUILD)));
    // Its answer brings the texts; the clean form follows.
    let answer = answer_for(
        me,
        GUILD,
        Some(&json!({ "nick": "Elsewhere", "avatar": "aaaa1111" })),
        &json!({ "bio": "Changed elsewhere", "pronouns": "she/her", "banner": null,
                 "accent_color": null }),
    );
    app.apply(answer);
    assert_eq!(cform(&app).draft.bio, "Changed elsewhere");
    assert_eq!(community(&app).load, CommunityLoad::Ready);

    // A dirty form keeps the touched fields.
    cedit(&mut app, CommunityField::Pronouns("mine".to_owned()));
    let update = member(&app, &json!({ "nick": "Again" }));
    app.apply(member_update(GUILD, update));
    let form = cform(&app);
    assert_eq!(form.draft.pronouns, "mine");
    assert_eq!(form.draft.nick, "Again");
    assert_eq!(form.draft.avatar, AssetChoice::Inherit);

    // The echo of this client's save arriving while the save is out: nothing, and the
    // answer settles the form. The echo has come, so a later update saying the same is
    // from elsewhere and the profile is asked for.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Nick("Saved".to_owned()));
    app.apply(profile(ProfileAction::Save));
    assert!(community(&app).echo_due);
    let echo = member(&app, &json!({ "nick": "Saved", "avatar": "aaaa1111" }));
    let effects = app.apply(member_update(GUILD, echo.clone()));
    assert!(fetches(&effects).is_empty());
    assert!(!community(&app).echo_due);
    assert!(cform(&app).saving);
    app.apply(saved_event(GUILD, echo.clone()));
    assert_eq!(cform(&app).server.nick, "Saved");
    let effects = app.apply(member_update(GUILD, echo));
    assert_eq!(fetches(&effects).len(), 1);
}

#[test]
fn own_save_then_its_echo_asks_for_nothing() {
    let mut app = loaded();
    cedit(&mut app, CommunityField::Bio("Saved here".to_owned()));
    let effects = app.apply(profile(ProfileAction::Save));
    only_member_save(&effects);
    let echo = member(&app, &usual_member());
    app.apply(saved_event(GUILD, echo.clone()));
    assert!(community(&app).echo_due, "the echo is still due");
    let settled = cform(&app).clone();
    let effects = app.apply(member_update(GUILD, echo.clone()));
    assert!(fetches(&effects).is_empty(), "the echo asks for nothing");
    assert!(!community(&app).echo_due);
    assert_eq!(cform(&app), &settled);
    // Only one echo was due: the same update again is from elsewhere.
    let effects = app.apply(member_update(GUILD, echo));
    assert_eq!(fetches(&effects).len(), 1);

    // A refused save sends no echo: the next update is from elsewhere.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Bio("Refused".to_owned()));
    let write = only_member_save(&app.apply(profile(ProfileAction::Save)));
    app.apply(fail(write.id, http_error()));
    assert!(!community(&app).echo_due);
    let effects = app.apply(member_update(GUILD, member(&app, &usual_member())));
    assert_eq!(fetches(&effects).len(), 1);

    // A new scope forgets the echo.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Bio("Saved".to_owned()));
    only_member_save(&app.apply(profile(ProfileAction::Save)));
    app.apply(saved_event(GUILD, member(&app, &usual_member())));
    select(&mut app, ProfileScope::Global);
    select(&mut app, ProfileScope::Community(GUILD));
    let answer = usual_answer(&app, GUILD);
    app.apply(answer);
    assert!(!community(&app).echo_due);
    let effects = app.apply(member_update(GUILD, member(&app, &usual_member())));
    assert_eq!(fetches(&effects).len(), 1);
}

#[test]
fn a_bio_only_change_from_elsewhere_is_followed() {
    let me_bio = |bio: &str| json!({ "bio": bio, "pronouns": "she/her", "banner": null, "accent_color": null });
    // Clean: one fetch, and its answer shows the new bio.
    let mut app = loaded();
    let me = me_id(&app);
    let before = cform(&app).clone();
    let effects = app.apply(member_update(GUILD, member(&app, &usual_member())));
    let asked = fetches(&effects);
    assert_eq!(asked.len(), 1);
    assert_eq!((asked[0].1, asked[0].2), (me, Some(GUILD)));
    assert_eq!(cform(&app), &before, "nothing changes before the answer");
    app.apply(answer_for(
        me,
        GUILD,
        Some(&usual_member()),
        &me_bio("Changed elsewhere"),
    ));
    let form = cform(&app);
    assert_eq!(form.server.bio, "Changed elsewhere");
    assert_eq!(form.draft.bio, "Changed elsewhere");
    assert!(!profile_edit::community::draft::dirty(form), "still clean");

    // Dirty: the touched field stays, the bio is rebased under it.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Pronouns("mine".to_owned()));
    let effects = app.apply(member_update(GUILD, member(&app, &usual_member())));
    assert_eq!(fetches(&effects).len(), 1);
    app.apply(answer_for(
        me,
        GUILD,
        Some(&usual_member()),
        &me_bio("Changed again"),
    ));
    let form = cform(&app);
    assert_eq!(form.server.bio, "Changed again");
    assert_eq!(form.draft.bio, "Changed again");
    assert_eq!(form.draft.pronouns, "mine");
    assert!(profile_edit::community::draft::dirty(form));

    // A touched bio keeps the user's text over the one from elsewhere.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Bio("Typed".to_owned()));
    app.apply(member_update(GUILD, member(&app, &usual_member())));
    app.apply(answer_for(
        me,
        GUILD,
        Some(&usual_member()),
        &me_bio("From elsewhere"),
    ));
    let form = cform(&app);
    assert_eq!(form.server.bio, "From elsewhere");
    assert_eq!(form.draft.bio, "Typed");
}

#[test]
fn user_update_moves_the_colour_baseline() {
    let mut app = loaded();
    assert_eq!(cform(&app).draft.accent_color, Some(GLOBAL_ACCENT));
    let update = user_update(&app, |user| user.accent_color = Some(0x0044_5566));
    app.apply(update);
    let form = cform(&app);
    assert_eq!(form.server.accent_color, Some(0x0044_5566));
    assert_eq!(form.draft.accent_color, Some(0x0044_5566));
    assert!(!profile_edit::community::draft::dirty(form));

    // The community's own colour stays.
    let mut app = on_tab();
    select(&mut app, ProfileScope::Community(GUILD));
    let answer = answer_for(
        me_id(&app),
        GUILD,
        Some(&usual_member()),
        &json!({ "bio": null, "pronouns": null, "banner": null, "accent_color": 0x00ff00 }),
    );
    app.apply(answer);
    let update = user_update(&app, |user| user.accent_color = Some(0x0044_5566));
    app.apply(update);
    assert_eq!(cform(&app).server.accent_color, Some(0x00ff00));
    assert_eq!(cform(&app).draft.accent_color, Some(0x00ff00));
}

#[test]
fn leaving_the_community_drops_everything() {
    let leave_events = |app: &App| {
        vec![
            CoreEvent::Gateway(GatewayEvent::GuildDelete {
                id: GUILD,
                unavailable: false,
            }),
            CoreEvent::Gateway(GatewayEvent::GuildMemberRemove {
                guild_id: GUILD,
                user: serde_json::from_value(json!({ "id": me_id(app).0.to_string() }))
                    .expect("user ref"),
            }),
        ]
    };
    for index in 0..2 {
        let mut app = loaded();
        cedit(&mut app, CommunityField::Pronouns("he/him".to_owned()));
        let event = leave_events(&app).remove(index);
        app.apply(event);
        assert_eq!(app.profile_edit.scope, ProfileScope::Global, "{index}");
        assert!(app.profile_edit.community.is_none(), "{index}");
        assert!(flaxative_core::selectors::profile_edit::bar(&app).is_none());
    }
    // An outage, or another member leaving: the draft stays.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Pronouns("he/him".to_owned()));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildDelete {
        id: GUILD,
        unavailable: true,
    }));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberRemove {
        guild_id: GUILD,
        user: serde_json::from_value(json!({ "id": "7" })).expect("user ref"),
    }));
    assert_eq!(app.profile_edit.scope, ProfileScope::Community(GUILD));
    assert_eq!(cform(&app).draft.pronouns, "he/him");
}

#[test]
fn logout_drops_everything() {
    let mut app = loaded();
    cedit(&mut app, CommunityField::Pronouns("he/him".to_owned()));
    app.apply(profile(ProfileAction::Save));
    app.apply(user(UserAction::Logout));
    assert_eq!(app.profile_edit.scope, ProfileScope::Global);
    assert!(app.profile_edit.community.is_none());
}

#[test]
fn rights_come_from_the_inputs() {
    // Not the owner, and no role gives CHANGE_NICKNAME: the nickname does not move.
    let mut app = on_tab();
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("the fixture's community")
        .guild
        .owner_id = Snowflake(7);
    select(&mut app, ProfileScope::Community(GUILD));
    let answer = usual_answer(&app, GUILD);
    app.apply(answer);
    cedit(&mut app, CommunityField::Nick("New".to_owned()));
    assert_eq!(cform(&app).draft.nick, "Nick");
    cedit(&mut app, CommunityField::Pronouns("he/him".to_owned()));
    assert_eq!(cform(&app).draft.pronouns, "he/him");
    // The owner may.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Nick("New".to_owned()));
    assert_eq!(cform(&app).draft.nick, "New");

    // Without per-community profiles: the three fields the server would drop do not move,
    // the avatar and the modes do.
    let mut app = loaded_free();
    cedit(&mut app, CommunityField::Bio("Bio".to_owned()));
    cedit(&mut app, CommunityField::AccentColor(Some(0x00ff_0000)));
    cedit(&mut app, CommunityField::Banner(png(4)));
    assert_eq!(cform(&app).draft, usual_draft());
    cedit(&mut app, CommunityField::Avatar(png(3)));
    assert_eq!(
        cform(&app).draft.avatar,
        AssetChoice::Custom(ImageValue::Picked(png(3)))
    );
    cedit(&mut app, CommunityField::AvatarMode(AssetMode::Unset));
    assert_eq!(cform(&app).draft.avatar, AssetChoice::Unset);
}

/// [`loaded`] on an instance without per-community profiles.
fn loaded_free() -> App {
    let mut app = support::app();
    limits(&mut app, false, 10 * MIB);
    open_tab(&mut app);
    select(&mut app, ProfileScope::Community(GUILD));
    let answer = usual_answer(&app, GUILD);
    app.apply(answer);
    app
}

#[test]
fn a_free_static_avatar_saves_on_the_servers_hash() {
    let mut app = loaded_free();
    let global = app.profile_edit.form.clone();
    let user_avatar = me(&app).avatar.clone();
    cedit(&mut app, CommunityField::Avatar(png(5)));
    let effects = app.apply(profile(ProfileAction::Save));
    assert!(sent(&effects).is_empty(), "the global profile is not sent");
    let save = only_member_save(&effects);
    assert_eq!(save.guild_id, GUILD);
    assert_eq!(save.avatar.map(|file| file.id), Some(5));
    assert!(save.patch.is_empty());
    let answer = member(&app, &json!({ "nick": "Nick", "avatar": "bbbb2222" }));
    app.apply(saved_event(GUILD, answer));
    let hash = AssetChoice::Custom(ImageValue::Server(Some("bbbb2222".to_owned())));
    assert_eq!(cform(&app).draft.avatar, hash);
    assert_eq!(community(&app).errors, CommunityFieldErrors::default());
    assert_eq!(app.admin.toast.as_deref(), Some(COMMUNITY_PROFILE_UPDATED));
    assert_eq!(app.profile_edit.form, global);
    assert_eq!(me(&app).avatar, user_avatar);
}

#[test]
fn an_avatar_the_server_dropped_is_rolled_back_and_said() {
    // An older instance answers 200 with the member's old avatar, or with none.
    for returned in [
        json!({ "nick": "New", "avatar": "aaaa1111" }),
        json!({ "nick": "New" }),
    ] {
        let mut app = loaded_free();
        cedit(&mut app, CommunityField::Avatar(png(5)));
        cedit(&mut app, CommunityField::Nick("New".to_owned()));
        only_member_save(&app.apply(profile(ProfileAction::Save)));
        let toasts = app.admin.toasts;
        let answer = member(&app, &returned);
        let effects = app.apply(saved_event(GUILD, answer.clone()));
        assert!(member_saves(&effects).is_empty(), "nothing is sent again");
        let form = cform(&app);
        let expected = returned
            .get("avatar")
            .map_or(AssetChoice::Inherit, |_| usual_draft().avatar);
        assert_eq!(form.server.avatar, expected);
        assert_eq!(form.draft.avatar, expected, "rolled back");
        assert_eq!(form.draft.nick, "New", "the rest was saved");
        assert!(!profile_edit::community::draft::dirty(form));
        assert_eq!(
            community(&app).errors.avatar.as_deref(),
            Some(COMMUNITY_AVATAR_NOT_CHANGED)
        );
        assert_eq!(
            app.admin.toast.as_deref(),
            Some(COMMUNITY_AVATAR_NOT_CHANGED)
        );
        assert_eq!(app.admin.toasts, toasts + 1, "one toast");
        // The next member update is followed, not taken for this save's echo.
        let effects = app.apply(member_update(GUILD, answer));
        assert_eq!(fetches(&effects).len(), 1);
        // Another choice clears the message.
        cedit(&mut app, CommunityField::AvatarMode(AssetMode::Unset));
        assert_eq!(community(&app).errors.avatar, None);
    }

    // With per-community profiles the same hash is the same picture sent again.
    let mut app = loaded();
    cedit(&mut app, CommunityField::Avatar(png(5)));
    only_member_save(&app.apply(profile(ProfileAction::Save)));
    let answer = member(&app, &usual_member());
    app.apply(saved_event(GUILD, answer));
    assert_eq!(community(&app).errors.avatar, None);
    assert_eq!(app.admin.toast.as_deref(), Some(COMMUNITY_PROFILE_UPDATED));
}

#[test]
fn a_refused_avatar_keeps_the_draft_and_says_why() {
    let picked = AssetChoice::Custom(ImageValue::Picked(png(5)));
    // 400 on `avatar`: under it.
    let mut app = loaded_free();
    cedit(&mut app, CommunityField::Avatar(png(5)));
    let id = only_member_save(&app.apply(profile(ProfileAction::Save))).id;
    let effects = app.apply(fail(
        id,
        CoreError::Invalid {
            message: "Invalid Form Body".to_owned(),
            fields: vec![ApiFieldError {
                path: "avatar".to_owned(),
                code: Some("ANIMATED_AVATARS_REQUIRE_PREMIUM".to_owned()),
                message: "Animated avatars require Premium.".to_owned(),
            }],
        },
    ));
    assert!(member_saves(&effects).is_empty(), "no retry");
    assert_eq!(
        community(&app).errors.avatar.as_deref(),
        Some("Animated avatars require Premium.")
    );
    assert_eq!(cform(&app).draft.avatar, picked);
    assert_eq!(cform(&app).server, usual_draft());

    // 403: in the bar. "Reset" puts the server's avatar back.
    let id = only_member_save(&app.apply(profile(ProfileAction::Save))).id;
    let refusal = CoreError::Http {
        status: 403,
        code: Some("PROFILE_EMAIL_VERIFICATION_REQUIRED".to_owned()),
        message: "Email verification is required for this action.".to_owned(),
    };
    let text = profile_edit::refusal_text(&refusal);
    let effects = app.apply(fail(id, refusal));
    assert!(member_saves(&effects).is_empty(), "no retry");
    assert_eq!(cform(&app).error.as_deref(), Some(text.as_str()));
    assert_eq!(cform(&app).draft.avatar, picked);
    app.apply(profile(ProfileAction::Reset));
    assert_eq!(cform(&app).draft, usual_draft());
}

#[test]
fn an_unverified_account_may_only_remove_its_community_avatar() {
    let mut app = loaded();
    app.session.interaction_tier_enforced = true;
    let update = user_update(&app, |user| {
        user.account_tier = Some(fluxer_proto::ACCOUNT_TIER_UNVERIFIED.to_owned());
    });
    app.apply(update);
    cedit(&mut app, CommunityField::Avatar(png(5)));
    assert_eq!(cform(&app).draft, usual_draft());
    cedit(&mut app, CommunityField::AvatarMode(AssetMode::Inherit));
    let save = only_member_save(&app.apply(profile(ProfileAction::Save)));
    assert_eq!(save.patch.avatar, Some(None));
    assert!(save.avatar.is_none());
    let answer = member(&app, &json!({ "nick": "Nick" }));
    app.apply(saved_event(GUILD, answer));
    assert_eq!(cform(&app).draft.avatar, AssetChoice::Inherit);
    assert_eq!(app.admin.toast.as_deref(), Some(COMMUNITY_PROFILE_UPDATED));
}

#[test]
fn the_global_edits_wait_in_a_community_scope() {
    let mut app = loaded();
    let global = app.profile_edit.form.clone();
    edit(&mut app, ProfileField::Bio("Global".to_owned()));
    assert_eq!(app.profile_edit.form, global);
}

#[test]
fn the_nickname_modal_ignores_a_profile_save() {
    let mut app = loaded();
    let me = me_id(&app);
    cedit(&mut app, CommunityField::Pronouns("he/him".to_owned()));
    app.apply(profile(ProfileAction::Save));
    app.apply(user(UserAction::Admin(AdminAction::Member(
        MemberAction::OpenNickname {
            guild_id: GUILD,
            user_id: me,
        },
    ))));
    app.apply(user(UserAction::Admin(AdminAction::Member(
        MemberAction::SetNickname("From the modal".to_owned()),
    ))));
    let moderation = app.admin.moderation.clone();
    let member_moderation = format!("{:?}", app.admin.member_moderation);
    let answer = member(&app, &json!({ "nick": "Nick", "avatar": "aaaa1111" }));
    app.apply(saved_event(GUILD, answer));
    assert_eq!(app.admin.moderation, moderation);
    assert_eq!(
        format!("{:?}", app.admin.member_moderation),
        member_moderation
    );
}

#[test]
fn the_global_form_ignores_a_community_save() {
    let mut app = loaded();
    cedit(&mut app, CommunityField::Bio("New".to_owned()));
    app.apply(profile(ProfileAction::Save));
    let global = app.profile_edit.form.clone();
    let global_write = app.profile_edit.write;
    let answer = member(&app, &json!({ "nick": "Nick", "avatar": "aaaa1111" }));
    app.apply(saved_event(GUILD, answer));
    assert_eq!(app.profile_edit.form, global);
    assert_eq!(app.profile_edit.write, global_write);
    // A save answer for a community without a save out changes nothing.
    let before = app.profile_edit.clone();
    let answer = member(&app, &json!({ "nick": "Other" }));
    app.apply(saved_event(GUILD, answer));
    assert_eq!(app.profile_edit, before);
}

/// One step of the property test.
#[derive(Clone, Debug)]
enum Step {
    Select(Option<bool>),
    Open(bool),
    Nick(String),
    Pronouns(String),
    GlobalBio(String),
    AvatarMode(AssetMode),
    Save,
    Reset,
    LeaveTab,
    OpenTab,
    Answer(bool),
    SaveAnswered,
    SaveFailed,
    MemberUpdate(String),
}

fn step() -> impl Strategy<Value = Step> {
    let text = "[ a-c]{0,3}";
    prop_oneof![
        prop::option::of(any::<bool>()).prop_map(Step::Select),
        any::<bool>().prop_map(Step::Open),
        text.prop_map(Step::Nick),
        text.prop_map(Step::Pronouns),
        text.prop_map(Step::GlobalBio),
        prop_oneof![Just(AssetMode::Inherit), Just(AssetMode::Unset)].prop_map(Step::AvatarMode),
        Just(Step::Save),
        Just(Step::Reset),
        Just(Step::LeaveTab),
        Just(Step::OpenTab),
        any::<bool>().prop_map(Step::Answer),
        Just(Step::SaveAnswered),
        Just(Step::SaveFailed),
        text.prop_map(Step::MemberUpdate),
    ]
}

fn guild_of(other: bool) -> Snowflake {
    if other { OTHER } else { GUILD }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Review Focus 2: every `UpdateOwnMemberProfile` names the scope's community at the time,
    /// and no `UpdateProfile` goes while the scope is a community.
    #[test]
    fn no_sequence_writes_the_other_profile(steps in prop::collection::vec(step(), 1..30)) {
        let mut app = on_tab();
        let me = me_id(&app);
        // The writes out: (id, community or `None` for the global profile).
        let mut writes: Vec<(EffectId, Option<Snowflake>)> = Vec::new();
        for step in steps {
            let event = match &step {
                Step::Select(None) => profile(ProfileAction::SelectScope(ProfileScope::Global)),
                Step::Select(Some(other)) => profile(ProfileAction::SelectScope(
                    ProfileScope::Community(guild_of(*other)),
                )),
                Step::Open(other) => user(UserAction::OpenCommunityProfile(guild_of(*other))),
                Step::Nick(text) => profile(ProfileAction::Community(CommunityField::Nick(
                    text.clone(),
                ))),
                Step::Pronouns(text) => profile(ProfileAction::Community(
                    CommunityField::Pronouns(text.clone()),
                )),
                Step::GlobalBio(text) => profile(ProfileAction::Edit(ProfileField::Bio(
                    text.clone(),
                ))),
                Step::AvatarMode(mode) => profile(ProfileAction::Community(
                    CommunityField::AvatarMode(*mode),
                )),
                Step::Save => profile(ProfileAction::Save),
                Step::Reset => profile(ProfileAction::Reset),
                Step::LeaveTab => user(UserAction::OpenSettings(Some(SettingsTab::VoiceVideo))),
                Step::OpenTab => user(UserAction::OpenSettings(Some(SettingsTab::MyProfile))),
                Step::Answer(other) => answer_for(
                    me,
                    guild_of(*other),
                    Some(&usual_member()),
                    &usual_member_profile(),
                ),
                Step::SaveAnswered | Step::SaveFailed => {
                    let Some((id, guild)) = writes.pop() else { continue };
                    match (&step, guild) {
                        (Step::SaveFailed, _) => fail(id, http_error()),
                        (_, Some(guild)) => saved_event(guild, member(&app, &usual_member())),
                        (_, None) => support::answer(&app, |_| {}),
                    }
                }
                Step::MemberUpdate(nick) => member_update(
                    GUILD,
                    member(&app, &json!({ "nick": nick, "avatar": "aaaa1111" })),
                ),
            };
            let effects = app.apply(event);
            let scope = app.profile_edit.scope;
            for effect in &effects {
                let Effect::Api { id, req } = effect else { continue };
                match req {
                    ApiRequest::UpdateOwnMemberProfile { guild_id, .. } => {
                        prop_assert_eq!(scope, ProfileScope::Community(*guild_id), "{:?}", step);
                        writes.push((*id, Some(*guild_id)));
                    }
                    ApiRequest::UpdateProfile { .. } => {
                        prop_assert_eq!(scope, ProfileScope::Global, "{:?}", step);
                        writes.push((*id, None));
                    }
                    _ => {}
                }
            }
        }
    }
}
