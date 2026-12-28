//! `GET /users/{id}/profile` (`UserProfileResponse`): the fixture is shaped as the fork's
//! `getUserProfile` builds it; one bad part of a profile must not cost the profile.
//!
//! Editing one's own profile (Profile Task 1): the profile members of `UserPrivate`, the
//! `PATCH /users/@me` body (`UserPatch`), the three limit keys and the error fixtures.

use fluxer_proto::{Snowflake, UserProfileQuery, UserProfileResponse};
use serde_json::{Value, json};

const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");

fn fixture() -> Value {
    serde_json::from_str(PROFILE).expect("user_profile.json is JSON")
}

fn parse(value: Value) -> UserProfileResponse {
    serde_json::from_value(value).expect("the profile parses")
}

#[test]
fn the_fixture_reads_into_the_expected_values() {
    let profile = parse(fixture());
    assert_eq!(profile.user.username, "ada");
    assert_eq!(profile.user_profile.pronouns.as_deref(), Some("she/her"));
    assert_eq!(
        profile.user_profile.banner.as_deref(),
        Some("9e4d2c7a1b3f5068")
    );
    assert_eq!(profile.user_profile.banner_color, Some(15_548_997));
    let member = profile.guild_member.expect("the member");
    assert_eq!(member.nick.as_deref(), Some("ada"));
    let member_profile = profile.guild_member_profile.expect("the member profile");
    assert_eq!(member_profile.banner.as_deref(), Some("4f1e8a2d6c3b7095"));
    assert_eq!(member_profile.pronouns, None);
    assert_eq!(profile.profile_badges.len(), 1);
    assert_eq!(profile.profile_badges[0].kind, "bug_hunter");
    assert_eq!(
        profile.mutual_guilds.expect("asked for")[0].id,
        Snowflake(1_554_245_914_976_059_392)
    );
    assert_eq!(profile.mutual_friends, None);
    assert_eq!(profile.timezone_offset, None);
    assert!(!profile.profile_limited);
}

/// Without a `guild_id` and without the `with_*` flags the server leaves out the member,
/// the member profile and the mutuals; a restricted profile has `null` everywhere.
#[test]
fn a_minimal_profile_reads() {
    let profile = parse(json!({
        "user": {"id": "1", "username": "x", "discriminator": "0000", "global_name": null,
                 "avatar": null, "avatar_color": null, "flags": 0},
        "user_profile": {"bio": null, "pronouns": null, "banner": null, "banner_color": null,
                         "accent_color": null},
        "operator_pass_since": null,
        "timezone_offset": null,
        "profile_limited": true
    }));
    assert!(profile.guild_member.is_none());
    assert!(profile.guild_member_profile.is_none());
    assert!(profile.mutual_guilds.is_none());
    assert!(profile.profile_badges.is_empty());
    assert!(profile.profile_limited);
}

#[test]
fn unreadable_parts_cost_only_themselves() {
    let mut value = fixture();
    value["user_profile"] = json!("not an object");
    value["guild_member"] = json!({"user": 5});
    value["guild_member_profile"] = json!([1, 2]);
    value["profile_badges"]
        .as_array_mut()
        .expect("badges")
        .push(json!({"key": 1}));
    value["mutual_guilds"]
        .as_array_mut()
        .expect("mutual guilds")
        .push(json!({"id": "not a snowflake"}));
    value["timezone_offset"] = json!(-300);
    let profile = parse(value);
    assert_eq!(profile.user_profile, fluxer_proto::UserProfile::default());
    assert!(profile.guild_member.is_none());
    assert!(profile.guild_member_profile.is_none());
    assert_eq!(profile.profile_badges.len(), 1);
    assert_eq!(profile.mutual_guilds.expect("asked for").len(), 1);
    assert_eq!(profile.timezone_offset, Some(-300));
}

#[test]
fn a_profile_without_its_user_is_an_error_not_a_panic() {
    let mut value = fixture();
    value.as_object_mut().expect("object").remove("user");
    assert!(serde_json::from_value::<UserProfileResponse>(value).is_err());
}

#[test]
fn the_query_writes_only_what_is_set() {
    let query = UserProfileQuery {
        guild_id: Some(Snowflake(42)),
        with_mutual_friends: false,
        with_mutual_guilds: true,
    };
    assert_eq!(
        serde_json::to_value(query).expect("serialises"),
        json!({"guild_id": "42", "with_mutual_guilds": true})
    );
    assert_eq!(
        serde_json::to_value(UserProfileQuery::default()).expect("serialises"),
        json!({})
    );
}

#[test]
fn unique_usernames_follow_the_instance_features() {
    let well_known = |features: Value| -> fluxer_proto::WellKnown {
        let mut value: Value =
            serde_json::from_str(include_str!("../../../fixtures/rest/well_known.json"))
                .expect("well_known.json");
        value["features"] = features;
        serde_json::from_value(value).expect("well known")
    };
    assert!(!well_known(json!({})).uses_unique_usernames());
    assert!(!well_known(json!({"tag_style": "random"})).uses_unique_usernames());
    assert!(well_known(json!({"tag_style": "none"})).uses_unique_usernames());
    assert!(well_known(json!({"account_identity": "username"})).uses_unique_usernames());
}

// ---- Editing one's own profile (Profile Task 1) ----

use fluxer_proto::errors::{self, ApiErrorBody, validation};
use fluxer_proto::limits::{
    self, FEATURE_ANIMATED_AVATAR, FEATURE_ANIMATED_BANNER, MAX_BIO_LENGTH,
};
use fluxer_proto::{
    BIO_MAX, DEFAULT_PROFILE_ACCENT_COLOR, Envelope, GLOBAL_NAME_MAX, GatewayEvent, GuildMember,
    PRONOUNS_MAX, USERNAME_MAX, UserPartial, UserPatch, UserPrivate,
};

const ME_PROFILE: &str = include_str!("../../../fixtures/rest/user_me_profile.json");
const PATCH_REQUEST: &str = include_str!("../../../fixtures/rest/user_patch_profile_request.json");
const USER_UPDATE: &str = include_str!("../../../fixtures/gateway/user_update_profile.json");

fn me_profile() -> Value {
    serde_json::from_str(ME_PROFILE).expect("user_me_profile.json is JSON")
}

fn private(value: Value) -> UserPrivate {
    serde_json::from_value(value).expect("the private user parses")
}

#[test]
fn private_user_reads_profile_fields() {
    let me = private(me_profile());
    assert_eq!(me.bio.as_deref(), Some("Building a native client. :wave:"));
    assert_eq!(me.pronouns.as_deref(), Some("he/him"));
    assert_eq!(me.banner.as_deref(), Some("e47d52a8"));
    assert_eq!(me.banner_color, Some(15_548_997));
    assert_eq!(me.accent_color, Some(0x0046_41D9));
    assert_eq!(me.traits, vec!["premium".to_owned()]);
    assert_eq!(me.avatar.as_deref(), Some("a_3f9a1c0b"));
}

#[test]
fn private_user_without_them_reads_empty() {
    let mut value = me_profile();
    let object = value.as_object_mut().expect("object");
    for key in [
        "bio",
        "pronouns",
        "banner",
        "banner_color",
        "accent_color",
        "traits",
    ] {
        object.remove(key);
    }
    let me = private(value.clone());
    assert_eq!(me.bio, None);
    assert_eq!(me.pronouns, None);
    assert_eq!(me.banner, None);
    assert_eq!(me.banner_color, None);
    assert_eq!(me.accent_color, None);
    assert!(me.traits.is_empty());

    // `null` is the same as absent.
    let object = value.as_object_mut().expect("object");
    for key in [
        "bio",
        "pronouns",
        "banner",
        "banner_color",
        "accent_color",
        "traits",
    ] {
        object.insert(key.to_owned(), Value::Null);
    }
    let me = private(value);
    assert_eq!(me.bio, None);
    assert_eq!(me.accent_color, None);
    assert!(me.traits.is_empty());
}

#[test]
fn private_user_with_wrong_types_reads_empty() {
    let mut value = me_profile();
    value["bio"] = json!(12);
    value["pronouns"] = json!({"a": 1});
    value["banner"] = json!(["x"]);
    value["banner_color"] = json!("red");
    value["accent_color"] = json!(-5);
    value["traits"] = json!("premium");
    let me = private(value.clone());
    assert_eq!(me.bio, None);
    assert_eq!(me.pronouns, None);
    assert_eq!(me.banner, None);
    assert_eq!(me.banner_color, None);
    assert_eq!(me.accent_color, None);
    assert!(me.traits.is_empty());
    // The rest of the user is still there.
    assert_eq!(me.username, "charles");

    // A list of traits with one bad entry keeps the good ones.
    value["traits"] = json!(["premium", 3, "staff"]);
    assert_eq!(
        private(value).traits,
        vec!["premium".to_owned(), "staff".to_owned()]
    );
}

#[test]
fn patch_absent_members_are_not_written() {
    assert_eq!(
        serde_json::to_value(UserPatch::default()).expect("serialises"),
        json!({})
    );
    let patch = UserPatch {
        bio: Some(Some("hello".to_owned())),
        ..UserPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&patch).expect("serialises"),
        json!({"bio": "hello"})
    );
    let patch = UserPatch {
        username: Some("new_name".to_owned()),
        accent_color: Some(Some(0x12_3456)),
        ..UserPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&patch).expect("serialises"),
        json!({"username": "new_name", "accent_color": 0x12_3456})
    );
}

#[test]
fn patch_null_members_are_written_as_null() {
    let patch = UserPatch {
        global_name: Some(None),
        pronouns: Some(None),
        bio: Some(None),
        avatar: Some(None),
        banner: Some(None),
        accent_color: Some(None),
        ..UserPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&patch).expect("serialises"),
        json!({
            "global_name": null,
            "pronouns": null,
            "bio": null,
            "avatar": null,
            "banner": null,
            "accent_color": null
        })
    );
}

#[test]
fn patch_reads_null_as_some_none() {
    let patch: UserPatch = serde_json::from_value(json!({
        "global_name": null,
        "pronouns": "they/them",
        "bio": null,
        "avatar": null,
        "banner": "data:image/png;base64,AA==",
        "accent_color": null
    }))
    .expect("parses");
    assert_eq!(patch.global_name, Some(None));
    assert_eq!(patch.pronouns, Some(Some("they/them".to_owned())));
    assert_eq!(patch.bio, Some(None));
    assert_eq!(patch.avatar, Some(None));
    assert_eq!(
        patch.banner,
        Some(Some("data:image/png;base64,AA==".to_owned()))
    );
    assert_eq!(patch.accent_color, Some(None));
    assert_eq!(patch.username, None);
    assert_eq!(patch.mention_flags, None);

    let absent: UserPatch = serde_json::from_value(json!({})).expect("parses");
    assert_eq!(absent, UserPatch::default());
}

#[test]
fn mention_patch_is_unchanged_on_the_wire() {
    let patch = UserPatch {
        mention_flags: Some(2),
        ..UserPatch::default()
    };
    assert_eq!(
        serde_json::to_string(&patch).expect("serialises"),
        r#"{"mention_flags":2}"#
    );
}

#[test]
fn mention_reply_flags_read_from_users_and_members_and_go_back_unchanged() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../fixtures/rest/mention/reply_flags.json"
    ))
    .expect("reply_flags.json");
    let member: Value = serde_json::from_str(include_str!("../../../fixtures/rest/member.json"))
        .expect("member.json");
    let with = |base: &Value, wire: &Value| {
        let mut value = base.clone();
        let fields = value.as_object_mut().expect("object");
        fields.remove("mention_flags");
        fields.extend(wire.as_object().expect("wire fields").clone());
        value
    };
    let unchanged = |written: Value, wire: &Value| {
        for key in ["mention_flags", "mention_reply_flags"] {
            assert_eq!(written.get(key), wire.get(key), "{key} of {wire}");
        }
    };
    for case in &cases {
        let wire = &case["wire"];
        let flags = case["flags"].as_u64().expect("flags");

        let me = private(with(&me_profile(), wire));
        assert_eq!(u64::from(me.mention_reply().bits()), flags, "{wire}");
        assert_eq!(me.partial().mention_reply(), me.mention_reply());
        unchanged(serde_json::to_value(&me).expect("serialises"), wire);
        unchanged(
            serde_json::to_value(UserPartial::from(me)).expect("serialises"),
            wire,
        );

        let member: GuildMember =
            serde_json::from_value(with(&member, wire)).expect("the member parses");
        assert_eq!(u64::from(member.mention_reply().bits()), flags, "{wire}");
        unchanged(serde_json::to_value(&member).expect("serialises"), wire);
    }
}

#[test]
fn unreadable_mention_flags_cost_only_themselves() {
    let mut value = me_profile();
    value["mention_flags"] = json!(2);
    for bad in [json!("5"), json!(-1), json!(5.5), Value::Null] {
        value["mention_reply_flags"] = bad;
        let me = private(value.clone());
        assert_eq!(me.mention_reply_flags, None);
        assert_eq!(me.mention_reply().bits(), 2);
        assert_eq!(me.username, "charles");
    }
}

#[test]
fn debug_hides_bio_pronouns_and_images() {
    const MARK: &str = "SECRET-MARK-7f3a";
    let patch = UserPatch {
        username: Some(format!("u{MARK}")),
        discriminator: Some("0042".to_owned()),
        global_name: Some(Some(format!("g{MARK}"))),
        pronouns: Some(Some(format!("p{MARK}"))),
        bio: Some(Some(format!("b{MARK}"))),
        avatar: Some(Some(format!("data:image/png;base64,{MARK}"))),
        banner: Some(Some(format!("data:image/gif;base64,{MARK}"))),
        accent_color: Some(Some(1)),
        mention_flags: Some(1),
        timezone: Some(Some(format!("Europe/{MARK}"))),
        timezone_privacy_flags: Some(1),
        hidden_profile_badges: Some(vec![format!("custom:{MARK}")]),
        premium_badge_masked: Some(true),
        premium_badge_timestamp_hidden: Some(false),
        operator_pass_badge_timestamp_hidden: None,
        operator_pass_badge_count_hidden: None,
    };
    for text in [format!("{patch:?}"), format!("{patch:#?}")] {
        assert!(!text.contains(MARK), "UserPatch Debug leaks: {text}");
        assert!(!text.contains("base64"), "UserPatch Debug leaks: {text}");
    }
    // Lengths, absence and removal stay visible.
    let removed = UserPatch {
        bio: Some(None),
        ..UserPatch::default()
    };
    let text = format!("{removed:?}");
    assert!(text.contains("bio"), "{text}");
    assert_ne!(text, format!("{:?}", UserPatch::default()));

    let mut me = private(me_profile());
    me.bio = Some(format!("b{MARK}"));
    me.pronouns = Some(format!("p{MARK}"));
    me.avatar = Some(format!("a{MARK}"));
    me.banner = Some(format!("n{MARK}"));
    for text in [format!("{me:?}"), format!("{me:#?}")] {
        assert!(!text.contains(MARK), "UserPrivate Debug leaks: {text}");
        assert!(text.contains("charles"), "the rest is still shown: {text}");
    }
}

#[test]
fn limit_defaults() {
    assert_eq!(limits::default_limit(FEATURE_ANIMATED_AVATAR), Some(0.0));
    assert_eq!(limits::default_limit(FEATURE_ANIMATED_BANNER), Some(0.0));
    assert_eq!(limits::default_limit(MAX_BIO_LENGTH), Some(320.0));
    assert_eq!(FEATURE_ANIMATED_AVATAR, "feature_animated_avatar");
    assert_eq!(FEATURE_ANIMATED_BANNER, "feature_animated_banner");
    assert_eq!(MAX_BIO_LENGTH, "max_bio_length");
    assert_eq!(GLOBAL_NAME_MAX, 32);
    assert_eq!(PRONOUNS_MAX, 40);
    assert_eq!(BIO_MAX, 320);
    assert_eq!(USERNAME_MAX, 32);
    assert_eq!(DEFAULT_PROFILE_ACCENT_COLOR, 0x0046_41D9);
}

/// Each error fixture, its field path and its code.
const ERROR_FIXTURES: &[(&str, &str, &str, &str)] = &[
    (
        "profile_image_too_large",
        include_str!("../../../fixtures/errors/profile_image_too_large.json"),
        "avatar",
        validation::IMAGE_SIZE_EXCEEDS_LIMIT,
    ),
    (
        "profile_invalid_image",
        include_str!("../../../fixtures/errors/profile_invalid_image.json"),
        "banner",
        validation::INVALID_IMAGE_FORMAT,
    ),
    (
        "profile_animated_avatar",
        include_str!("../../../fixtures/errors/profile_animated_avatar.json"),
        "avatar",
        validation::ANIMATED_AVATARS_REQUIRE_PREMIUM,
    ),
    (
        "profile_banner_not_entitled",
        include_str!("../../../fixtures/errors/profile_banner_not_entitled.json"),
        "banner",
        validation::BANNERS_REQUIRE_PREMIUM,
    ),
    (
        "profile_avatar_rate",
        include_str!("../../../fixtures/errors/profile_avatar_rate.json"),
        "avatar",
        validation::AVATAR_CHANGED_TOO_MANY_TIMES,
    ),
    (
        "profile_bio_rate",
        include_str!("../../../fixtures/errors/profile_bio_rate.json"),
        "bio",
        validation::BIO_CHANGED_TOO_MANY_TIMES,
    ),
    (
        "profile_bio_too_long",
        include_str!("../../../fixtures/errors/profile_bio_too_long.json"),
        "bio",
        validation::CONTENT_EXCEEDS_MAX_LENGTH,
    ),
    (
        "profile_global_name_invalid",
        include_str!("../../../fixtures/errors/profile_global_name_invalid.json"),
        "global_name",
        validation::GLOBAL_NAME_LENGTH_INVALID,
    ),
    (
        "profile_username_taken",
        include_str!("../../../fixtures/errors/profile_username_taken.json"),
        "username",
        validation::USERNAME_ALREADY_TAKEN,
    ),
    (
        "profile_username_rate",
        include_str!("../../../fixtures/errors/profile_username_rate.json"),
        "username",
        validation::USERNAME_CHANGED_TOO_MANY_TIMES,
    ),
    (
        "profile_username_invalid",
        include_str!("../../../fixtures/errors/profile_username_invalid.json"),
        "username",
        validation::USERNAME_INVALID_CHARACTERS,
    ),
];

#[test]
fn fixtures_round_trip() {
    // The private user with every profile field.
    let value = me_profile();
    let me = private(value.clone());
    let written = serde_json::to_value(&me).expect("serialises");
    for key in [
        "bio",
        "pronouns",
        "banner",
        "banner_color",
        "accent_color",
        "traits",
    ] {
        assert_eq!(written[key], value[key], "{key} round-trips");
    }
    assert_eq!(private(written), me);

    // The patch a save sends.
    let request: Value = serde_json::from_str(PATCH_REQUEST).expect("JSON");
    let patch: UserPatch = serde_json::from_value(request.clone()).expect("parses");
    assert_eq!(patch.pronouns, Some(None));
    assert_eq!(patch.banner, Some(None));
    assert_eq!(patch.accent_color, Some(Some(0x0046_41D9)));
    assert_eq!(patch.username, None);
    assert_eq!(serde_json::to_value(&patch).expect("serialises"), request);

    // `USER_UPDATE` carries the private user with its profile fields.
    let frame: Envelope = serde_json::from_str(USER_UPDATE).expect("frame");
    let event =
        GatewayEvent::from_dispatch(frame.t.as_deref().expect("t"), frame.d.clone().expect("d"))
            .expect("typed");
    let GatewayEvent::UserUpdate(user) = event else {
        panic!("USER_UPDATE is a user update");
    };
    assert_eq!(user.bio.as_deref(), Some("Building a native client."));
    assert_eq!(user.pronouns, None);
    assert_eq!(user.accent_color, Some(0x0046_41D9));
    assert_eq!(user.global_name.as_deref(), Some("Charles D."));
    let d = frame.d.expect("d");
    let written = serde_json::to_value(&*user).expect("serialises");
    for key in [
        "bio",
        "pronouns",
        "banner",
        "banner_color",
        "accent_color",
        "traits",
    ] {
        assert_eq!(written[key], d[key], "USER_UPDATE {key} round-trips");
    }

    // Every error body reads, names its field and its code, and round-trips.
    for (name, text, path, code) in ERROR_FIXTURES {
        let value: Value = serde_json::from_str(text).expect(name);
        let body: ApiErrorBody = serde_json::from_value(value.clone()).expect(name);
        assert_eq!(body.code, errors::INVALID_FORM_BODY, "{name}");
        assert!(body.has_code(code), "{name} carries {code}");
        assert_eq!(body.field_errors().len(), 1, "{name}");
        assert_eq!(body.field_errors()[0].0, *path, "{name}");
        assert!(!body.field_errors()[0].1.is_empty(), "{name} has a message");
        assert!(!body.is_sudo_verification_failure(), "{name}");
        assert_eq!(
            serde_json::to_value(&body).expect("serialises"),
            value,
            "{name} round-trips"
        );
    }
    let blocked: ApiErrorBody = serde_json::from_str(include_str!(
        "../../../fixtures/errors/profile_content_blocked.json"
    ))
    .expect("content blocked");
    assert_eq!(blocked.code, errors::CONTENT_BLOCKED);
    assert!(blocked.errors.is_empty());
    assert!(!blocked.message.is_empty());
    assert!(errors::API_ERROR_CODES.contains(&errors::ACCOUNT_LIMITED));
    for code in [
        validation::PRONOUNS_CHANGED_TOO_MANY_TIMES,
        validation::ACCENT_COLOR_CHANGED_TOO_MANY_TIMES,
        validation::BANNER_CHANGED_TOO_MANY_TIMES,
        validation::USERNAME_LENGTH_INVALID,
        validation::USERNAME_RESERVED_VALUE,
        validation::USERNAME_CANNOT_CONTAIN_RESERVED_TERMS,
    ] {
        assert!(!code.is_empty());
    }
}

/// Profile local time (#1094): the saved time zone and its flags are read (absent reads as
/// unset), and a patch sends them, `null` unsetting the zone.
#[test]
fn time_zone_round_trips() {
    let me: fluxer_proto::UserPrivate = serde_json::from_str(
        r#"{"id":"1","username":"a","discriminator":"0001","timezone":"Europe/Paris","timezone_privacy_flags":2}"#,
    )
    .expect("reads");
    assert_eq!(me.timezone.as_deref(), Some("Europe/Paris"));
    assert_eq!(me.timezone_privacy_flags, Some(2));
    let older: fluxer_proto::UserPrivate =
        serde_json::from_str(r#"{"id":"1","username":"a","discriminator":"0001"}"#).expect("reads");
    assert_eq!((older.timezone, older.timezone_privacy_flags), (None, None));
    let unset = UserPatch {
        timezone: Some(None),
        timezone_privacy_flags: Some(1),
        ..UserPatch::default()
    };
    assert_eq!(
        serde_json::to_string(&unset).expect("writes"),
        r#"{"timezone":null,"timezone_privacy_flags":1}"#
    );
}

/// The account gates' members (#1099): read when sent, absent or `null` read as `None`, and
/// left out again.
#[test]
fn account_tier_members() {
    let mut value = me_profile();
    value["account_tier"] = serde_json::json!("unclaimed");
    value["verification_need"] = serde_json::json!("password");
    value["account_limited"] = serde_json::json!(true);
    let user: fluxer_proto::UserPrivate = serde_json::from_value(value).expect("parse");
    assert_eq!(
        user.account_tier.as_deref(),
        Some(fluxer_proto::ACCOUNT_TIER_UNCLAIMED)
    );
    assert_eq!(
        user.verification_need.as_deref(),
        Some(fluxer_proto::VERIFICATION_NEED_SET_PASSWORD)
    );
    assert_eq!(user.account_limited, Some(true));
    let mut value = serde_json::to_value(&user).expect("serialise");
    value["verification_need"] = serde_json::Value::Null;
    value["account_limited"] = serde_json::json!("yes");
    let user: fluxer_proto::UserPrivate = serde_json::from_value(value).expect("parse");
    assert_eq!(
        (&user.verification_need, user.account_limited),
        (&None, None)
    );
    let out = serde_json::to_value(&user).expect("serialise");
    assert!(out.get("verification_need").is_none() && out.get("account_limited").is_none());
}

/// `USER_UPDATE` carries the account's pending deletion (official fluxer #4953); an update
/// without one, or with `null`, still decodes.
#[test]
fn user_update_carries_the_pending_deletion() {
    let frame: Envelope = serde_json::from_str(USER_UPDATE).expect("frame");
    let pending = |value: Option<Value>| {
        let mut d = frame.d.clone().expect("d");
        if let Some(value) = value {
            d["pending_deletion_at"] = value;
        }
        let event = GatewayEvent::from_dispatch("USER_UPDATE", d).expect("typed");
        let GatewayEvent::UserUpdate(user) = event else {
            panic!("USER_UPDATE is a user update");
        };
        user.pending_deletion_at
    };
    let at: fluxer_proto::Timestamp = "2026-12-30T12:00:00.000Z".parse().expect("timestamp");
    assert_eq!(
        pending(Some(serde_json::json!("2026-12-30T12:00:00.000Z"))),
        Some(at)
    );
    assert_eq!(pending(None), None);
    assert_eq!(pending(Some(Value::Null)), None);
}

/// #1095: the badge preview's answer reads every own badge with `hidden`; the user carries
/// the hidden keys and the variants; a patch sends only the members set.
#[test]
fn badge_settings_round_trip() {
    use fluxer_proto::models::{ProfileBadgePreview, ProfileBadgePreviewRequest};
    const PREVIEW: &str = include_str!("../../../fixtures/rest/profile_badge_preview.json");
    let preview: ProfileBadgePreview = serde_json::from_str(PREVIEW).expect("preview");
    let keys: Vec<(&str, bool)> = preview
        .own_badges
        .iter()
        .map(|own| (own.badge.key.as_str(), own.hidden))
        .collect();
    assert_eq!(
        keys,
        [
            ("staff", false),
            ("premium", true),
            ("custom:1445000000000000077", false)
        ]
    );
    assert_eq!(preview.own_badges[2].badge.caption.as_deref(), Some("#42"));
    // A badge that does not parse is dropped, the rest stays.
    let broken: ProfileBadgePreview = serde_json::from_value(serde_json::json!({
        "profile_badges": [],
        "own_badges": [{"key": 3}, {"key": "staff", "kind": "staff", "label": "Staff", "hidden": true}],
    }))
    .expect("lenient");
    assert_eq!(broken.own_badges.len(), 1);

    let request = ProfileBadgePreviewRequest {
        hidden_profile_badges: vec!["premium".to_owned()],
        premium_badge_masked: true,
        ..ProfileBadgePreviewRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&request).expect("json"),
        serde_json::json!({
            "hidden_profile_badges": ["premium"],
            "premium_badge_masked": true,
            "premium_badge_timestamp_hidden": false,
            "operator_pass_badge_timestamp_hidden": false,
            "operator_pass_badge_count_hidden": false,
        })
    );

    let mut value = me_profile();
    value["hidden_profile_badges"] = serde_json::json!(["staff"]);
    value["premium_badge_masked"] = serde_json::json!(true);
    value["operator_pass_badge_count_hidden"] = serde_json::Value::Null;
    let me = private(value);
    assert_eq!(me.hidden_profile_badges, ["staff"]);
    assert!(me.premium_badge_masked);
    assert!(!me.operator_pass_badge_count_hidden);

    let patch = UserPatch {
        hidden_profile_badges: Some(vec!["staff".to_owned()]),
        operator_pass_badge_count_hidden: Some(true),
        ..UserPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&patch).expect("json"),
        serde_json::json!({
            "hidden_profile_badges": ["staff"],
            "operator_pass_badge_count_hidden": true,
        })
    );
}
