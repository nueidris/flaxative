//! Community profiles plan Task 7 (#1092; spec §5.7, §5.8, §5.11, §9.2): what Settings →
//! Profile draws in a community scope. The "Profile type" row in the rail's order and when
//! it is disabled, the community page per load state, its placeholders and gates, the bar
//! and the preview card of the scope.
//!
//! The reducer (Task 6) fills `ProfileEdit::{scope, community}`; these tests set that state
//! directly, as the selectors only read it.

use std::path::PathBuf;

use flaxative_core::admin::form::{Form, ImageValue};
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::media_urls::{
    self, AVATAR_SIZE_DEFAULT, Avatar, PROFILE_BANNER_SIZE_POPOUT, default_avatar_index,
};
use flaxative_core::profile_edit::ProfileDraft;
use flaxative_core::profile_edit::community::{
    AssetChoice, AssetMode, CommunityDraft, CommunityEdit, CommunityFieldErrors, CommunityLoad,
    ProfileScope,
};
use flaxative_core::selectors::profile_edit::{
    self as selectors, COMMUNITY_LOAD_FAILED, CONFIRM_EMAIL_FOR_COMMUNITY_AVATAR,
    CONFIRM_EMAIL_TO_EDIT_COMMUNITY, CommunityPage, EDITING_COMMUNITY_PROFILE, GLOBAL_PROFILE,
    NOT_ENABLED_NOTICE, PROFILE_TYPE,
};
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, EffectId, UserAction};
use fluxer_proto::limits::LimitConfig;
use fluxer_proto::{GatewayEvent, GuildReadyData, LoginResponse, ReadyPayload, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");

/// "Forked", the `READY` guild the user owns (every permission).
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "Second Guild" (`guild_create.json`), Ada's, where `@everyone` may not change its
/// nickname.
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// The signed-in user of the fixtures, "charlie".
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);

const GLOBAL_BANNER: &str = "0a1b2c3d4e5f6071";
const MEMBER_AVATAR: &str = "1f2e3d4c5b6a7980";
const MEMBER_BANNER: &str = "8796a5b4c3d2e1f0";

/// A logged-in store with "Forked" and "Second Guild", the rail listing "Second Guild"
/// first, and a global profile with a bio, pronouns and a banner.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut d = frame["d"].clone();
    d["user"]["bio"] = json!("Global bio");
    d["user"]["pronouns"] = json!("he/him");
    d["user"]["banner"] = json!(GLOBAL_BANNER);
    d["user_settings"]["guild_positions"] = json!([SECOND.0.to_string(), FORKED.0.to_string()]);
    let ready: ReadyPayload = serde_json::from_value(d).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let frame: Value = serde_json::from_str(GUILD_CREATE).expect("guild_create fixture");
    let guild: GuildReadyData = serde_json::from_value(frame["d"].clone()).expect("guild");
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        guild,
    ))));
    app
}

/// Per-community profiles on (`feature_per_guild_profiles` at 1), or off.
fn per_guild(app: &mut App, on: bool) {
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": { "feature_per_guild_profiles": u8::from(on) } }
    ]}))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
}

/// The community scope on `guild`, its profile in the state `load`, its form over `server`.
fn scope(app: &mut App, guild: Snowflake, load: CommunityLoad, server: Option<CommunityDraft>) {
    app.profile_edit.scope = ProfileScope::Community(guild);
    app.profile_edit.community = Some(CommunityEdit {
        guild_id: guild,
        load,
        form: server.map(Form::new),
        write: None,
        echo_due: false,
        errors: CommunityFieldErrors::default(),
        notice: None,
    });
}

fn draft_mut(app: &mut App) -> &mut CommunityDraft {
    &mut app
        .profile_edit
        .community
        .as_mut()
        .and_then(|edit| edit.form.as_mut())
        .expect("a community form")
        .draft
}

fn ready_form(app: &App) -> selectors::CommunityForm {
    match selectors::community(app) {
        Some(CommunityPage::Ready(form)) => *form,
        other => panic!("not a ready page: {other:?}"),
    }
}

fn picked() -> FileRef {
    FileRef {
        id: 9,
        source: FileSource::Path(PathBuf::from("picked.png")),
        name: "picked.png".to_owned(),
        size: 2048,
        content_type: "image/png".to_owned(),
    }
}

fn endpoints(app: &App) -> fluxer_proto::Endpoints {
    match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => endpoints.clone(),
        _ => panic!("logged out"),
    }
}

#[test]
fn the_strings_are_the_originals() {
    assert_eq!(PROFILE_TYPE, "Profile type");
    assert_eq!(GLOBAL_PROFILE, "Global profile");
    assert_eq!(
        EDITING_COMMUNITY_PROFILE,
        "You are editing your per-community profile. This profile will only be visible in \
         this community and will override your global profile."
    );
    assert_eq!(
        NOT_ENABLED_NOTICE,
        "Customizing your banner, accent color, and bio for individual communities is not \
         enabled on this instance. You can still set a community nickname, pronouns, and a \
         static avatar."
    );
    assert_eq!(
        CONFIRM_EMAIL_FOR_COMMUNITY_AVATAR,
        "Confirm your email to use a custom avatar in this community."
    );
    assert_eq!(
        CONFIRM_EMAIL_TO_EDIT_COMMUNITY,
        "Confirm your email before editing this community profile. You can still preview it \
         here."
    );
    assert_eq!(
        COMMUNITY_LOAD_FAILED,
        "Your community profile couldn't be loaded."
    );
}

#[test]
fn scope_row_lists_the_rail_order_and_disables() {
    let mut app = app();
    let row = selectors::scope_row(&app);
    assert_eq!(row.selected, ProfileScope::Global);
    // The rail's order (`guild_positions`), not the ids' order.
    let ids: Vec<Snowflake> = row.communities.iter().map(|c| c.guild_id).collect();
    assert_eq!(ids, [SECOND, FORKED]);
    assert_eq!(
        selectors::scope_row(&app)
            .communities
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["Second Guild", "Forked"]
    );
    // Both fixtures have an icon.
    assert!(row.communities.iter().all(|c| c.icon.is_some()));
    assert!(!row.disabled);

    // A dirty global form.
    let me = app.session.user().expect("signed in").clone();
    let mut global = Form::new(ProfileDraft::from_user(&me));
    global.draft.bio = "changed".to_owned();
    app.profile_edit.form = Some(global.clone());
    assert!(selectors::scope_row(&app).disabled);
    // White space alone is no change.
    global.draft.bio = format!("  {}  ", global.server.bio);
    app.profile_edit.form = Some(global);
    assert!(!selectors::scope_row(&app).disabled);
    // A global save out.
    app.profile_edit.write = Some(EffectId(5));
    assert!(selectors::scope_row(&app).disabled);
    app.profile_edit.write = None;

    // A dirty community form.
    scope(
        &mut app,
        FORKED,
        CommunityLoad::Ready,
        Some(CommunityDraft::default()),
    );
    let row = selectors::scope_row(&app);
    assert_eq!(row.selected, ProfileScope::Community(FORKED));
    assert!(!row.disabled);
    draft_mut(&mut app).nick = "Chaz".to_owned();
    assert!(selectors::scope_row(&app).disabled);
    draft_mut(&mut app).nick = "  ".to_owned();
    assert!(!selectors::scope_row(&app).disabled);
    // A community save out.
    app.profile_edit
        .community
        .as_mut()
        .expect("community")
        .write = Some(EffectId(6));
    assert!(selectors::scope_row(&app).disabled);
}

#[test]
fn community_page_per_load_state() {
    let mut app = app();
    per_guild(&mut app, true);
    // The global scope has no community page.
    assert!(selectors::community(&app).is_none());

    scope(&mut app, FORKED, CommunityLoad::Loading(EffectId(1)), None);
    assert!(matches!(
        selectors::community(&app),
        Some(CommunityPage::Loading)
    ));
    scope(&mut app, FORKED, CommunityLoad::Failed, None);
    assert!(matches!(
        selectors::community(&app),
        Some(CommunityPage::Failed)
    ));

    let server = CommunityDraft {
        nick: "Chaz".to_owned(),
        pronouns: "they/them".to_owned(),
        bio: "Community bio é".to_owned(),
        accent_color: Some(0x0012_3456),
        avatar: AssetChoice::Custom(ImageValue::Server(Some(MEMBER_AVATAR.to_owned()))),
        banner: AssetChoice::Unset,
    };
    scope(&mut app, FORKED, CommunityLoad::Ready, Some(server));
    let form = ready_form(&app);
    assert_eq!(form.guild_name, "Forked");
    assert_eq!(form.nick, "Chaz");
    assert!(form.can_change_nick, "the owner may change their nickname");
    assert_eq!(form.pronouns, "they/them");
    assert_eq!(form.bio, "Community bio é");
    assert_eq!(form.bio_length, "Community bio é".encode_utf16().count());
    assert_eq!(form.bio_max, form.rights.bio_max());
    assert!(form.bio_max <= 320);
    assert_eq!(form.accent_color, Some(0x0012_3456));
    assert_eq!(form.avatar, AssetMode::Custom);
    assert!(form.has_avatar);
    assert_eq!(form.banner, AssetMode::Unset);
    assert!(!form.has_banner);
    assert!(form.rights.per_guild);
    assert_eq!(form.locked, None);
    assert_eq!(form.notice, None);

    // The draft is shown, not the server's value; a picked picture counts as one.
    draft_mut(&mut app).banner = AssetChoice::Custom(ImageValue::Picked(picked()));
    draft_mut(&mut app).avatar = AssetChoice::Inherit;
    let form = ready_form(&app);
    assert_eq!(form.banner, AssetMode::Custom);
    assert!(form.has_banner);
    assert_eq!(form.avatar, AssetMode::Inherit);
    assert!(!form.has_avatar);

    // The errors and the notice of the community edit.
    app.profile_edit
        .community
        .as_mut()
        .expect("community")
        .errors
        .bio = Some("Too long".to_owned());
    assert_eq!(ready_form(&app).errors.bio.as_deref(), Some("Too long"));

    // A ready load without a form, or a community state for another guild, is still loading.
    scope(&mut app, FORKED, CommunityLoad::Ready, None);
    assert!(matches!(
        selectors::community(&app),
        Some(CommunityPage::Loading)
    ));
    app.profile_edit.scope = ProfileScope::Community(SECOND);
    assert!(matches!(
        selectors::community(&app),
        Some(CommunityPage::Loading)
    ));
}

#[test]
fn rights_follow_the_permissions_and_the_limits() {
    let mut app = app();
    per_guild(&mut app, false);
    let rights = selectors::rights(&app, FORKED);
    assert!(!rights.per_guild);
    assert!(rights.nickname, "the owner has CHANGE_NICKNAME");
    // Ada's community: `@everyone` lacks CHANGE_NICKNAME.
    assert!(!selectors::rights(&app, SECOND).nickname);
    per_guild(&mut app, true);
    assert!(selectors::rights(&app, FORKED).per_guild);
    assert_eq!(
        selectors::rights(&app, FORKED).limits,
        flaxative_core::profile_edit::limits(&app.session)
    );

    scope(
        &mut app,
        SECOND,
        CommunityLoad::Ready,
        Some(CommunityDraft::default()),
    );
    let form = ready_form(&app);
    assert!(!form.can_change_nick);
    assert_eq!(form.rights, selectors::rights(&app, SECOND));
}

#[test]
fn a_static_avatar_needs_a_confirmed_email_not_the_community_profiles() {
    let mut app = app();
    for granted in [false, true] {
        per_guild(&mut app, granted);
        for (tier, allowed) in [
            (None, true),
            (Some("verified"), true),
            (Some("unverified"), false),
        ] {
            let mut me = app.session.user().expect("signed in").clone();
            me.account_tier = tier.map(str::to_owned);
            app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
            let rights = selectors::rights(&app, FORKED);
            assert_eq!(rights.custom_avatar(), allowed, "{tier:?}, {granted}");
            assert_eq!(rights.per_guild, granted, "the banner, bio and colour");
        }
    }
}

#[test]
fn nick_placeholder_is_the_display_name() {
    let mut app = app();
    scope(
        &mut app,
        FORKED,
        CommunityLoad::Ready,
        Some(CommunityDraft::default()),
    );
    assert_eq!(ready_form(&app).nick_placeholder, "Charlie");
    // Without a display name, the username.
    let mut me = app.session.user().expect("signed in").clone();
    me.global_name = None;
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
    scope(
        &mut app,
        FORKED,
        CommunityLoad::Ready,
        Some(CommunityDraft::default()),
    );
    assert_eq!(ready_form(&app).nick_placeholder, "charlie");
}

#[test]
fn bio_placeholder_is_the_global_bio() {
    let mut app = app();
    scope(
        &mut app,
        FORKED,
        CommunityLoad::Ready,
        Some(CommunityDraft::default()),
    );
    assert_eq!(
        ready_form(&app).bio_placeholder.as_deref(),
        Some("Global bio")
    );
    // No global bio (or only white space): the global form's placeholder, the UI's.
    let mut me = app.session.user().expect("signed in").clone();
    me.bio = Some("   ".to_owned());
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
    scope(
        &mut app,
        FORKED,
        CommunityLoad::Ready,
        Some(CommunityDraft::default()),
    );
    assert_eq!(ready_form(&app).bio_placeholder, None);
}

#[test]
fn locked_uses_the_community_wording() {
    let mut app = app();
    let set = |app: &mut App, tier: Option<&str>, limited: Option<bool>| {
        let mut me = app.session.user().expect("signed in").clone();
        me.account_tier = tier.map(str::to_owned);
        me.account_limited = limited;
        app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
        scope(
            app,
            FORKED,
            CommunityLoad::Ready,
            Some(CommunityDraft::default()),
        );
        ready_form(app).locked
    };
    assert_eq!(set(&mut app, None, None), None);
    // The unconfirmed email: the community wording (`MyProfileTab.tsx:105-108`).
    assert_eq!(
        set(&mut app, Some("unverified"), None),
        Some(CONFIRM_EMAIL_TO_EDIT_COMMUNITY)
    );
    // The others: the global page's texts.
    assert_eq!(
        set(&mut app, Some("verified"), Some(true)),
        Some(selectors::ACCOUNT_LIMITED)
    );
    let (global_lock, _) = {
        let mut me = app.session.user().expect("signed in").clone();
        me.account_tier = Some("unclaimed".to_owned());
        me.account_limited = None;
        app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me.clone()))));
        selectors::gates(&app, &me)
    };
    assert!(global_lock.is_some());
    scope(
        &mut app,
        FORKED,
        CommunityLoad::Ready,
        Some(CommunityDraft::default()),
    );
    assert_eq!(ready_form(&app).locked, global_lock);
}

#[test]
fn bar_follows_the_scope() {
    let mut app = app();
    let me = app.session.user().expect("signed in").clone();
    // A dirty global form shows its bar in the global scope.
    let mut global = Form::new(ProfileDraft::from_user(&me));
    global.draft.pronouns = "she/her".to_owned();
    global.error = Some("global error".to_owned());
    app.profile_edit.form = Some(global);
    app.profile_edit.flash = 3;
    let bar = selectors::bar(&app).expect("the global bar");
    assert_eq!(bar.error.as_deref(), Some("global error"));
    assert_eq!(bar.flash, 3);

    // In a community scope, the community form's: none while it is clean or loading.
    scope(&mut app, FORKED, CommunityLoad::Loading(EffectId(1)), None);
    assert_eq!(selectors::bar(&app), None);
    scope(
        &mut app,
        FORKED,
        CommunityLoad::Ready,
        Some(CommunityDraft::default()),
    );
    assert_eq!(selectors::bar(&app), None);
    draft_mut(&mut app).pronouns = "they/them".to_owned();
    {
        let form = app
            .profile_edit
            .community
            .as_mut()
            .and_then(|edit| edit.form.as_mut())
            .expect("form");
        form.saving = true;
        form.error = Some("community error".to_owned());
    }
    let bar = selectors::bar(&app).expect("the community bar");
    assert!(bar.saving);
    assert_eq!(bar.error.as_deref(), Some("community error"));
    assert_eq!(bar.flash, 3);

    // Back in the global scope, the global form's again.
    app.profile_edit.scope = ProfileScope::Global;
    let bar = selectors::bar(&app).expect("the global bar");
    assert!(!bar.saving);
    assert_eq!(bar.error.as_deref(), Some("global error"));
}

#[test]
fn preview_fallbacks() {
    let mut app = app();
    per_guild(&mut app, true);
    let me = app.session.user().expect("signed in").clone();
    let partial = me.partial();
    let endpoints = endpoints(&app);
    let global_avatar = media_urls::user_avatar(&endpoints, &partial, AVATAR_SIZE_DEFAULT);
    let member_avatar = media_urls::member_avatar(
        &endpoints,
        FORKED,
        &partial,
        Some(MEMBER_AVATAR),
        AVATAR_SIZE_DEFAULT,
    );
    let global_banner = media_urls::user_banner(
        &endpoints,
        ME,
        Some(GLOBAL_BANNER),
        PROFILE_BANNER_SIZE_POPOUT,
    );
    let member_banner = media_urls::member_banner(
        &endpoints,
        FORKED,
        ME,
        Some(MEMBER_BANNER),
        PROFILE_BANNER_SIZE_POPOUT,
    );
    assert!(global_banner.is_some() && member_banner.is_some());
    assert_ne!(global_avatar, member_avatar);

    // Everything inherited, the texts empty.
    scope(
        &mut app,
        FORKED,
        CommunityLoad::Ready,
        Some(CommunityDraft {
            accent_color: Some(0x0011_2233),
            ..CommunityDraft::default()
        }),
    );
    let card = selectors::preview(&app);
    assert_eq!(card.guild_id, Some(FORKED));
    assert_eq!(card.display_name, "Charlie");
    assert_eq!(card.pronouns.as_deref(), Some("he/him"));
    assert_eq!(card.bio.as_deref(), Some("Global bio"));
    assert_eq!(card.avatar, global_avatar);
    assert_eq!(card.banner, global_banner);
    assert_eq!(card.accent, 0x0011_2233);

    // The community's own texts, nickname and colour.
    {
        let draft = draft_mut(&mut app);
        draft.nick = "  Chaz ".to_owned();
        draft.pronouns = "they/them".to_owned();
        draft.bio = "Community bio".to_owned();
        draft.accent_color = Some(0x00ab_cdef);
    }
    let card = selectors::preview(&app);
    assert_eq!(card.display_name, "Chaz");
    assert_eq!(card.pronouns.as_deref(), Some("they/them"));
    assert_eq!(card.bio.as_deref(), Some("Community bio"));
    assert_eq!(card.accent, 0x00ab_cdef);

    // "Don't show": the default avatar, no banner.
    {
        let draft = draft_mut(&mut app);
        draft.avatar = AssetChoice::Unset;
        draft.banner = AssetChoice::Unset;
    }
    let card = selectors::preview(&app);
    assert_eq!(card.avatar, Avatar::Default(default_avatar_index(ME)));
    assert_eq!(card.banner, None);

    // The community's own pictures on the server.
    let server_custom = CommunityDraft {
        avatar: AssetChoice::Custom(ImageValue::Server(Some(MEMBER_AVATAR.to_owned()))),
        banner: AssetChoice::Custom(ImageValue::Server(Some(MEMBER_BANNER.to_owned()))),
        ..CommunityDraft::default()
    };
    scope(&mut app, FORKED, CommunityLoad::Ready, Some(server_custom));
    let card = selectors::preview(&app);
    assert_eq!(card.avatar, member_avatar);
    assert_eq!(card.banner, member_banner);

    // A picked picture leaves the server's for the UI to draw over.
    {
        let draft = draft_mut(&mut app);
        draft.avatar = AssetChoice::Custom(ImageValue::Picked(picked()));
        draft.banner = AssetChoice::Custom(ImageValue::Picked(picked()));
    }
    let card = selectors::preview(&app);
    assert_eq!(card.avatar, member_avatar);
    assert_eq!(card.banner, member_banner);
    // Over an inherited server value, the global ones.
    scope(
        &mut app,
        FORKED,
        CommunityLoad::Ready,
        Some(CommunityDraft::default()),
    );
    {
        let draft = draft_mut(&mut app);
        draft.avatar = AssetChoice::Custom(ImageValue::Picked(picked()));
        draft.banner = AssetChoice::Custom(ImageValue::Picked(picked()));
    }
    let card = selectors::preview(&app);
    assert_eq!(card.avatar, global_avatar);
    assert_eq!(card.banner, global_banner);

    // The global scope keeps the global preview.
    app.profile_edit.scope = ProfileScope::Global;
    assert_eq!(selectors::preview(&app).guild_id, None);
}
