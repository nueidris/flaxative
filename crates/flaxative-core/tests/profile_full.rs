//! The full profile modal and the popout's additions (Daily use spec §3.10): tabs and their
//! counts, the mutual tab's label, local time, badges, notes, Shift+click.

use std::time::Duration;

use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::profile::{self, LocalTime, MutualPlace};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, ProfileAnchor, ProfileTab,
    UserAction, profiles,
};
use fluxer_proto::models::{UserNote, UserSettingsPatch};
use fluxer_proto::{GatewayEvent, Snowflake, TimeFormat, Timestamp, UserProfileResponse};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_799);
const ANCHOR: ProfileAnchor = ProfileAnchor {
    x: 900.0,
    y: 120.0,
    width: 248.0,
    height: 40.0,
};
/// 2026-11-14T12:05:00Z.
const NOW_MS: i64 = 1_794_657_900_000;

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
    app.notif_settings.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(NOW_MS).expect("now"),
    ));
    app
}

/// The fixture profile, with `edit` applied to its JSON, for `user`.
fn profile_with(user: Snowflake, edit: impl FnOnce(&mut Value)) -> UserProfileResponse {
    let mut value: Value = serde_json::from_str(PROFILE).expect("user_profile.json");
    value["user"]["id"] = json!(user.to_string());
    edit(&mut value);
    serde_json::from_value(value).expect("profile")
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

fn open_modal(app: &mut App, user_id: Snowflake, guild_id: Option<Snowflake>) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::OpenProfileModal {
        user_id,
        guild_id,
        tab: ProfileTab::Overview,
    }))
}

fn add_group_dm(app: &mut App, with: Snowflake) {
    let channel = json!({
        "id": GROUP.to_string(),
        "type": 3,
        "name": "Gateway crew",
        "owner_id": "1554240000000000001",
        "recipients": [{
            "id": with.to_string(),
            "username": "ada",
            "discriminator": "0000",
            "global_name": "Ada L.",
            "avatar": null,
            "flags": 0
        }]
    });
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("CHANNEL_CREATE", channel).expect("channel create"),
    ));
}

fn tab_labels(app: &App) -> Vec<(ProfileTab, String)> {
    profile::profile_modal(app)
        .expect("modal open")
        .tabs
        .into_iter()
        .map(|tab| (tab.tab, tab.label))
        .collect()
}

#[test]
fn tabs_and_counts_bot_has_no_mutual_friends() {
    let mut app = app();
    let effects = open_modal(&mut app, ADA, Some(GUILD));
    // The profile is fetched as for the popout (the runtime adds the mutual flags).
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api {
            req: ApiRequest::FetchCachedProfile { user_id, guild_id: Some(GUILD) },
            ..
        } if *user_id == ADA
    )));
    answer(
        &mut app,
        ADA,
        Some(GUILD),
        profile_with(ADA, |value| {
            value["mutual_friends"] = json!([{
                "id": "1554240000000000003",
                "username": "relay",
                "discriminator": "0000",
                "global_name": null,
                "avatar": null,
                "flags": 0
            }]);
        }),
    );
    assert_eq!(
        tab_labels(&app),
        vec![
            (ProfileTab::Overview, "Overview".to_owned()),
            (ProfileTab::MutualFriends, "Mutual friends (1)".to_owned()),
            (
                ProfileTab::MutualPlaces,
                "Mutual communities (1)".to_owned()
            ),
        ]
    );
    let modal = profile::profile_modal(&app).expect("open");
    assert_eq!(modal.tab, ProfileTab::Overview);
    assert_eq!(modal.mutual_friends.len(), 1);
    assert_eq!(modal.mutual_friends[0].user_id, RELAY);

    // A bot has no "Mutual friends" tab; asking for it shows the overview.
    app.apply(CoreEvent::User(UserAction::CloseProfileModal));
    assert!(profile::profile_modal(&app).is_none());
    app.apply(CoreEvent::User(UserAction::OpenProfileModal {
        user_id: RELAY,
        guild_id: None,
        tab: ProfileTab::MutualFriends,
    }));
    answer(
        &mut app,
        RELAY,
        None,
        profile_with(RELAY, |value| value["user"]["bot"] = json!(true)),
    );
    let tabs = tab_labels(&app);
    assert_eq!(tabs.len(), 2);
    assert!(
        tabs.iter()
            .all(|(tab, _)| *tab != ProfileTab::MutualFriends)
    );
    assert_eq!(
        profile::profile_modal(&app).expect("open").tab,
        ProfileTab::Overview
    );
}

#[test]
fn mutual_label_by_kind() {
    // Only communities.
    let mut app = app();
    open_modal(&mut app, ADA, None);
    answer(&mut app, ADA, None, profile_with(ADA, |_| {}));
    assert_eq!(tab_labels(&app)[2].1, "Mutual communities (1)");

    // Communities and a group: places.
    add_group_dm(&mut app, ADA);
    assert_eq!(tab_labels(&app)[2].1, "Mutual places (2)");
    let modal = profile::profile_modal(&app).expect("open");
    assert!(modal.mutual_places.iter().any(
        |place| matches!(place, MutualPlace::Group { channel_id, .. } if *channel_id == GROUP)
    ));
    assert!(
        modal.mutual_places.iter().any(
            |place| matches!(place, MutualPlace::Guild { guild_id, .. } if *guild_id == GUILD)
        )
    );

    // Only a group.
    let mut app = self::app();
    add_group_dm(&mut app, ADA);
    open_modal(&mut app, ADA, None);
    answer(
        &mut app,
        ADA,
        None,
        profile_with(ADA, |value| value["mutual_guilds"] = json!([])),
    );
    assert_eq!(tab_labels(&app)[2].1, "Mutual groups (1)");

    // Nothing in common.
    let mut app = self::app();
    open_modal(&mut app, ADA, None);
    answer(
        &mut app,
        ADA,
        None,
        profile_with(ADA, |value| value["mutual_guilds"] = json!([])),
    );
    assert_eq!(tab_labels(&app)[2].1, "Mutual communities (0)");
    assert_eq!(
        profile::profile_modal(&app).expect("open").empty_places,
        "No mutual communities found."
    );
}

fn popout_local_time(offset: Option<i32>) -> Option<LocalTime> {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::OpenProfile {
        user_id: ADA,
        guild_id: None,
        anchor: ANCHOR,
    }));
    answer(
        &mut app,
        ADA,
        None,
        profile_with(ADA, |value| value["timezone_offset"] = json!(offset)),
    );
    profile::popout(&app).expect("open").local_time
}

#[test]
fn local_time_ahead_behind_same() {
    // The viewer is on UTC (no local settings loaded): 12:05.
    let ahead = popout_local_time(Some(120)).expect("shown");
    assert_eq!(ahead.text, "2:05 PM");
    assert_eq!(ahead.relative, "2 hours ahead of you");

    let behind = popout_local_time(Some(-330)).expect("shown");
    assert_eq!(behind.text, "6:35 AM");
    assert_eq!(behind.relative, "5 hours 30 minutes behind you");

    let one = popout_local_time(Some(61)).expect("shown");
    assert_eq!(one.relative, "1 hour 1 minute ahead of you");

    let minutes = popout_local_time(Some(-45)).expect("shown");
    assert_eq!(minutes.relative, "45 minutes behind you");

    let same = popout_local_time(Some(0)).expect("shown");
    assert_eq!(same.text, "12:05 PM");
    assert_eq!(same.relative, "Same time as you");

    assert!(popout_local_time(None).is_none());

    // The account's 24-hour setting.
    let mut app = app();
    let mut settings = app.session.user_settings.clone().unwrap_or_default();
    settings.apply(&UserSettingsPatch {
        time_format: Some(TimeFormat::TwentyFourHour),
        ..UserSettingsPatch::default()
    });
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        settings,
    )));
    app.apply(CoreEvent::User(UserAction::OpenProfile {
        user_id: ADA,
        guild_id: None,
        anchor: ANCHOR,
    }));
    answer(
        &mut app,
        ADA,
        None,
        profile_with(ADA, |value| value["timezone_offset"] = json!(120)),
    );
    assert_eq!(
        profile::popout(&app)
            .expect("open")
            .local_time
            .expect("shown")
            .text,
        "14:05"
    );
}

fn timers(effects: &[Effect]) -> Vec<(flaxative_core::TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

#[test]
fn local_time_refresh_scheduled() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::OpenProfile {
        user_id: ADA,
        guild_id: None,
        anchor: ANCHOR,
    }));
    let effects = answer(
        &mut app,
        ADA,
        None,
        profile_with(ADA, |value| value["timezone_offset"] = json!(60)),
    );
    let tick = timers(&effects)
        .into_iter()
        .find(|(_, after)| *after == Duration::from_secs(30))
        .expect("a 30 s refresh");

    // The tick re-renders and asks for the next one while the popout is open.
    let effects = app.apply(CoreEvent::Timer(tick.0));
    let next = timers(&effects)
        .into_iter()
        .find(|(_, after)| *after == Duration::from_secs(30))
        .expect("the next refresh");

    // Closed: the next tick asks for nothing more.
    app.apply(CoreEvent::User(UserAction::CloseProfile));
    let effects = app.apply(CoreEvent::Timer(next.0));
    assert!(timers(&effects).is_empty());

    // A profile without a time zone needs no refresh.
    let mut app = self::app();
    app.apply(CoreEvent::User(UserAction::OpenProfile {
        user_id: ADA,
        guild_id: None,
        anchor: ANCHOR,
    }));
    let effects = answer(&mut app, ADA, None, profile_with(ADA, |_| {}));
    assert!(
        timers(&effects)
            .iter()
            .all(|(_, after)| *after != Duration::from_secs(30))
    );
}

#[test]
fn badges_from_profile() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::OpenProfile {
        user_id: ADA,
        guild_id: None,
        anchor: ANCHOR,
    }));
    answer(
        &mut app,
        ADA,
        None,
        profile_with(ADA, |value| {
            value["profile_badges"]
                .as_array_mut()
                .expect("badges")
                .push(json!({
                    "key": "custom:1",
                    "kind": "custom",
                    "label": "Forked founder",
                    "asset": null,
                    "asset_url": "https://fluxer.forked.io/custom-badges/1.webp",
                    "aspect_ratio": 2.0,
                    "caption": null,
                    "href": "https://forked.io"
                }));
        }),
    );
    let popout = profile::popout(&app).expect("open");
    assert_eq!(popout.badges.len(), 2);
    assert_eq!(popout.badges[0].label, "Bug Hunter");
    assert_eq!(
        popout.badges[0].image.as_deref(),
        Some("https://fluxer.forked.io/badges/0123456789abcdef.webp")
    );
    assert_eq!(popout.badges[0].href, None);
    assert_eq!(popout.badges[1].label, "Forked founder");
    assert_eq!(
        popout.badges[1].image.as_deref(),
        Some("https://fluxer.forked.io/custom-badges/1.webp?size=96")
    );
    assert_eq!(popout.badges[1].href.as_deref(), Some("https://forked.io"));
    assert_eq!(popout.badges[1].aspect_ratio, Some(2.0));
}

fn note_puts(effects: &[Effect]) -> Vec<(Snowflake, UserNote)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::PutUserNote { user_id, note },
                ..
            } => Some((*user_id, note.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn note_loaded_and_saved_debounced() {
    let mut app = app();
    let effects = open_modal(&mut app, ADA, None);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api { req: ApiRequest::FetchUserNote { user_id }, .. } if *user_id == ADA
    )));
    app.apply(CoreEvent::Api(ApiResult::UserNote {
        user_id: ADA,
        note: UserNote {
            note: Some("Met at the Forked meetup.".to_owned()),
        },
    }));
    let modal = profile::profile_modal(&app).expect("open");
    assert_eq!(modal.overview.note, "Met at the Forked meetup.");
    assert_eq!(modal.overview.note_placeholder, "Click to add a note");

    // Opening it again does not ask again.
    app.apply(CoreEvent::User(UserAction::CloseProfileModal));
    let effects = open_modal(&mut app, ADA, None);
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::Api {
            req: ApiRequest::FetchUserNote { .. },
            ..
        }
    )));

    // Blur without a change writes nothing.
    let effects = app.apply(CoreEvent::User(UserAction::SaveNote {
        user_id: ADA,
        note: "Met at the Forked meetup.".to_owned(),
    }));
    assert!(note_puts(&effects).is_empty());

    // A change is written once, and shown at once.
    let effects = app.apply(CoreEvent::User(UserAction::SaveNote {
        user_id: ADA,
        note: "Gateway person.".to_owned(),
    }));
    assert_eq!(
        note_puts(&effects),
        vec![(
            ADA,
            UserNote {
                note: Some("Gateway person.".to_owned())
            }
        )]
    );
    assert_eq!(
        app.profiles.notes.get(&ADA).map(String::as_str),
        Some("Gateway person.")
    );
    // The same text again while it is on its way: nothing more.
    let effects = app.apply(CoreEvent::User(UserAction::SaveNote {
        user_id: ADA,
        note: "Gateway person.".to_owned(),
    }));
    assert!(note_puts(&effects).is_empty());

    // Clearing sends null; at most 256 characters are kept.
    let effects = app.apply(CoreEvent::User(UserAction::SaveNote {
        user_id: ADA,
        note: String::new(),
    }));
    assert_eq!(note_puts(&effects), vec![(ADA, UserNote { note: None })]);
    assert!(!app.profiles.notes.contains_key(&ADA));
    let effects = app.apply(CoreEvent::User(UserAction::SaveNote {
        user_id: ADA,
        note: "é".repeat(300),
    }));
    let puts = note_puts(&effects);
    assert_eq!(
        puts[0].1.note.as_deref().map(|note| note.chars().count()),
        Some(256)
    );

    // Another client's change arrives over the gateway.
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "USER_NOTE_UPDATE",
            json!({"id": ADA.to_string(), "note": "From the phone."}),
        )
        .expect("note update"),
    ));
    assert_eq!(
        profile::profile_modal(&app).expect("open").overview.note,
        "From the phone."
    );
}

#[test]
fn shift_click_mentions_instead() {
    let action = profiles::user_click(ADA, Some(GUILD), ANCHOR, true);
    assert!(
        matches!(action, UserAction::MentionUser { user_id, channel_id: None } if user_id == ADA)
    );
    let action = profiles::user_click(ADA, Some(GUILD), ANCHOR, false);
    assert!(matches!(
        action,
        UserAction::OpenProfile { user_id, guild_id: Some(GUILD), anchor } if user_id == ADA && anchor == ANCHOR
    ));

    // "View full profile" (and the avatar and name of the popout) open the modal on the
    // overview, and close the popout.
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::OpenProfile {
        user_id: ADA,
        guild_id: Some(GUILD),
        anchor: ANCHOR,
    }));
    let popout = profile::popout(&app).expect("open");
    app.apply(CoreEvent::User(profile::view_full_profile(&popout)));
    assert!(profile::popout(&app).is_none());
    let modal = profile::profile_modal(&app).expect("modal");
    assert_eq!(modal.user_id, ADA);
    assert_eq!(modal.guild_id, Some(GUILD));
}

/// The profile's local time goes through `time::format` with the account's time settings
/// (#1213; Settings spec §7.4, §15 D5): Auto is twelve-hour whatever the account's locale, a
/// 24-hour or ISO 8601 choice still applies.
#[test]
fn local_time_at_auto_is_twelve_hour_in_every_locale() {
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut app = app();
        let settings = app.session.user_settings.clone().unwrap_or_default();
        let mut value = serde_json::to_value(&settings).expect("settings");
        edit(&mut value);
        app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
            serde_json::from_value(value).expect("settings"),
        )));
        app.apply(CoreEvent::User(UserAction::OpenProfile {
            user_id: ADA,
            guild_id: None,
            anchor: ANCHOR,
        }));
        answer(
            &mut app,
            ADA,
            None,
            profile_with(ADA, |value| value["timezone_offset"] = json!(120)),
        );
        profile::popout(&app)
            .expect("open")
            .local_time
            .expect("shown")
            .text
    };
    // A 24-hour locale at Auto: the en-US clock, as every other time of the chat.
    assert_eq!(
        with(&|value| {
            value["locale"] = json!("de");
            value["time_format"] = json!(0);
        }),
        "2:05 PM"
    );
    assert_eq!(with(&|value| value["locale"] = json!("fr")), "2:05 PM");
    // The account's 24-hour choice.
    assert_eq!(
        with(&|value| {
            value["locale"] = json!("en-US");
            value["time_format"] = json!(2);
        }),
        "14:05"
    );
    // ISO 8601 dates at Auto: twenty-four-hour (`resolveHour12`).
    assert_eq!(with(&|value| value["timestamp_format"] = json!(1)), "14:05");
}
