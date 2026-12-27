//! The profile popout: opening and closing it, the fetch and its cache, the view model
//! (overrides, accent colour, dates, roles, actions) and "Message".

use flaxative_core::selectors::profile::{
    self, DEFAULT_ACCENT_COLOR, LIMITED_NOTICE, LOAD_FAILED_WARNING, MemberSince, ProfileAction,
    ProfileLoad,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, Avatar, CoreConfig, CoreError, CoreEvent, Effect, ProfileAnchor,
    ProfileEntry, ProfileKey, SettingsTab, UserAction,
};
use fluxer_proto::{Channel, GatewayEvent, Snowflake, UserProfileResponse};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const DM_WITH_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
const ANCHOR: ProfileAnchor = ProfileAnchor {
    x: 900.0,
    y: 120.0,
    width: 248.0,
    height: 40.0,
};

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    app
}

fn open(app: &mut App, user_id: Snowflake, guild_id: Option<Snowflake>) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::OpenProfile {
        user_id,
        guild_id,
        anchor: ANCHOR,
    }))
}

fn fetches(effects: &[Effect]) -> Vec<(flaxative_core::EffectId, Snowflake, Option<Snowflake>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchCachedProfile { user_id, guild_id },
            } => Some((*id, *user_id, *guild_id)),
            _ => None,
        })
        .collect()
}

fn fixture_profile() -> UserProfileResponse {
    serde_json::from_str(PROFILE).expect("user_profile.json")
}

fn answer(
    app: &mut App,
    user_id: Snowflake,
    guild_id: Option<Snowflake>,
    profile: UserProfileResponse,
) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id,
        guild_id,
        profile: Box::new(profile),
    }))
}

fn cached_answer(
    app: &mut App,
    id: flaxative_core::EffectId,
    user_id: Snowflake,
    guild_id: Option<Snowflake>,
    profile: UserProfileResponse,
) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::CachedProfile {
        id,
        user_id,
        guild_id,
        profile: Box::new(profile),
    }))
}

fn named_profile(name: &str) -> UserProfileResponse {
    let mut profile = fixture_profile();
    profile.user.global_name = Some(name.to_owned());
    if let Some(member) = &mut profile.guild_member {
        member.nick = Some(name.to_owned());
    }
    profile
}

#[test]
fn retired_cache_reply_cannot_hydrate_any_store_or_replace_a_fresh_request() {
    let mut app = app();
    let key = ProfileKey {
        user_id: ADA,
        guild_id: Some(GUILD),
    };
    let old = fetches(&open(&mut app, ADA, Some(GUILD)))[0].0;
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate {
        guild_id: GUILD,
        member: member(ADA, "updated"),
    }));
    let fresh = fetches(&effects);
    assert_eq!(fresh.len(), 1);
    let fresh = fresh[0].0;
    assert_ne!(old, fresh);

    // Force a gap so a stale reply would be able to hydrate a member if allowed
    // past the central gate (the real hydrator only fills missing records).
    app.guilds.by_id.get_mut(&GUILD).unwrap().members.remove(&ADA);
    let before = app.users.get(ADA).cloned();
    assert!(cached_answer(&mut app, old, ADA, Some(GUILD), named_profile("old")).is_empty());
    assert!(cached_answer(&mut app, fresh, ADA, None, named_profile("wrong context")).is_empty());
    assert_eq!(app.users.get(ADA), before.as_ref());
    assert!(!app.guilds.by_id[&GUILD].members.contains_key(&ADA));
    assert!(app.profiles.is_fetching(key));
    assert!(matches!(app.profiles.entry(key), Some(ProfileEntry::Loading)));

    let effects = cached_answer(&mut app, fresh, ADA, Some(GUILD), named_profile("fresh"));
    assert!(!app.profiles.is_fetching(key));
    assert!(matches!(app.profiles.entry(key), Some(ProfileEntry::Loaded(profile))
        if profile.user.global_name.as_deref() == Some("fresh")));
    assert_eq!(app.users.get(ADA).unwrap().global_name.as_deref(), Some("fresh"));
    assert_eq!(app.guilds.by_id[&GUILD].members[&ADA].nick.as_deref(), Some("fresh"));
    let expiry = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == std::time::Duration::from_secs(60) => {
                Some(*id)
            }
            _ => None,
        })
        .expect("current profile expiry");

    // An old duplicate must not overwrite the new data nor renew its expiry.
    assert!(cached_answer(&mut app, old, ADA, Some(GUILD), named_profile("old")).is_empty());
    assert_eq!(app.users.get(ADA).unwrap().global_name.as_deref(), Some("fresh"));

    // A shown, loaded profile survives an invalidation while its replacement loads;
    // the previous expiry timer must not remove it.
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate {
        guild_id: GUILD,
        member: member(ADA, "changed again"),
    }));
    let next = fetches(&effects);
    assert_eq!(next.len(), 1);
    assert_ne!(next[0].0, fresh);
    app.apply(CoreEvent::Timer(expiry));
    assert!(matches!(app.profiles.entry(key), Some(ProfileEntry::Loaded(profile))
        if profile.user.global_name.as_deref() == Some("fresh")));
    assert!(app.profiles.is_fetching(key));
}

#[test]
fn hidden_cache_requests_retire_on_member_or_guild_invalidation() {
    let key = ProfileKey {
        user_id: ADA,
        guild_id: Some(GUILD),
    };
    for event in [
        GatewayEvent::GuildMemberUpdate {
            guild_id: GUILD,
            member: member(ADA, "new"),
        },
        GatewayEvent::GuildDelete {
            id: GUILD,
            unavailable: false,
        },
    ] {
        let mut app = app();
        let effects = app.apply(CoreEvent::User(UserAction::FetchProfile {
            user_id: ADA,
            guild_id: Some(GUILD),
        }));
        let id = fetches(&effects)[0].0;
        let effects = app.apply(CoreEvent::Gateway(event));
        assert!(fetches(&effects).is_empty(), "no visible profile to refresh");
        assert!(!app.profiles.is_fetching(key));
        assert!(app.profiles.entry(key).is_none());
        let before = app.users.get(ADA).cloned();
        assert!(cached_answer(&mut app, id, ADA, Some(GUILD), named_profile("old")).is_empty());
        assert_eq!(app.users.get(ADA), before.as_ref());
        assert!(app.profiles.entry(key).is_none());
    }
}

#[test]
fn own_user_update_retires_hidden_cache_request() {
    let mut app = app();
    let key = ProfileKey {
        user_id: CHARLIE,
        guild_id: None,
    };
    let effects = app.apply(CoreEvent::User(UserAction::FetchProfile {
        user_id: CHARLIE,
        guild_id: None,
    }));
    let old = fetches(&effects)[0].0;
    let user = app.session.user().cloned().expect("logged in");
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(user))));
    assert!(fetches(&effects).is_empty());
    assert!(!app.profiles.is_fetching(key));
    assert!(app.profiles.entry(key).is_none());
    let before = app.users.get(CHARLIE).cloned();
    let mut stale = named_profile("stale own user");
    stale.user.id = CHARLIE;
    stale.guild_member = None;
    stale.guild_member_profile = None;
    assert!(cached_answer(&mut app, old, CHARLIE, None, stale).is_empty());
    assert_eq!(app.users.get(CHARLIE), before.as_ref());
}

#[test]
fn ready_reopen_and_logout_reject_retired_cache_replies() {
    let mut app = app();
    let key = ProfileKey {
        user_id: ADA,
        guild_id: Some(GUILD),
    };
    let old = fetches(&open(&mut app, ADA, Some(GUILD)))[0].0;
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    assert!(!app.profiles.is_fetching(key));
    let before = app.users.get(ADA).cloned();
    assert!(cached_answer(&mut app, old, ADA, Some(GUILD), named_profile("old")).is_empty());
    assert_eq!(app.users.get(ADA), before.as_ref());

    app.apply(CoreEvent::User(UserAction::CloseProfile));
    let fresh = fetches(&open(&mut app, ADA, Some(GUILD)))[0].0;
    assert_ne!(old, fresh);
    app.apply(CoreEvent::User(UserAction::Logout));
    let after_logout = app.users.get(ADA).cloned();
    assert!(cached_answer(&mut app, fresh, ADA, Some(GUILD), named_profile("old")).is_empty());
    assert_eq!(app.users.get(ADA), after_logout.as_ref());
    assert!(app.profiles.entry(key).is_none());
}

#[test]
fn direct_profile_result_preserves_existing_hydration_without_a_cache_ticket() {
    let mut app = app();
    let key = ProfileKey {
        user_id: ADA,
        guild_id: Some(GUILD),
    };
    app.guilds.by_id.get_mut(&GUILD).unwrap().members.remove(&ADA);
    // Moderation and community editing still return the original uncorrelated result.
    answer(&mut app, ADA, Some(GUILD), named_profile("direct"));
    assert_eq!(app.users.get(ADA).unwrap().global_name.as_deref(), Some("direct"));
    assert_eq!(app.guilds.by_id[&GUILD].members[&ADA].nick.as_deref(), Some("direct"));
    assert!(matches!(app.profiles.entry(key), Some(ProfileEntry::Loaded(_))));
}

#[test]
fn opening_fetches_once_and_marks_the_profile_loading() {
    let mut app = app();
    let effects = open(&mut app, ADA, Some(GUILD));
    assert_eq!(fetches(&effects).len(), 1);
    assert_eq!(fetches(&effects)[0].1, ADA);
    assert_eq!(fetches(&effects)[0].2, Some(GUILD));
    let popout = profile::popout(&app).expect("open");
    assert_eq!(popout.load, ProfileLoad::Loading);
    assert_eq!(popout.anchor, ANCHOR);

    // Clicking the same user again closes it; opening it again does not ask twice.
    assert!(fetches(&open(&mut app, ADA, Some(GUILD))).is_empty());
    assert!(profile::popout(&app).is_none());
    assert!(fetches(&open(&mut app, ADA, Some(GUILD))).is_empty());
    assert!(profile::popout(&app).is_some());
}

#[test]
fn the_answer_is_cached_for_a_minute_per_user_and_guild() {
    let mut app = app();
    open(&mut app, ADA, Some(GUILD));
    let effects = answer(&mut app, ADA, Some(GUILD), fixture_profile());
    let timer = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .expect("an expiry timer");
    assert_eq!(timer.1, std::time::Duration::from_secs(60));
    assert_eq!(
        profile::popout(&app).expect("open").load,
        ProfileLoad::Loaded
    );

    app.apply(CoreEvent::User(UserAction::CloseProfile));
    assert!(
        fetches(&open(&mut app, ADA, Some(GUILD))).is_empty(),
        "cached"
    );
    // Another guild context is another profile.
    assert_eq!(fetches(&open(&mut app, ADA, None)).len(), 1);

    app.apply(CoreEvent::Timer(timer.0));
    app.apply(CoreEvent::User(UserAction::CloseProfile));
    assert_eq!(
        fetches(&open(&mut app, ADA, Some(GUILD))).len(),
        1,
        "expired"
    );
}

#[test]
fn a_failed_fetch_shows_the_user_with_the_warning_and_is_asked_again() {
    let mut app = app();
    let effects = open(&mut app, ADA, Some(GUILD));
    let (id, ..) = fetches(&effects)[0];
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 403,
            code: Some("MISSING_ACCESS".to_owned()),
            message: "Missing Access".to_owned(),
        },
    });
    let popout = profile::popout(&app).expect("open");
    assert_eq!(popout.load, ProfileLoad::Failed);
    assert_eq!(popout.notices, vec![LOAD_FAILED_WARNING]);
    assert_eq!(popout.display_name, "ada");
    assert!(popout.banner.is_none());
    app.apply(CoreEvent::User(UserAction::CloseProfile));
    assert_eq!(fetches(&open(&mut app, ADA, Some(GUILD))).len(), 1);
}

#[test]
fn the_member_profile_overrides_the_user_profile_in_its_guild() {
    let mut app = app();
    open(&mut app, ADA, Some(GUILD));
    answer(&mut app, ADA, Some(GUILD), fixture_profile());
    let popout = profile::popout(&app).expect("open");
    assert_eq!(popout.display_name, "ada");
    assert_eq!(popout.tag, "ada#0000");
    assert_eq!(
        popout.bio.as_deref(),
        Some("Gateway and reconnects in this community.")
    );
    // The member profile has no pronouns: the user's show.
    assert_eq!(popout.pronouns.as_deref(), Some("she/her"));
    let banner = popout.banner.expect("a banner");
    assert_eq!(
        banner.still.as_str(),
        "https://fluxer.forked.io/media/guilds/1554245914976059392/users/1554240000000000002/banners/4f1e8a2d6c3b7095.webp?size=600"
    );
    assert!(banner.animated.is_none());
    // No accent colour anywhere: the avatar's colour.
    assert_eq!(popout.accent, 15_548_997);
    assert!(matches!(popout.avatar, Avatar::Remote(_)));
    match popout.member_since {
        MemberSince::Guild {
            created,
            joined,
            guild_name,
            ..
        } => {
            assert_eq!(joined, "Oct 2, 2026");
            assert_eq!(guild_name, "Forked");
            assert!(created.ends_with(", 2026"), "{created}");
        }
        other => panic!("expected guild dates, got {other:?}"),
    }
    assert_eq!(popout.action, Some(ProfileAction::Message));

    // "Member since" is a day in the system's time zone (#1001): six hours east of UTC,
    // 18:04 UTC on the 2nd is already the 3rd.
    app.apply(CoreEvent::SystemUtcOffset { minutes: 360 });
    match profile::popout(&app).expect("open").member_since {
        MemberSince::Guild { joined, .. } => assert_eq!(joined, "Oct 3, 2026"),
        other => panic!("expected guild dates, got {other:?}"),
    }
}

#[test]
fn outside_a_guild_the_user_profile_and_the_account_date_show() {
    let mut app = app();
    open(&mut app, ADA, None);
    let mut profile = fixture_profile();
    profile.guild_member = None;
    profile.guild_member_profile = None;
    answer(&mut app, ADA, None, profile);
    let popout = profile::popout(&app).expect("open");
    assert_eq!(popout.display_name, "Ada L.");
    assert_eq!(
        popout.bio.as_deref(),
        Some("Writes the **gateway** code. Ask me about `zstd`.")
    );
    assert!(
        popout
            .banner
            .expect("banner")
            .still
            .as_str()
            .ends_with("/media/banners/1554240000000000002/9e4d2c7a1b3f5068.webp?size=600")
    );
    assert!(matches!(popout.member_since, MemberSince::Account { .. }));
    assert!(popout.roles.is_empty());
}

#[test]
fn roles_are_the_members_highest_first() {
    let mut app = app();
    open(&mut app, CHARLIE, Some(GUILD));
    let popout = profile::popout(&app).expect("open");
    let names: Vec<&str> = popout.roles.iter().map(|role| role.name.as_str()).collect();
    assert_eq!(names, ["Moderators"]);
    assert_eq!(popout.roles[0].color, 15_105_570);
    assert_eq!(popout.action, Some(ProfileAction::EditProfile));
    assert!(popout.is_self);
}

#[test]
fn an_animated_banner_has_both_variants_and_the_accent_falls_back() {
    let mut app = app();
    open(&mut app, CHARLIE, None);
    let profile: UserProfileResponse = serde_json::from_value(json!({
        "user": {"id": CHARLIE.to_string(), "username": "charlie", "discriminator": "0000",
                 "global_name": "Charlie", "avatar": null, "avatar_color": null, "flags": 0},
        "user_profile": {"bio": null, "pronouns": null, "banner": "a_77aa", "banner_color": null,
                         "accent_color": null},
        "operator_pass_since": null, "timezone_offset": null, "profile_limited": true
    }))
    .expect("profile");
    answer(&mut app, CHARLIE, None, profile);
    let popout = profile::popout(&app).expect("open");
    let banner = popout.banner.expect("banner");
    assert!(
        banner
            .still
            .as_str()
            .contains("/banners/1554240000000000001/77aa.webp")
    );
    assert!(
        banner
            .animated
            .expect("animated")
            .as_str()
            .ends_with("/a_77aa.webp?size=600&animated=true")
    );
    assert_eq!(popout.notices, vec![LIMITED_NOTICE]);
    // The profile's user replaced the store's (as the web app's upsert does): no avatar and
    // no avatar colour, so the default avatar's colour.
    assert_eq!(popout.accent, 0x00f0_b100);
}

#[test]
fn accent_colour_priority() {
    let user = |avatar: Option<&str>, color: Option<u32>| -> fluxer_proto::UserPartial {
        serde_json::from_value(json!({"id": "6", "username": "u", "discriminator": "1",
            "avatar": avatar, "avatar_color": color}))
        .expect("user")
    };
    assert_eq!(profile::accent_color(&user(None, Some(5)), Some(9)), 9);
    assert_eq!(profile::accent_color(&user(None, Some(5)), None), 5);
    // Id 6: default avatar 0, `#4641D9`.
    assert_eq!(profile::accent_color(&user(None, None), None), 0x0046_41d9);
    assert_eq!(
        profile::accent_color(&user(Some("abc"), None), None),
        DEFAULT_ACCENT_COLOR
    );
}

/// The colour behind a voice tile's avatar (`getPlaceholderAvatarColor`, #212).
#[test]
fn placeholder_avatar_colour() {
    let user = |avatar: Option<&str>, color: Option<u32>| -> fluxer_proto::UserPartial {
        serde_json::from_value(json!({"id": "7", "username": "u", "discriminator": "1",
            "avatar": avatar, "avatar_color": color}))
        .expect("user")
    };
    assert_eq!(
        profile::placeholder_avatar_color(Some(&user(Some("abc"), Some(0x12_3456)))),
        0x12_3456
    );
    // Id 7: default avatar 1, `#F0B100`.
    assert_eq!(
        profile::placeholder_avatar_color(Some(&user(None, None))),
        0x00f0_b100
    );
    assert_eq!(
        profile::placeholder_avatar_color(Some(&user(Some("abc"), None))),
        DEFAULT_ACCENT_COLOR
    );
    assert_eq!(
        profile::placeholder_avatar_color(None),
        DEFAULT_ACCENT_COLOR
    );
}

#[test]
fn user_tags_follow_the_instance() {
    let user: fluxer_proto::UserPartial = serde_json::from_value(json!({
        "id": "1", "username": "ada", "discriminator": "0000"}))
    .expect("user");
    assert_eq!(profile::user_tag(&user, false), "ada#0000");
    assert_eq!(profile::user_tag(&user, true), "ada");
    let bot = fluxer_proto::UserPartial { bot: true, ..user };
    assert_eq!(profile::user_tag(&bot, true), "ada#0000");
}

#[test]
fn message_selects_the_existing_dm() {
    let mut app = app();
    open(&mut app, ADA, Some(GUILD));
    let effects = app.apply(CoreEvent::User(UserAction::MessageUser {
        user_id: ADA,
        confirmed: false,
    }));
    assert!(profile::popout(&app).is_none());
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, Some(DM_WITH_ADA));
    // Selecting the DM fetches its history, as a click in the DM list does.
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api { req: ApiRequest::FetchMessages { channel_id, .. }, .. } if *channel_id == DM_WITH_ADA
    )));
}

#[test]
fn message_creates_the_dm_when_there_is_none() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    let effects = app.apply(CoreEvent::User(UserAction::MessageUser {
        user_id: RELAY,
        confirmed: false,
    }));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api { req: ApiRequest::OpenDm { recipient_id }, .. } if *recipient_id == RELAY
    )));
    let dm: Channel = serde_json::from_value(json!({
        "id": "1554246065299914999", "type": 1, "last_message_id": null,
        "recipients": [{"id": RELAY.to_string(), "username": "relay", "discriminator": "0000"}]
    }))
    .expect("channel");
    app.apply(CoreEvent::Api(ApiResult::DmOpened(Box::new(dm))));
    let new = Snowflake(1_554_246_065_299_914_999);
    assert!(app.channels.by_id.contains_key(&new));
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, Some(new));
}

#[test]
fn edit_profile_opens_the_settings_and_closes_the_popout() {
    let mut app = app();
    open(&mut app, CHARLIE, None);
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    assert!(profile::popout(&app).is_none());
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
}

#[test]
fn ready_and_member_changes_forget_cached_profiles() {
    let mut app = app();
    open(&mut app, ADA, Some(GUILD));
    answer(&mut app, ADA, Some(GUILD), fixture_profile());
    let key = ProfileKey {
        user_id: ADA,
        guild_id: Some(GUILD),
    };
    assert!(matches!(
        app.profiles.entry(key),
        Some(ProfileEntry::Loaded(_))
    ));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberRemove {
        guild_id: GUILD,
        user: fluxer_proto::UserRef::Id { id: ADA },
    }));
    assert!(app.profiles.entry(key).is_none());

    answer(&mut app, ADA, Some(GUILD), fixture_profile());
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    assert!(app.profiles.entry(key).is_none());
}

#[test]
fn logging_out_closes_and_forgets() {
    let mut app = app();
    open(&mut app, ADA, Some(GUILD));
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.profiles.open.is_none());
    assert!(profile::popout(&app).is_none());
}

/// `FetchProfile` (Profile plan, Task 9: Settings → Profile's preview asks for the own
/// profile when the tab opens): the fetch and cache of the popout, without opening it.
#[test]
fn fetch_profile_asks_once_without_opening_anything() {
    let mut app = app();
    let fetch = || {
        CoreEvent::User(UserAction::FetchProfile {
            user_id: CHARLIE,
            guild_id: None,
        })
    };
    let effects = app.apply(fetch());
    assert_eq!(fetches(&effects).len(), 1);
    assert_eq!(fetches(&effects)[0].1, CHARLIE);
    assert_eq!(fetches(&effects)[0].2, None);
    assert!(profile::popout(&app).is_none());
    assert!(app.profiles.modal.is_none());
    // On its way, then cached: not asked again.
    assert!(fetches(&app.apply(fetch())).is_empty());
    answer(&mut app, CHARLIE, None, fixture_profile());
    assert!(fetches(&app.apply(fetch())).is_empty());
}

/// The timers `effects` schedule.
fn schedules(effects: &[Effect]) -> Vec<(flaxative_core::TimerId, std::time::Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn hover(app: &mut App, user_id: Snowflake, hovered: bool) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::HoverProfile {
        user_id,
        guild_id: Some(GUILD),
        hovered,
    }))
}

/// `useUserProfileHoverPreload` (#218): resting 220 ms on a trigger fetches the profile;
/// leaving before then, or a profile already cached, fetches nothing.
#[test]
fn resting_on_a_trigger_preloads_the_profile() {
    let mut app = app();
    let effects = hover(&mut app, ADA, true);
    let timers = schedules(&effects);
    assert_eq!(timers.len(), 1);
    assert_eq!(timers[0].1, std::time::Duration::from_millis(220));
    assert!(fetches(&effects).is_empty());
    // Left in time: the timer means nothing.
    hover(&mut app, ADA, false);
    assert!(fetches(&app.apply(CoreEvent::Timer(timers[0].0))).is_empty());
    // Rested: fetched once, with the trigger's guild.
    let timer = schedules(&hover(&mut app, ADA, true))[0].0;
    let fetched = fetches(&app.apply(CoreEvent::Timer(timer)));
    assert_eq!(fetched.len(), 1);
    assert_eq!((fetched[0].1, fetched[0].2), (ADA, Some(GUILD)));
    // On its way: nothing more is scheduled; opening the popout asks nothing again.
    assert!(schedules(&hover(&mut app, ADA, true)).is_empty());
    assert!(fetches(&open(&mut app, ADA, Some(GUILD))).is_empty());
    // Another trigger replaces the first: only the last one counts.
    let first = schedules(&hover(&mut app, RELAY, true))[0].0;
    let second = schedules(&hover(&mut app, CHARLIE, true))[0].0;
    assert!(fetches(&app.apply(CoreEvent::Timer(first))).is_empty());
    assert_eq!(fetches(&app.apply(CoreEvent::Timer(second)))[0].1, CHARLIE);
}

#[test]
fn repeated_enter_keeps_the_deadline_and_a_click_supersedes_pending_preload() {
    let mut app = app();
    let timer = schedules(&hover(&mut app, ADA, true))[0].0;
    assert!(schedules(&hover(&mut app, ADA, true)).is_empty());
    assert_eq!(fetches(&app.apply(CoreEvent::Timer(timer)))[0].1, ADA);

    let pending = schedules(&hover(&mut app, RELAY, true))[0].0;
    assert_eq!(fetches(&open(&mut app, CHARLIE, None))[0].1, CHARLIE);
    assert!(fetches(&app.apply(CoreEvent::Timer(pending))).is_empty());
}

#[test]
fn pending_profile_hover_does_not_cross_sessions() {
    let mut app = app();
    let timer = schedules(&hover(&mut app, ADA, true))[0].0;
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    assert!(fetches(&app.apply(CoreEvent::Timer(timer))).is_empty());

    let timer = schedules(&hover(&mut app, ADA, true))[0].0;
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(fetches(&app.apply(CoreEvent::Timer(timer))).is_empty());
}

/// A member of [`GUILD`] as a `GUILD_MEMBER_UPDATE` carries it.
fn member(user_id: Snowflake, nick: &str) -> Box<fluxer_proto::GuildMember> {
    Box::new(
        serde_json::from_value(json!({
            "user": { "id": user_id.0.to_string() },
            "nick": nick,
            "avatar": null,
            "roles": [],
            "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false,
            "deaf": false
        }))
        .expect("member"),
    )
}

/// Community profiles 7 (#1092; spec §5.7, Q13): a `GUILD_MEMBER_UPDATE` forgets that
/// member's cached profile in that guild (the bio and pronouns it shows may have changed), and
/// so does the own community save's answer; other keys stay. A popout showing that profile
/// keeps it and asks for it again.
#[test]
fn profiles_forget_on_member_update() {
    let mut app = app();
    let key = |user_id, guild_id| ProfileKey { user_id, guild_id };
    let loaded = |app: &App, k| matches!(app.profiles.entry(k), Some(ProfileEntry::Loaded(_)));
    for (user, guild) in [
        (ADA, Some(GUILD)),
        (ADA, None),
        (RELAY, Some(GUILD)),
        (CHARLIE, Some(GUILD)),
        (CHARLIE, None),
    ] {
        answer(&mut app, user, guild, fixture_profile());
        assert!(loaded(&app, key(user, guild)));
    }

    // Ada's member changes: her profile in that guild goes, nothing else.
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate {
        guild_id: GUILD,
        member: member(ADA, "ada lovelace"),
    }));
    assert!(fetches(&effects).is_empty(), "nothing shows it");
    assert!(app.profiles.entry(key(ADA, Some(GUILD))).is_none());
    assert!(loaded(&app, key(ADA, None)));
    assert!(loaded(&app, key(RELAY, Some(GUILD))));
    assert!(loaded(&app, key(CHARLIE, Some(GUILD))));

    // The own community save's answer: the own profile in that guild goes.
    app.apply(CoreEvent::Api(ApiResult::OwnMemberProfileSaved {
        guild_id: GUILD,
        member: member(CHARLIE, "chaz"),
    }));
    assert!(app.profiles.entry(key(CHARLIE, Some(GUILD))).is_none());
    assert!(loaded(&app, key(CHARLIE, None)));
    assert!(loaded(&app, key(RELAY, Some(GUILD))));

    // The open popout of a changed member asks again; its expiry timer means nothing now.
    open(&mut app, RELAY, Some(GUILD));
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate {
        guild_id: GUILD,
        member: member(RELAY, "relay"),
    }));
    let first = fetches(&effects);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1, RELAY);
    assert_eq!(first[0].2, Some(GUILD));
    // Keep the visible data while loading. A *new* member update invalidates
    // the outstanding response, so it requests again with a distinct ticket.
    assert!(loaded(&app, key(RELAY, Some(GUILD))));
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate {
        guild_id: GUILD,
        member: member(RELAY, "relay again"),
    }));
    let next = fetches(&effects);
    assert_eq!(next.len(), 1);
    assert_ne!(next[0].0, first[0].0);
    assert_eq!((next[0].1, next[0].2), (RELAY, Some(GUILD)));
    assert!(loaded(&app, key(RELAY, Some(GUILD))));
    assert!(cached_answer(
        &mut app, first[0].0, RELAY, Some(GUILD), named_profile("retired")
    ).is_empty());
    assert!(app.profiles.is_fetching(key(RELAY, Some(GUILD))));
    cached_answer(&mut app, next[0].0, RELAY, Some(GUILD), named_profile("fresh"));
    assert!(matches!(app.profiles.entry(key(RELAY, Some(GUILD))),
        Some(ProfileEntry::Loaded(profile)) if profile.user.global_name.as_deref() == Some("fresh")));
}
