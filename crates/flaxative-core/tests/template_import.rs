//! "Import Discord template" (#1533): the link, the mapping to what the server builds, hostile
//! documents, the preview, and the import's steps in the store (the lookup only after a
//! valid link, its failures, the paste fallback, the one `POST /guilds`, the check of what
//! the new community holds, and a failure halfway).

use flaxative_core::invites::{AddGuildBody, add_guild};
use flaxative_core::template_import::{
    LeftOut, clip_utf16, importable_permissions, map_channel_type, parse_template_link, plan,
};
use flaxative_core::{
    AddGuildAction, AddGuildStep, ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError,
    CoreEvent, Effect, EffectId, UserAction,
};
use fluxer_proto::models::{TemplateCode, TemplateDocument, TemplateFetchError};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, Guild, GuildReadyData, LoginResponse, Permissions,
    ReadyPayload, Role, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const STUDY_GROUP: &str = include_str!("../../../fixtures/templates/study_group.json");
const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GUILD: &str = include_str!("../../../fixtures/rest/guild.json");

/// The guild of `guild.json`, the answer of `POST /guilds`.
const NEW_GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);

fn document(text: &str) -> TemplateDocument {
    TemplateDocument::parse(text.as_bytes()).expect("a template document")
}

fn study_group() -> TemplateDocument {
    document(STUDY_GROUP)
}

fn code(text: &str) -> Option<String> {
    parse_template_link(text).map(|code| code.as_str().to_owned())
}

// ---------------------------------------------------------------------------------------
// The link
// ---------------------------------------------------------------------------------------

#[test]
fn links_and_codes_that_are_accepted() {
    for (input, expected) in [
        ("abcd1234", "abcd1234"),
        ("  abcd1234\n", "abcd1234"),
        ("https://discord.new/abcd1234", "abcd1234"),
        ("http://discord.new/abcd1234", "abcd1234"),
        ("discord.new/abcd1234", "abcd1234"),
        ("https://discord.new/abcd1234/", "abcd1234"),
        ("https://www.discord.new/abcd1234", "abcd1234"),
        ("https://DISCORD.NEW/abcd1234", "abcd1234"),
        ("https://discord.new/abcd1234?utm=x#y", "abcd1234"),
        ("https://discord.com/template/AbCd1234", "AbCd1234"),
        ("https://www.discord.com/template/AbCd1234", "AbCd1234"),
        ("discord.com/template/AbCd1234", "AbCd1234"),
        (
            "https://discord.com/api/guilds/templates/AbCd1234",
            "AbCd1234",
        ),
        (
            "https://discord.com/api/v10/guilds/templates/AbCd1234",
            "AbCd1234",
        ),
        (
            "https://discord.com/api/v9/guilds/templates/AbCd1234",
            "AbCd1234",
        ),
    ] {
        assert_eq!(code(input).as_deref(), Some(expected), "{input:?}");
    }
}

#[test]
fn links_that_are_refused() {
    for input in [
        "",
        "   ",
        "abcd 1234",
        "abcd-1234",
        &"a".repeat(65),
        "https://discord.new/",
        "https://discord.new/abcd/1234",
        "https://discord.new/abcd-1234",
        "https://discord.new/abcd%2F..%2F1234",
        "https://discord.new/%61bcd",
        "https://discord.com/abcd1234",
        "https://discord.com/invite/abcd1234",
        "https://discord.com/template/",
        "https://discord.com/template/abcd1234/extra",
        "https://discord.com/api/v10/guilds/abcd1234",
        "https://discord.com/api/vX/guilds/templates/abcd1234",
        "https://discord.com:8443/template/abcd1234",
        "https://user:pass@discord.new/abcd1234",
        "https://user@discord.new/abcd1234",
        "ftp://discord.new/abcd1234",
        "javascript:alert(1)//discord.new/abcd1234",
        "file:///discord.new/abcd1234",
        "https://evil.example/discord.new/abcd1234",
        "https://evil.example/?u=https://discord.new/abcd1234",
        "https://discord.new.evil.example/abcd1234",
        "https://evildiscord.new/abcd1234",
        "https://canary.discord.com/template/abcd1234",
        "https://discord.co/template/abcd1234",
        "https://xn--dscord-6ve.new/abcd1234",
        "https://dіscord.new/abcd1234",
        "https://discord.new/abcd1234 https://discord.new/other",
        "https://discord.new\\@evil.example/abcd1234",
        "https://127.0.0.1/template/abcd1234",
    ] {
        assert_eq!(code(input), None, "{input:?}");
    }
}

// ---------------------------------------------------------------------------------------
// The mapping
// ---------------------------------------------------------------------------------------

#[test]
fn each_channel_type() {
    for (kind, expected) in [
        (0, Some(ChannelType::GuildText)),
        (2, Some(ChannelType::GuildVoice)),
        (4, Some(ChannelType::GuildCategory)),
        (5, Some(ChannelType::GuildAnnouncement)),
        (13, Some(ChannelType::GuildVoice)),
        (15, Some(ChannelType::GuildForum)),
        (16, Some(ChannelType::GuildMedia)),
        (1, None),
        (3, None),
        (10, None),
        (11, None),
        (12, None),
        (14, None),
        (998, None),
        (-1, None),
        (i64::MAX, None),
    ] {
        assert_eq!(map_channel_type(kind), expected, "type {kind}");
    }
}

#[test]
fn the_study_group_maps_as_the_server_would_build_it() {
    let plan = plan(&study_group());
    let request = &plan.request;
    assert_eq!(request.name, "Study Group");
    assert_eq!(plan.community_name, "Study Group");
    assert_eq!(plan.template_name, "Study Group");
    assert_eq!(request.verification_level, Some(1));
    assert_eq!(request.system_channel_id.as_deref(), Some("3"));

    // Channels: the directory (14) is left out, the stage becomes voice.
    let kinds: Vec<(&str, u16, Option<&str>)> = request
        .channels
        .iter()
        .map(|c| (c.name.as_str(), c.kind, c.parent_id.as_deref()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("Information", 4, None),
            ("welcome", 0, Some("1")),
            ("announcements", 5, Some("1")),
            ("Study rooms", 4, None),
            ("general", 0, Some("4")),
            ("homework-help", 15, Some("4")),
            ("Quiet room", 2, Some("4")),
            ("Lecture hall", 2, Some("4")),
            ("off-topic", 0, None),
            ("Staff", 4, None),
            ("mod-log", 0, Some("11")),
        ]
    );
    let by_name = |name: &str| {
        request
            .channels
            .iter()
            .find(|c| c.name == name)
            .expect(name)
    };
    assert_eq!(by_name("general").rate_limit_per_user, Some(5));
    assert_eq!(by_name("Quiet room").user_limit, Some(4));
    assert_eq!(by_name("Quiet room").bitrate, Some(64_000));
    assert_eq!(by_name("welcome").bitrate, None);
    assert_eq!(
        by_name("welcome").topic.as_deref(),
        Some("Start here: who we are and how the rooms work.")
    );
    let forum = by_name("homework-help");
    assert_eq!(forum.available_tags.len(), 2);
    assert_eq!(forum.available_tags[1].moderated, Some(true));
    assert_eq!(
        forum
            .default_reaction_emoji
            .as_ref()
            .map(|e| e.emoji_name.as_str()),
        Some("\u{1F44D}")
    );
    assert_eq!(forum.default_forum_layout, Some(1));
    assert_eq!(by_name("general").default_forum_layout, None);

    // Overwrites: role ones only, with Fluxer's bits; the member one of #mod-log is gone.
    let log = by_name("mod-log");
    assert_eq!(
        log.permission_overwrites
            .iter()
            .map(|o| (o.id.as_str(), o.kind, o.allow.as_str(), o.deny.as_str()))
            .collect::<Vec<_>>(),
        [("0", 0, "0", "1024"), ("3", 0, "1024", "0")]
    );

    // Roles: in the document's order (the lowest first), `@everyone` first.
    let roles: Vec<(&str, &str)> = request
        .roles
        .iter()
        .map(|r| (r.id.as_str(), r.name.as_str()))
        .collect();
    assert_eq!(
        roles,
        [
            ("0", "@everyone"),
            ("1", "Member"),
            ("2", "Tutor"),
            ("3", "Moderator")
        ]
    );
    let tutor = &request.roles[2];
    assert_eq!(tutor.color, Some(15_844_367));
    assert_eq!((tutor.hoist, tutor.mentionable), (Some(true), Some(true)));

    // The preview: highest role first, the channel list's order, the counts.
    assert_eq!(
        plan.roles
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["Moderator", "Tutor", "Member"]
    );
    let listed: Vec<(&str, bool, bool)> = plan
        .channels
        .iter()
        .map(|c| (c.name.as_str(), c.nested, c.private))
        .collect();
    assert_eq!(
        listed,
        [
            ("off-topic", false, false),
            ("Information", false, false),
            ("welcome", true, false),
            ("announcements", true, false),
            ("Study rooms", false, false),
            ("general", true, false),
            ("homework-help", true, false),
            ("Quiet room", true, false),
            ("Lecture hall", true, false),
            ("Staff", false, true),
            ("mod-log", true, true),
        ]
    );
    assert_eq!(
        plan.counts.text(),
        "5 text channels, 1 forum channel, 2 voice channels, 3 categories, 3 roles"
    );
    assert_eq!(plan.expected_channels(), 11);
    assert_eq!(plan.expected_roles(), 4);

    // What is left out, and said so.
    let texts: Vec<String> = plan.left_out.iter().map(LeftOut::text).collect();
    assert_eq!(
        texts,
        [
            "1 channel of a type Fluxer doesn't have: #campus-directory",
            "1 stage channel will be created as voice channels",
            "Permissions Fluxer doesn't have: Use application commands, Manage events, \
             Create events, Send voice messages",
            "1 channel permission for single members",
        ]
    );
}

#[test]
fn permission_bits() {
    let fluxer = importable_permissions();
    // Every bit Fluxer and Discord share is kept, Fluxer's own two never.
    assert_ne!(fluxer & Permissions::ADMINISTRATOR.bits(), 0);
    assert_ne!(fluxer & Permissions::PIN_MESSAGES.bits(), 0);
    assert_ne!(fluxer & Permissions::SEND_MESSAGES_IN_THREADS.bits(), 0);
    assert_eq!(fluxer & Permissions::UPDATE_RTC_REGION.bits(), 0);
    assert_eq!(fluxer & Permissions::VIEW_CHANNEL_MEMBERS.bits(), 0);
    assert_ne!(fluxer & Permissions::SEND_POLLS.bits(), 0);
    for bit in [19, 31, 32, 33, 39, 41, 44, 46, 47, 48, 50, 55, 63] {
        assert_eq!(fluxer & (1 << bit), 0, "bit {bit}");
    }

    let template = json!({
        "name": "t",
        "serialized_source_guild": {
            "name": "s",
            "roles": [
                {"id": 0, "name": "@everyone", "permissions": u64::MAX.to_string()},
                {"id": 1, "name": "r", "permissions_new": ((1_u64 << 3) | (1 << 31)).to_string(), "permissions": "1"},
            ],
            "channels": [{"id": 1, "type": 0, "name": "c", "permission_overwrites": [
                {"id": 1, "type": 0, "allow": ((1_u64 << 10) | (1 << 53)).to_string(), "deny": (1_u64 << 50).to_string()},
            ]}],
        },
    });
    let plan = plan(&document(&template.to_string()));
    let roles = &plan.request.roles;
    assert_eq!(
        roles[0].permissions.as_deref(),
        Some(fluxer.to_string().as_str())
    );
    // `permissions_new` wins over `permissions`.
    assert_eq!(roles[1].permissions.as_deref(), Some("8"));
    let overwrite = &plan.request.channels[0].permission_overwrites[0];
    assert_eq!(
        (overwrite.allow.as_str(), overwrite.deny.as_str()),
        ("1024", "0")
    );
    let LeftOut::Permissions { names, unnamed } = plan
        .left_out
        .iter()
        .find(|entry| matches!(entry, LeftOut::Permissions { .. }))
        .expect("listed")
    else {
        unreachable!()
    };
    assert!(names.contains(&"Use application commands"));
    assert!(names.contains(&"Use external apps"));
    assert!(*unnamed > 0, "bits 53, 54, 55… have no Discord name");
}

#[test]
fn everyone_and_role_order() {
    // `@everyone` found by name when its id is not 0; without one, id 0 is it; overwrites on
    // `0` are always `@everyone`'s.
    let by_name = json!({"serialized_source_guild": {"name": "s", "channels": [
        {"id": 1, "type": 0, "permission_overwrites": [
            {"id": 0, "type": 0, "allow": "0", "deny": "1024"},
            {"id": 77, "type": 0, "allow": "0", "deny": "1024"},
        ]},
    ], "roles": [
        {"id": 9, "name": "top"},
        {"id": 5, "name": "@everyone", "permissions": "1024"},
        {"id": 3, "name": "bottom"},
    ]}});
    let plan = plan(&document(&by_name.to_string()));
    assert_eq!(
        plan.request
            .roles
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["top", "@everyone", "bottom"]
    );
    assert_eq!(plan.counts.roles, 2);
    assert_eq!(plan.expected_roles(), 3);
    assert_eq!(
        plan.roles
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["bottom", "top"]
    );
    let overwrites = &plan.request.channels[0].permission_overwrites;
    assert_eq!(overwrites.len(), 1, "only the overwrite of a known role");
    assert_eq!(overwrites[0].id, "0");
    assert!(plan.left_out.contains(&LeftOut::UnknownOverwrites(1)));

    // Without an `@everyone` entry, no role is renamed to it.
    let none = json!({"serialized_source_guild": {"name": "s", "channels": [], "roles": [
        {"id": 1, "name": "a"},
    ]}});
    let plan = flaxative_core::template_import::plan(&document(&none.to_string()));
    assert_eq!(plan.request.roles[0].name, "a");
    assert_eq!(plan.expected_roles(), 2);
}

#[test]
fn names_topics_and_slowmode_fit_the_server() {
    let long = "x".repeat(150);
    let emoji = "\u{1F600}".repeat(60);
    let template = json!({"serialized_source_guild": {"name": long, "roles": [
        {"id": 1, "name": emoji, "color": 0x1_000_000, "unicode_emoji": "x".repeat(70)},
    ], "channels": [
        {"id": 1, "type": 0, "name": long, "topic": "t".repeat(2000), "rate_limit_per_user": 99_999},
        {"id": 2, "type": 15, "name": "f", "topic": "t".repeat(5000), "rate_limit_per_user": -3},
        {"id": 3, "type": 0, "name": "", "topic": "", "position": -4},
    ]}});
    let plan = plan(&document(&template.to_string()));
    let request = &plan.request;
    assert_eq!(request.name.len(), 100);
    assert_eq!(plan.community_name.chars().count(), 100);
    // UTF-16 units, never half a character: 50 emoji are 100 units.
    assert_eq!(request.roles[0].name.chars().count(), 50);
    assert_eq!(request.roles[0].color, None);
    assert_eq!(request.roles[0].unicode_emoji, None);
    assert_eq!(request.channels[0].name.len(), 100);
    assert_eq!(
        request.channels[0].topic.as_ref().map(String::len),
        Some(1024)
    );
    assert_eq!(request.channels[0].rate_limit_per_user, Some(21_600));
    assert_eq!(
        request.channels[1].topic.as_ref().map(String::len),
        Some(4096)
    );
    assert_eq!(request.channels[1].rate_limit_per_user, None);
    assert_eq!(request.channels[2].topic, None);
    assert_eq!(request.channels[2].position, 0);
    for entry in [
        LeftOut::NamesShortened(2),
        LeftOut::TopicsShortened(2),
        LeftOut::SlowmodeLowered(1),
    ] {
        assert!(
            plan.left_out.contains(&entry),
            "{entry:?} in {:?}",
            plan.left_out
        );
    }
    assert_eq!(clip_utf16("a\u{1F600}b", 2), ("a".to_owned(), true));
    assert_eq!(
        clip_utf16("a\u{1F600}b", 3),
        ("a\u{1F600}".to_owned(), true)
    );
    assert_eq!(clip_utf16("abc", 3), ("abc".to_owned(), false));
}

// ---------------------------------------------------------------------------------------
// Hostile documents
// ---------------------------------------------------------------------------------------

/// A template made to hurt: thousands of channels with huge names, unknown and wrong types,
/// a parent cycle, repeated ids, roles past the limit, overwrites by the hundred.
fn hostile() -> Value {
    let long = "\u{1F600}".repeat(400);
    let channels: Vec<Value> = (0..2000_u64)
        .map(|index| {
            let kind = [4, 0, 2, 99, 13, 15, 16, 5][usize::try_from(index % 8).expect("small")];
            json!({
                "id": if index % 97 == 0 { 1 } else { index },
                "type": kind,
                "name": if index % 4 == 0 { json!(long) } else { json!(format!("c{index}")) },
                "position": if index % 2 == 0 { json!(-1) } else { json!(i64::MAX) },
                "parent_id": (index + 1) % 2000,
                "rate_limit_per_user": i64::MAX,
                "permission_overwrites": (0..(if index == 2 { 400 } else { 2 }))
                    .map(|role: u64| json!({"id": role, "type": role % 3, "allow": u64::MAX.to_string(), "deny": "x"}))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    let roles: Vec<Value> = (0..400_u64)
        .map(|index| json!({"id": index % 350, "name": long, "permissions": "99999999999999999999999"}))
        .collect();
    json!({"name": long, "serialized_source_guild": {"name": long, "roles": roles, "channels": channels, "system_channel_id": 1}})
}

#[test]
fn a_hostile_document_is_bounded_and_never_crashes() {
    let document = document(&hostile().to_string());
    let plan = plan(&document);
    let request = &plan.request;
    assert!(request.channels.len() <= 500);
    assert!(request.roles.len() <= 250);
    for channel in &request.channels {
        assert!(channel.name.encode_utf16().count() <= 100);
        assert!(channel.permission_overwrites.len() <= 250);
        assert!(channel.rate_limit_per_user.is_none_or(|s| s <= 21_600));
        assert!((0..=2_147_483_647).contains(&channel.position));
        assert!(matches!(channel.kind, 0 | 2 | 4 | 5 | 15 | 16));
        // A parent is always a category that is sent, and a category has none: no cycle.
        if let Some(parent) = &channel.parent_id {
            assert_ne!(channel.kind, 4);
            let parent = request
                .channels
                .iter()
                .find(|c| &c.id == parent)
                .expect("the parent is sent");
            assert_eq!(parent.kind, 4);
        }
    }
    let mut ids: Vec<&str> = request.channels.iter().map(|c| c.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), request.channels.len(), "each id once");
    let mut role_ids: Vec<&str> = request.roles.iter().map(|r| r.id.as_str()).collect();
    role_ids.sort_unstable();
    role_ids.dedup();
    assert_eq!(role_ids.len(), request.roles.len(), "each role id once");
    for role in &request.roles {
        assert!(role.name.encode_utf16().count() <= 100);
    }
    assert!(
        plan.left_out
            .iter()
            .any(|e| matches!(e, LeftOut::ChannelsOverLimit { .. }))
    );
    assert!(
        plan.left_out
            .iter()
            .any(|e| matches!(e, LeftOut::RolesOverLimit { .. }))
    );
    assert!(
        plan.left_out
            .iter()
            .any(|e| matches!(e, LeftOut::Unreadable(_)))
    );
    assert!(
        plan.left_out
            .iter()
            .any(|e| matches!(e, LeftOut::UnsupportedChannels { .. }))
    );
    for entry in &plan.left_out {
        assert!(entry.text().len() < 2000, "a bounded line: {entry:?}");
    }
    // The whole preview of it is bounded too.
    assert!(plan.channels.len() <= 500);
    assert!(plan.roles.len() <= 250);
}

#[test]
fn documents_of_any_shape_never_panic() {
    // Every value type in every place.
    let values = [
        json!(null),
        json!(true),
        json!(-1),
        json!(1.5),
        json!(u64::MAX),
        json!("x"),
        json!([]),
        json!({}),
        json!([null, 1, "a", {}]),
    ];
    for value in &values {
        for field in [
            "id",
            "type",
            "name",
            "topic",
            "position",
            "parent_id",
            "bitrate",
            "user_limit",
            "nsfw",
            "rate_limit_per_user",
            "permission_overwrites",
            "available_tags",
            "default_reaction_emoji",
            "flags",
        ] {
            let mut channel = json!({"id": 1, "type": 15});
            channel[field] = value.clone();
            let template = json!({"serialized_source_guild": {
                "name": value, "system_channel_id": value,
                "roles": [{"id": 0, "name": value, "permissions": value, "color": value}],
                "channels": [channel, {"id": 2, "type": 0, "parent_id": 1, "permission_overwrites": [{"id": value, "type": value, "allow": value, "deny": value}]}],
            }});
            let plan = plan(&document(&template.to_string()));
            let _ = plan.counts.text();
            let _ = plan.left_out.iter().map(LeftOut::text).count();
        }
    }
}

// ---------------------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------------------

fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: Value = serde_json::from_str(READY).expect("ready");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn add(action: AddGuildAction) -> CoreEvent {
    user(UserAction::AddGuild(action))
}

fn requests(effects: &[Effect]) -> Vec<(EffectId, ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req.clone())),
            _ => None,
        })
        .collect()
}

fn body(app: &App) -> AddGuildBody {
    add_guild(app).modal.expect("the modal is open").body
}

fn fetched(code: &str, outcome: Result<TemplateDocument, TemplateFetchError>) -> CoreEvent {
    CoreEvent::Api(ApiResult::TemplateFetched {
        code: TemplateCode::new(code).expect("code"),
        outcome: outcome.map(Box::new),
    })
}

/// The modal on the import's link view, with `link` typed.
fn typed(link: &str) -> App {
    let mut app = app();
    app.apply(add(AddGuildAction::Open(AddGuildStep::Landing)));
    app.apply(add(AddGuildAction::Open(AddGuildStep::Import)));
    app.apply(add(AddGuildAction::SetTemplateLink(link.to_owned())));
    app
}

/// The modal on the preview of the study group.
fn previewing() -> App {
    let mut app = typed("https://discord.new/flaxdemo");
    app.apply(add(AddGuildAction::FetchTemplate));
    app.apply(fetched("flaxdemo", Ok(study_group())));
    app
}

#[test]
fn nothing_is_asked_for_before_next_nor_for_a_bad_link() {
    let mut app = app();
    let effects = app.apply(add(AddGuildAction::Open(AddGuildStep::Import)));
    assert!(requests(&effects).is_empty());
    let AddGuildBody::ImportLink {
        text,
        label,
        placeholder,
        note,
        submit,
        ..
    } = body(&app)
    else {
        panic!("the link view")
    };
    assert_eq!(
        text,
        "Paste a Discord template link to import its structure into a new community."
    );
    assert_eq!(label, "Template link");
    assert_eq!(placeholder, "https://discord.new/abcd1234");
    assert_eq!(
        note,
        "Next asks Discord for this template's public outline once. Discord sees your IP \
         address, as any website does. No account data is sent. You'll see what will be \
         created before anything is."
    );
    assert!(!submit.enabled);

    for typed_text in ["https://discord.new/abc", "abc", "https://evil.example/x"] {
        let effects = app.apply(add(AddGuildAction::SetTemplateLink(typed_text.to_owned())));
        assert!(requests(&effects).is_empty(), "typing sends nothing");
    }
    let effects = app.apply(add(AddGuildAction::FetchTemplate));
    assert!(
        requests(&effects).is_empty(),
        "a refused link sends nothing"
    );
    let AddGuildBody::ImportLink { error, .. } = body(&app) else {
        panic!("still the link view")
    };
    assert_eq!(
        error.as_deref(),
        Some("Enter a valid Discord template URL or code.")
    );
}

#[test]
fn next_asks_once_for_the_code_only() {
    let mut app = typed("  https://discord.new/flaxdemo ");
    let effects = app.apply(add(AddGuildAction::FetchTemplate));
    let asked = requests(&effects);
    assert_eq!(asked.len(), 1);
    let ApiRequest::FetchTemplate { code } = &asked[0].1 else {
        panic!("{asked:?}")
    };
    assert_eq!(code.as_str(), "flaxdemo");
    let AddGuildBody::ImportLink {
        submit, submitting, ..
    } = body(&app)
    else {
        panic!("the link view")
    };
    assert!(submitting && !submit.enabled);
    // Pressing again while it is out sends nothing more.
    let effects = app.apply(add(AddGuildAction::FetchTemplate));
    assert!(requests(&effects).is_empty());
    // An answer for another code is not this lookup's.
    app.apply(fetched("other", Ok(study_group())));
    assert!(matches!(body(&app), AddGuildBody::ImportLink { .. }));
}

#[test]
fn the_preview_lists_what_will_be_made_and_what_will_not() {
    let app = previewing();
    let AddGuildBody::ImportPreview(preview) = body(&app) else {
        panic!("the preview")
    };
    assert_eq!(preview.template_name, "Study Group");
    assert_eq!(
        preview.stats,
        "5 text channels, 1 forum channel, 2 voice channels, 3 categories, 3 roles"
    );
    assert_eq!(preview.channels.len(), 11);
    assert_eq!(preview.roles.len(), 3);
    assert_eq!(
        preview.name, "Study Group",
        "the name starts as the source's"
    );
    assert_eq!(
        preview.left_out.last().map(String::as_str),
        Some("Templates hold no messages, members, emoji, stickers or server icon.")
    );
    assert!(preview.left_out[0].contains("#campus-directory"));
    assert!(preview.submit.enabled);
    assert_eq!(preview.submit.label, "Create community");
    assert!(!preview.submitting && preview.outcome.is_none() && preview.progress.is_none());
}

#[test]
fn lookup_failures_say_why_or_fall_back_to_pasting() {
    for (error, says) in [
        (
            TemplateFetchError::NotFound,
            "We couldn't find that Discord template. Check the link and try again.",
        ),
        (
            TemplateFetchError::TooLarge,
            "This Discord template is too large to import.",
        ),
        (
            TemplateFetchError::Unreadable,
            "This Discord template couldn't be read. It may use a format Fluxer doesn't support yet.",
        ),
    ] {
        let mut app = typed("flaxdemo");
        app.apply(add(AddGuildAction::FetchTemplate));
        app.apply(fetched("flaxdemo", Err(error)));
        let AddGuildBody::ImportLink {
            error: shown,
            submit,
            ..
        } = body(&app)
        else {
            panic!("the link view for {error:?}")
        };
        assert_eq!(shown.as_deref(), Some(says));
        assert!(submit.enabled, "it can be tried again");
    }
    for error in [TemplateFetchError::Network, TemplateFetchError::Status(503)] {
        let mut app = typed("flaxdemo");
        app.apply(add(AddGuildAction::FetchTemplate));
        app.apply(fetched("flaxdemo", Err(error)));
        let AddGuildBody::ImportPaste { text, open, .. } = body(&app) else {
            panic!("the paste view for {error:?}")
        };
        assert!(text.starts_with("Couldn't load the template automatically."));
        assert_eq!(open, "Open template document");
        // "Open template document" opens the template's own address, nothing else.
        let effects = app.apply(add(AddGuildAction::OpenTemplateDocument));
        let opened: Vec<String> = effects
            .iter()
            .filter_map(|e| match e {
                Effect::OpenUrl(url) => Some(url.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(
            opened,
            ["https://discord.com/api/v10/guilds/templates/flaxdemo"]
        );
        assert!(requests(&effects).is_empty());
    }
}

#[test]
fn a_rate_limit_holds_further_lookups_for_its_wait() {
    let mut app = typed("flaxdemo");
    app.apply(add(AddGuildAction::FetchTemplate));
    let effects = app.apply(fetched(
        "flaxdemo",
        Err(TemplateFetchError::RateLimited {
            retry_after_secs: Some(30),
        }),
    ));
    let timer = effects
        .iter()
        .find_map(|e| match e {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .expect("a wait");
    assert_eq!(timer.1, std::time::Duration::from_secs(30));
    let AddGuildBody::ImportLink { error, .. } = body(&app) else {
        panic!("the link view")
    };
    assert_eq!(
        error.as_deref(),
        Some("Discord is limiting template lookups right now. Try again in a moment.")
    );
    let effects = app.apply(add(AddGuildAction::FetchTemplate));
    assert!(requests(&effects).is_empty(), "held while waiting");
    // Closing and opening the modal again does not lift the wait.
    app.apply(add(AddGuildAction::Close));
    app.apply(add(AddGuildAction::Open(AddGuildStep::Import)));
    app.apply(add(AddGuildAction::SetTemplateLink("flaxdemo".to_owned())));
    let effects = app.apply(add(AddGuildAction::FetchTemplate));
    assert!(requests(&effects).is_empty(), "still held after reopening");
    app.apply(CoreEvent::Timer(timer.0));
    let effects = app.apply(add(AddGuildAction::FetchTemplate));
    assert_eq!(requests(&effects).len(), 1, "asked again after the wait");
}

#[test]
fn pasting_the_document_reaches_the_same_preview() {
    let mut app = typed("flaxdemo");
    app.apply(add(AddGuildAction::FetchTemplate));
    app.apply(fetched("flaxdemo", Err(TemplateFetchError::Network)));
    app.apply(add(AddGuildAction::SetTemplateDocument(
        "{not json".to_owned(),
    )));
    let AddGuildBody::ImportPaste { pasted, .. } = body(&app) else {
        panic!("paste")
    };
    assert_eq!(pasted.as_deref(), Some("9 characters pasted"));
    app.apply(add(AddGuildAction::ReadTemplateDocument));
    let AddGuildBody::ImportPaste { error, .. } = body(&app) else {
        panic!("paste")
    };
    assert_eq!(
        error.as_deref(),
        Some("Invalid JSON. Paste the full response from the link above.")
    );
    app.apply(add(AddGuildAction::SetTemplateDocument("{}".to_owned())));
    app.apply(add(AddGuildAction::ReadTemplateDocument));
    let AddGuildBody::ImportPaste { error, .. } = body(&app) else {
        panic!("paste")
    };
    assert!(
        error
            .expect("refused")
            .starts_with("This doesn't look like a valid template")
    );
    let effects = app.apply(add(AddGuildAction::SetTemplateDocument(
        STUDY_GROUP.to_owned(),
    )));
    assert!(requests(&effects).is_empty());
    let effects = app.apply(add(AddGuildAction::ReadTemplateDocument));
    assert!(
        requests(&effects).is_empty(),
        "a pasted document needs no lookup"
    );
    let AddGuildBody::ImportPreview(preview) = body(&app) else {
        panic!("the preview")
    };
    assert_eq!(preview.template_name, "Study Group");

    // Back goes one view at a time: the paste view, then the link view, then the landing.
    app.apply(add(AddGuildAction::Back));
    assert!(matches!(body(&app), AddGuildBody::ImportPaste { .. }));
    app.apply(add(AddGuildAction::Back));
    let AddGuildBody::ImportLink { value, .. } = body(&app) else {
        panic!("the link view")
    };
    assert_eq!(value, "flaxdemo", "the link is kept");
    app.apply(add(AddGuildAction::Back));
    assert!(matches!(body(&app), AddGuildBody::Landing { .. }));
}

fn guild_create(channels: usize, roles: usize) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(guild_data(
        NEW_GUILD, channels, roles,
    ))))
}

/// A guild `id` with `channels` channels and `roles` roles, as `READY` or `GUILD_CREATE`
/// carries it.
fn guild_data(id: Snowflake, channels: usize, roles: usize) -> GuildReadyData {
    let mut guild: Guild = serde_json::from_str(GUILD).expect("guild");
    guild.id = id;
    GuildReadyData {
        id,
        properties: Some(guild),
        channels: (0..channels)
            .map(|index| {
                serde_json::from_value::<Channel>(json!({
                    "id": (id.0 + 1 + index as u64).to_string(),
                    "guild_id": id.0.to_string(),
                    "type": 0,
                    "name": format!("c{index}"),
                    "position": index,
                }))
                .expect("channel")
            })
            .collect(),
        roles: (0..roles)
            .map(|index| {
                serde_json::from_value::<Role>(json!({
                    "id": (id.0 + 1000 + index as u64).to_string(),
                    "name": format!("r{index}"),
                    "color": 0,
                    "position": index,
                    "permissions": "0",
                    "hoist": false,
                    "mentionable": false,
                }))
                .expect("role")
            })
            .collect(),
        ..serde_json::from_value(json!({"id": id.0.to_string()})).expect("guild data")
    }
}

/// Presses "Create community" and returns the one request.
fn create(app: &mut App) -> (EffectId, Option<String>, usize) {
    let effects = app.apply(add(AddGuildAction::Create));
    let asked = requests(&effects);
    assert_eq!(asked.len(), 1, "one request: {asked:?}");
    let (id, ApiRequest::CreateGuild { name, template, .. }) = asked[0].clone() else {
        panic!("{asked:?}")
    };
    let template = template.expect("the template rides along");
    (id, Some(name), template.channels.len())
}

#[test]
fn create_sends_one_request_and_opens_the_community_once_it_holds_everything() {
    let mut app = previewing();
    app.apply(add(AddGuildAction::SetName("My study group".to_owned())));
    let (_, name, channels) = create(&mut app);
    assert_eq!(name.as_deref(), Some("My study group"));
    assert_eq!(channels, 11);
    let AddGuildBody::ImportPreview(preview) = body(&app) else {
        panic!("still the preview")
    };
    assert!(preview.submitting && !preview.submit.enabled);
    assert_eq!(
        preview.progress.as_deref(),
        Some("Creating the community and everything in it…")
    );
    // Nothing more leaves while it is out, Back included.
    assert!(requests(&app.apply(add(AddGuildAction::Create))).is_empty());
    app.apply(add(AddGuildAction::Back));
    assert!(matches!(body(&app), AddGuildBody::ImportPreview(_)));

    let guild: Guild = serde_json::from_str(GUILD).expect("guild");
    app.apply(CoreEvent::Api(ApiResult::GuildCreated(Box::new(guild))));
    assert!(
        add_guild(&app).modal.is_some(),
        "open until its GUILD_CREATE"
    );
    // Waiting for it: nothing is sent again, Back stays.
    assert!(requests(&app.apply(add(AddGuildAction::Create))).is_empty());
    app.apply(add(AddGuildAction::Back));
    assert!(matches!(body(&app), AddGuildBody::ImportPreview(_)));
    app.apply(guild_create(11, 4));
    assert!(
        add_guild(&app).modal.is_none(),
        "it holds everything: opened"
    );
    assert_eq!(app.ui.selected_guild, Some(NEW_GUILD));
}

#[test]
fn a_community_that_holds_less_says_so() {
    let mut app = previewing();
    create(&mut app);
    // The GUILD_CREATE comes first this time.
    app.apply(guild_create(5, 2));
    let guild: Guild = serde_json::from_str(GUILD).expect("guild");
    app.apply(CoreEvent::Api(ApiResult::GuildCreated(Box::new(guild))));
    let AddGuildBody::ImportPreview(preview) = body(&app) else {
        panic!("the preview with its outcome")
    };
    assert_eq!(
        preview.outcome.as_deref(),
        Some(
            "The community was created, but not everything in the template is in it: 5 of 11 \
             channels and 2 of 4 roles (@everyone included)."
        )
    );
    assert_eq!(preview.open_created.as_deref(), Some("Go to community"));
    assert!(
        !preview.submit.enabled,
        "not sent again over a partial community"
    );
    assert!(requests(&app.apply(add(AddGuildAction::Create))).is_empty());
    app.apply(add(AddGuildAction::OpenCreated));
    assert!(add_guild(&app).modal.is_none());
    assert_eq!(app.ui.selected_guild, Some(NEW_GUILD));
}

#[test]
fn a_failure_halfway_says_what_exists() {
    // Refused: the server builds everything in that one request, so nothing exists.
    let mut app = previewing();
    let (id, ..) = create(&mut app);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("GUILD_TEMPLATE_INVALID".to_owned()),
            message: "The template is invalid".to_owned(),
        },
    });
    let AddGuildBody::ImportPreview(preview) = body(&app) else {
        panic!("the preview")
    };
    assert_eq!(
        preview.outcome.as_deref(),
        Some(
            "The community wasn't created: The template is invalid. Nothing was created, so you \
             can try again."
        )
    );
    assert!(!preview.submitting);
    assert!(preview.open_created.is_none());
    // Back clears the outcome; it can be sent again from the preview.
    app.apply(add(AddGuildAction::Back));
    assert!(matches!(body(&app), AddGuildBody::ImportLink { .. }));

    // No answer: it may exist, and the view says to look before trying again.
    let mut app = previewing();
    let (id, ..) = create(&mut app);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("timed out".to_owned()),
    });
    let AddGuildBody::ImportPreview(preview) = body(&app) else {
        panic!("the preview")
    };
    assert_eq!(
        preview.outcome.as_deref(),
        Some(
            "The server didn't answer, so the community may or may not have been created. Check \
             your community list before trying again."
        )
    );
    assert!(!preview.submit.enabled);
}

#[test]
fn the_plain_create_form_is_unchanged() {
    let mut app = app();
    app.apply(add(AddGuildAction::Open(AddGuildStep::Create)));
    app.apply(add(AddGuildAction::SetName("Plain".to_owned())));
    let effects = app.apply(add(AddGuildAction::Create));
    let asked = requests(&effects);
    assert!(matches!(
        &asked[0].1,
        ApiRequest::CreateGuild { template: None, .. }
    ));
}

// ---------------------------------------------------------------------------------------
// Review round (#1533): the check of the new community never gets stuck
// ---------------------------------------------------------------------------------------

/// Another community of the user's, not the new one.
const OTHER_GUILD: Snowflake = Snowflake(1_533_494_601_170_999_999);

fn created(app: &mut App) {
    let guild: Guild = serde_json::from_str(GUILD).expect("guild");
    app.apply(CoreEvent::Api(ApiResult::GuildCreated(Box::new(guild))));
}

fn plain_create_body(app: &mut App) -> AddGuildBody {
    app.apply(add(AddGuildAction::Close));
    app.apply(add(AddGuildAction::Open(AddGuildStep::Create)));
    app.apply(add(AddGuildAction::SetName("Plain".to_owned())));
    body(app)
}

#[test]
fn another_guild_create_before_the_answer_does_not_lose_the_check() {
    let mut app = previewing();
    create(&mut app);
    app.apply(guild_create(11, 4));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        guild_data(OTHER_GUILD, 1, 1),
    ))));
    created(&mut app);
    assert!(
        add_guild(&app).modal.is_none(),
        "checked from what was seen: opened"
    );
    assert_eq!(app.ui.selected_guild, Some(NEW_GUILD));
}

#[test]
fn a_new_ready_settles_the_check() {
    let mut app = previewing();
    create(&mut app);
    created(&mut app);
    assert!(add_guild(&app).modal.is_some());
    // The gateway identified again: the new community comes in READY, no GUILD_CREATE.
    let frame: Value = serde_json::from_str(READY).expect("ready");
    let mut ready: ReadyPayload =
        serde_json::from_value(frame["d"].clone()).expect("ready payload");
    ready.guilds.push(guild_data(NEW_GUILD, 11, 4));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    assert!(add_guild(&app).modal.is_none(), "settled from READY");
    assert_eq!(app.ui.selected_guild, Some(NEW_GUILD));
    // Creating works again.
    let AddGuildBody::Create {
        submit, submitting, ..
    } = plain_create_body(&mut app)
    else {
        panic!("the create form")
    };
    assert!(submit.enabled && !submitting);
}

#[test]
fn the_check_times_out_and_opens_the_community_with_a_note() {
    let mut app = previewing();
    create(&mut app);
    let guild: Guild = serde_json::from_str(GUILD).expect("guild");
    let effects = app.apply(CoreEvent::Api(ApiResult::GuildCreated(Box::new(guild))));
    let timer = effects
        .iter()
        .find_map(|e| match e {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .expect("a deadline for the check");
    assert!(timer.1 <= std::time::Duration::from_secs(30));
    // While it waits, the plain form shows it is busy and sends nothing.
    let AddGuildBody::Create {
        submit, submitting, ..
    } = plain_create_body(&mut app)
    else {
        panic!("the create form")
    };
    assert!(submitting && !submit.enabled);
    assert!(requests(&app.apply(add(AddGuildAction::Create))).is_empty());
    app.apply(CoreEvent::Timer(timer.0));
    assert_eq!(
        app.ui.selected_guild,
        Some(NEW_GUILD),
        "opened all the same"
    );
    assert_eq!(
        app.invites.toast.as_deref(),
        Some(
            "The community was created, but Flaxative couldn't check that everything in the \
             template is in it."
        )
    );
    // The form the user opened meanwhile stays open, and works again.
    let AddGuildBody::Create {
        submit, submitting, ..
    } = body(&app)
    else {
        panic!("the user's create form is still open")
    };
    assert!(submit.enabled && !submitting);
}

#[test]
fn a_check_that_settles_later_leaves_another_open_modal_alone() {
    let mut app = previewing();
    create(&mut app);
    created(&mut app);
    app.apply(add(AddGuildAction::Close));
    app.apply(add(AddGuildAction::Open(AddGuildStep::Join)));
    app.apply(guild_create(11, 4));
    assert!(
        matches!(body(&app), AddGuildBody::Join { .. }),
        "the join view the user opened stays"
    );
}

#[test]
fn emoji_fields_keep_only_a_single_emoji_and_names_fit_in_utf16() {
    let template = json!({"serialized_source_guild": {
        "name": "\u{1F600}".repeat(60),
        "roles": [
            {"id": 1, "name": "a", "unicode_emoji": "\u{1F4DA}"},
            {"id": 2, "name": "b", "unicode_emoji": "\u{1F4DA}\u{1F4DA}"},
            {"id": 3, "name": "c", "unicode_emoji": "smile"},
            {"id": 4, "name": "d", "unicode_emoji": "\u{1F44D}\u{1F3FD}"},
            {"id": 5, "name": "e", "unicode_emoji": "\u{1F1EB}"},
            {"id": 6, "name": "f", "unicode_emoji": "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"},
            {"id": 7, "name": "g", "unicode_emoji": "\u{1F600}".repeat(40)},
        ],
        "channels": [{
            "id": 1, "type": 15, "name": "f",
            "default_reaction_emoji": {"emoji_name": "\u{1F44D}\u{1F44D}"},
            "available_tags": [
                {"name": "ok", "emoji_name": "\u{2705}"},
                {"name": "two", "emoji_name": "\u{2705}\u{2705}"},
                {"name": "long", "emoji_name": "\u{1F600}".repeat(40)},
            ],
        }, {
            "id": 2, "type": 15, "name": "g",
            "default_reaction_emoji": {"emoji_name": "\u{1F44D}"},
        }],
    }});
    let plan = plan(&document(&template.to_string()));
    let emoji: Vec<Option<&str>> = plan
        .request
        .roles
        .iter()
        .map(|role| role.unicode_emoji.as_deref())
        .collect();
    assert_eq!(
        emoji,
        [
            Some("\u{1F4DA}"),
            None,
            None,
            Some("\u{1F44D}\u{1F3FD}"),
            Some("\u{1F1EB}"),
            Some("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}"),
            None,
        ]
    );
    let forum = &plan.request.channels[0];
    assert_eq!(forum.default_reaction_emoji, None);
    assert_eq!(
        forum
            .available_tags
            .iter()
            .map(|tag| tag.emoji_name.as_deref())
            .collect::<Vec<_>>(),
        [Some("\u{2705}"), None, None]
    );
    assert_eq!(
        plan.request.channels[1]
            .default_reaction_emoji
            .as_ref()
            .map(|e| e.emoji_name.as_str()),
        Some("\u{1F44D}")
    );
    // The community's name is cut as the server counts: 100 UTF-16 units.
    assert!(plan.community_name.encode_utf16().count() <= 100);
    assert_eq!(plan.community_name.chars().count(), 50);
}

#[test]
fn a_rate_limit_answered_after_the_modal_closed_still_holds_lookups() {
    for reopen_before_answer in [false, true] {
        let mut app = typed("flaxdemo");
        app.apply(add(AddGuildAction::FetchTemplate));
        app.apply(add(AddGuildAction::Close));
        if reopen_before_answer {
            app.apply(add(AddGuildAction::Open(AddGuildStep::Import)));
        }
        let effects = app.apply(fetched(
            "flaxdemo",
            Err(TemplateFetchError::RateLimited {
                retry_after_secs: Some(20),
            }),
        ));
        assert!(
            effects.iter().any(|e| matches!(e, Effect::Schedule { .. })),
            "the wait starts (reopened before the answer: {reopen_before_answer})"
        );
        app.apply(add(AddGuildAction::Open(AddGuildStep::Import)));
        app.apply(add(AddGuildAction::SetTemplateLink("flaxdemo".to_owned())));
        let effects = app.apply(add(AddGuildAction::FetchTemplate));
        assert!(requests(&effects).is_empty(), "held after reopening");
    }
}

// ---------------------------------------------------------------------------------------
// Powerful permissions for everyone
// ---------------------------------------------------------------------------------------

/// A template whose `@everyone` may administer, ban (through a channel overwrite) and whose
/// "Staff" role is an administrator.
fn dangerous() -> TemplateDocument {
    let admin = Permissions::ADMINISTRATOR.bits();
    let roles = Permissions::MANAGE_ROLES.bits();
    let ban = Permissions::BAN_MEMBERS.bits();
    let view = Permissions::VIEW_CHANNEL.bits();
    document(
        &json!({"name": "Open house", "serialized_source_guild": {"name": "Open house",
        "roles": [
            {"id": 0, "name": "@everyone", "permissions": (admin | roles | view).to_string()},
            {"id": 1, "name": "Staff", "permissions": admin.to_string()},
            {"id": 2, "name": "Helpers", "permissions": ban.to_string()},
        ],
        "channels": [
            {"id": 1, "type": 0, "name": "lobby", "permission_overwrites": [
                {"id": 0, "type": 0, "allow": (ban | view).to_string(), "deny": "0"},
                {"id": 2, "type": 0, "allow": ban.to_string(), "deny": "0"},
            ]},
        ]}})
        .to_string(),
    )
}

#[test]
fn powerful_permissions_for_everyone_are_named_and_removed_by_default() {
    let plan = plan(&dangerous());
    assert_eq!(
        plan.everyone_powers,
        ["Administrator", "Manage roles", "Ban members"]
    );
    assert_eq!(plan.administrator_roles, ["Staff"]);
    let admin = Permissions::ADMINISTRATOR.bits();
    let ban = Permissions::BAN_MEMBERS.bits();
    let view = Permissions::VIEW_CHANNEL.bits();
    let roles_bit = Permissions::MANAGE_ROLES.bits();

    // Removed: from @everyone's role and its overwrites only.
    let safe = plan.request_for(true);
    assert_eq!(
        safe.roles[0].permissions.as_deref(),
        Some(view.to_string().as_str())
    );
    assert_eq!(
        safe.roles[1].permissions.as_deref(),
        Some(admin.to_string().as_str())
    );
    assert_eq!(
        safe.roles[2].permissions.as_deref(),
        Some(ban.to_string().as_str())
    );
    let overwrites = &safe.channels[0].permission_overwrites;
    assert_eq!(overwrites[0].allow, view.to_string());
    assert_eq!(overwrites[1].allow, ban.to_string());
    // Kept when the user unticks the box.
    let as_is = plan.request_for(false);
    assert_eq!(
        as_is.roles[0].permissions.as_deref(),
        Some((admin | roles_bit | view).to_string().as_str())
    );
    assert_eq!(
        as_is.channels[0].permission_overwrites[0].allow,
        (ban | view).to_string()
    );

    // A plain template has neither.
    let plain = flaxative_core::template_import::plan(&study_group());
    assert!(plain.everyone_powers.is_empty());
    assert!(plain.administrator_roles.is_empty());
}

#[test]
fn the_preview_warns_and_the_box_decides_what_is_sent() {
    let mut app = typed("flaxdanger");
    app.apply(add(AddGuildAction::FetchTemplate));
    app.apply(fetched("flaxdanger", Ok(dangerous())));
    let AddGuildBody::ImportPreview(preview) = body(&app) else {
        panic!("the preview")
    };
    let warning = preview.warning.expect("a warning");
    assert_eq!(
        warning.text,
        "Everyone who joins will have: Administrator, Manage roles, Ban members"
    );
    assert_eq!(warning.strip_label, "Remove these from @everyone");
    assert!(warning.strip, "on by default");
    assert_eq!(
        preview.administrators.as_deref(),
        Some("Roles with Administrator: Staff")
    );
    let sent = |app: &mut App| {
        let effects = app.apply(add(AddGuildAction::Create));
        let (id, ApiRequest::CreateGuild { template, .. }) = requests(&effects)[0].clone() else {
            panic!("create")
        };
        (id, template.expect("template"))
    };
    let (id, template) = sent(&mut app);
    assert_eq!(
        template.roles[0].permissions.as_deref(),
        Some(Permissions::VIEW_CHANNEL.bits().to_string().as_str())
    );
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: None,
            message: "no".to_owned(),
        },
    });
    // Back to the preview, the box unticked: sent as the template has it.
    app.apply(add(AddGuildAction::Back));
    app.apply(add(AddGuildAction::FetchTemplate));
    app.apply(fetched("flaxdanger", Ok(dangerous())));
    app.apply(add(AddGuildAction::SetStripPowers(false)));
    let AddGuildBody::ImportPreview(preview) = body(&app) else {
        panic!("the preview")
    };
    assert!(!preview.warning.expect("still warned").strip);
    let (_, template) = sent(&mut app);
    assert_ne!(
        template.roles[0].permissions.as_deref(),
        Some(Permissions::VIEW_CHANNEL.bits().to_string().as_str())
    );
}

#[test]
fn unreadable_permission_values_are_counted_as_left_out() {
    let template = json!({"serialized_source_guild": {"name": "s",
        "roles": [
            {"id": 0, "name": "@everyone", "permissions": "lots"},
            {"id": 1, "name": "a", "permissions": "99999999999999999999999"},
            {"id": 2, "name": "b"},
            {"id": 3, "name": "c", "permissions": "8"},
        ],
        "channels": [{"id": 1, "type": 0, "name": "x", "permission_overwrites": [
            {"id": 3, "type": 0, "allow": "x", "deny": "1024"},
            {"id": 1, "type": 0, "allow": "8", "deny": [1]},
        ]}],
    }});
    let plan = plan(&document(&template.to_string()));
    assert!(
        plan.left_out.contains(&LeftOut::UnreadablePermissions(4)),
        "{:?}",
        plan.left_out
    );
    assert_eq!(
        LeftOut::UnreadablePermissions(4).text(),
        "4 permission values that couldn't be read (read as none)"
    );
    // A role without permissions is not one of them.
    let none = json!({"serialized_source_guild": {"name": "s",
        "roles": [{"id": 2, "name": "b"}], "channels": []}});
    let plan = flaxative_core::template_import::plan(&document(&none.to_string()));
    assert!(
        !plan
            .left_out
            .iter()
            .any(|entry| matches!(entry, LeftOut::UnreadablePermissions(_)))
    );
}

#[test]
fn the_pasted_length_is_counted_once_when_set() {
    let mut app = typed("flaxdemo");
    app.apply(add(AddGuildAction::FetchTemplate));
    app.apply(fetched("flaxdemo", Err(TemplateFetchError::Network)));
    app.apply(add(AddGuildAction::SetTemplateDocument("é".repeat(1234))));
    let paste = app
        .invites
        .add_guild
        .as_ref()
        .and_then(|add_guild| add_guild.import.paste.as_ref())
        .expect("the paste fallback");
    assert_eq!(paste.chars, 1234);
    let AddGuildBody::ImportPaste { pasted, .. } = body(&app) else {
        panic!("paste")
    };
    assert_eq!(pasted.as_deref(), Some("1,234 characters pasted"));
}
