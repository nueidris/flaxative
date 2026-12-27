//! The permission lists of the role editor and the overrides editor, their search, and why a
//! switch is disabled (Server administration plan, Task 10; spec §3.4, §3.7, §6.2
//! "Permission switches").
//!
//! The lists are the original's `generatePermissionSpec` and `generateChannelPermissionSpecs`
//! (`feat/permissions/utils/PermissionUtils.ts:261-494`) with the labels of
//! `feat/permissions/utils/PermissionLabelDescriptors.ts`; the search is the `matchSorter`
//! call of `GT/GuildRolesTab.tsx` and `CT/ChannelPermissionsTab.tsx`; the disabled reasons
//! are their `getPermissionDisabledReason` and `wouldRemoveOwnPermission`.

use flaxative_core::admin::TriState;
use flaxative_core::admin::perm_spec::{
    self, DisabledReason, PermissionGroup, PermissionScope, SwitchState,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use fluxer_proto::{
    GatewayEvent, GuildReadyData, LoginResponse, PermissionOverwrite, Permissions, ReadyPayload,
    Role, Snowflake, Timestamp, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user (Charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test guild.
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// Its owner when the user is not.
const OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);

/// The user's highest role, position 2.
const ACTOR_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// Position 3.
const ABOVE: Snowflake = Snowflake(1_533_500_000_000_000_003);
/// Position 1.
const BELOW: Snowflake = Snowflake(1_533_771_692_336_222_211);

/// Channels, one per type.
const C_TEXT: Snowflake = Snowflake(1_533_700_000_000_000_000);
const C_ANNOUNCEMENT: Snowflake = Snowflake(1_533_700_000_000_000_005);
const C_LINK: Snowflake = Snowflake(1_533_700_000_000_000_998);
const C_VOICE: Snowflake = Snowflake(1_533_700_000_000_000_002);
const C_CATEGORY: Snowflake = Snowflake(1_533_700_000_000_000_004);
const C_FORUM: Snowflake = Snowflake(1_533_700_000_000_000_015);
const C_MEDIA: Snowflake = Snowflake(1_533_700_000_000_000_016);
/// A text channel whose overrides give the user's role ATTACH_FILES and SEND_MESSAGES, the
/// user SEND_TTS_MESSAGES, and @everyone ADD_REACTIONS.
const C_OVERRIDES: Snowflake = Snowflake(1_533_700_000_000_000_100);

const NOW: &str = "2026-11-15T12:00:00.000Z";

const COMMUNITY_WIDE: &str = "Community-wide";
const CHANNEL_ACCESS: &str = "Channel access";
const MESSAGES_MEDIA: &str = "Messages & media";
const MODERATION: &str = "Moderation";
const AUDIO_VIDEO: &str = "Audio & video";
const CHANNEL_MANAGEMENT: &str = "Channel management";

const THREAD_BITS: [Permissions; 4] = [
    Permissions::CREATE_PUBLIC_THREADS,
    Permissions::CREATE_PRIVATE_THREADS,
    Permissions::SEND_MESSAGES_IN_THREADS,
    Permissions::MANAGE_THREADS,
];

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

/// A store that is logged in and has received `READY`.
fn ready_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.notif_settings.set_clock(Clock::Fixed(at(NOW)));
    let ready: ReadyPayload = serde_json::from_value(frame(READY)).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn role(id: Snowflake, position: i32, permissions: Permissions) -> Value {
    json!({
        "id": id.0.to_string(),
        "name": format!("role-{}", id.0 % 1000),
        "color": 0,
        "position": position,
        "hoist_position": null,
        "permissions": permissions.bits().to_string(),
        "hoist": false,
        "mentionable": false,
        "icon": null,
        "unicode_emoji": null
    })
}

fn member(id: Snowflake, roles: &[Snowflake]) -> Value {
    json!({
        "user": {
            "id": id.0.to_string(),
            "username": format!("user{}", id.0 % 1000),
            "discriminator": "0000",
            "global_name": null,
            "avatar": null,
            "avatar_color": null,
            "bot": false,
            "system": false,
            "flags": 0
        },
        "nick": null,
        "avatar": null,
        "roles": roles.iter().map(|role| role.0.to_string()).collect::<Vec<_>>(),
        "joined_at": "2026-10-02T18:04:11.000Z",
        "mute": false,
        "deaf": false,
        "communication_disabled_until": null
    })
}

fn channel(id: Snowflake, kind: u16, overwrites: Value) -> Value {
    json!({
        "id": id.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": format!("channel-{}", id.0 % 1000),
        "topic": null,
        "type": kind,
        "position": 0,
        "parent_id": null,
        "last_message_id": null,
        "permission_overwrites": overwrites,
        "nsfw": false,
        "rate_limit_per_user": 0
    })
}

fn overwrite(id: Snowflake, kind: u8, allow: Permissions, deny: Permissions) -> Value {
    json!({
        "id": id.0.to_string(),
        "type": kind,
        "allow": allow.bits().to_string(),
        "deny": deny.bits().to_string()
    })
}

/// Who the user is in the test guild and what its roles hold.
#[derive(Clone, Debug)]
struct Setup {
    /// The user owns the guild.
    owner: bool,
    /// The roles the user holds.
    my_roles: Vec<Snowflake>,
    /// @everyone's permissions.
    everyone: Permissions,
    /// [`ACTOR_ROLE`]'s permissions.
    actor: Permissions,
    /// [`BELOW`]'s permissions.
    below: Permissions,
    /// Whether the guild's snapshot carries `threads`.
    threads: bool,
}

impl Setup {
    /// The user holds [`ACTOR_ROLE`] with `actor`; nothing else holds anything.
    fn member(actor: Permissions) -> Self {
        Self {
            owner: false,
            my_roles: vec![ACTOR_ROLE],
            everyone: Permissions::empty(),
            actor,
            below: Permissions::empty(),
            threads: false,
        }
    }

    fn owner() -> Self {
        Self {
            owner: true,
            my_roles: Vec::new(),
            ..Self::member(Permissions::empty())
        }
    }

    fn snapshot(&self) -> GuildReadyData {
        let owner = if self.owner { ME } else { OWNER };
        let mut snapshot = json!({
            "id": GUILD.0.to_string(),
            "properties": {
                "id": GUILD.0.to_string(),
                "name": "Forked",
                "icon": null,
                "banner": null,
                "owner_id": owner.0.to_string(),
                "system_channel_id": null,
                "system_channel_flags": 0,
                "afk_channel_id": null,
                "afk_timeout": 300,
                "features": [],
                "verification_level": 0,
                "mfa_level": 0,
                "explicit_content_filter": 0,
                "default_message_notifications": 0
            },
            "roles": [
                role(GUILD, 0, self.everyone),
                role(ACTOR_ROLE, 2, self.actor),
                role(ABOVE, 3, Permissions::empty()),
                role(BELOW, 1, self.below),
            ],
            "members": [
                member(ME, &self.my_roles),
                member(OWNER, &[]),
            ],
            "channels": [
                channel(C_TEXT, 0, json!([])),
                channel(C_ANNOUNCEMENT, 5, json!([])),
                channel(C_LINK, 998, json!([])),
                channel(C_VOICE, 2, json!([])),
                channel(C_CATEGORY, 4, json!([])),
                channel(C_FORUM, 15, json!([])),
                channel(C_MEDIA, 16, json!([])),
                channel(C_OVERRIDES, 0, json!([
                    overwrite(
                        ACTOR_ROLE,
                        0,
                        Permissions::ATTACH_FILES | Permissions::SEND_MESSAGES,
                        Permissions::empty(),
                    ),
                    overwrite(ME, 1, Permissions::SEND_TTS_MESSAGES, Permissions::empty()),
                    overwrite(GUILD, 0, Permissions::ADD_REACTIONS, Permissions::EMBED_LINKS),
                ])),
            ],
            "member_count": 2
        });
        if self.threads {
            snapshot["threads"] = json!([]);
        }
        serde_json::from_value(snapshot).expect("guild snapshot")
    }

    fn app(&self) -> App {
        let mut app = ready_app();
        app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
            self.snapshot(),
        ))));
        app
    }
}

fn titles(groups: &[PermissionGroup]) -> Vec<&'static str> {
    groups.iter().map(|group| group.title).collect()
}

fn flags(group: &PermissionGroup) -> Vec<Permissions> {
    group.permissions.iter().map(|row| row.permission).collect()
}

fn group<'a>(groups: &'a [PermissionGroup], title: &str) -> &'a PermissionGroup {
    groups
        .iter()
        .find(|group| group.title == title)
        .unwrap_or_else(|| panic!("no group {title}"))
}

fn guild_role(app: &App, id: Snowflake) -> Role {
    app.guilds.by_id[&GUILD].roles[&id].clone()
}

fn server_overwrite(app: &App, channel_id: Snowflake, id: Snowflake) -> PermissionOverwrite {
    app.channels.by_id[&channel_id]
        .permission_overwrites
        .iter()
        .find(|overwrite| overwrite.id == id)
        .cloned()
        .expect("overwrite")
}

fn neutral(id: Snowflake, kind: u8) -> PermissionOverwrite {
    PermissionOverwrite {
        id,
        kind,
        allow: Permissions::empty(),
        deny: Permissions::empty(),
    }
}

const GUILD_COMMUNITY_WIDE: [Permissions; 13] = [
    Permissions::ADMINISTRATOR,
    Permissions::VIEW_AUDIT_LOG,
    Permissions::MANAGE_GUILD,
    Permissions::MANAGE_ROLES,
    Permissions::MANAGE_CHANNELS,
    Permissions::KICK_MEMBERS,
    Permissions::BAN_MEMBERS,
    Permissions::CREATE_INSTANT_INVITE,
    Permissions::CHANGE_NICKNAME,
    Permissions::MANAGE_NICKNAMES,
    Permissions::CREATE_EXPRESSIONS,
    Permissions::MANAGE_EXPRESSIONS,
    Permissions::MANAGE_WEBHOOKS,
];

const GUILD_MESSAGES: [Permissions; 14] = [
    Permissions::SEND_MESSAGES,
    Permissions::SEND_TTS_MESSAGES,
    Permissions::MANAGE_MESSAGES,
    Permissions::PIN_MESSAGES,
    Permissions::EMBED_LINKS,
    Permissions::ATTACH_FILES,
    Permissions::READ_MESSAGE_HISTORY,
    Permissions::MENTION_EVERYONE,
    Permissions::USE_EXTERNAL_EMOJIS,
    Permissions::USE_EXTERNAL_STICKERS,
    Permissions::ADD_REACTIONS,
    Permissions::SEND_POLLS,
    Permissions::SEE_VOTES_ON_ANONYMOUS_POLLS,
    Permissions::BYPASS_SLOWMODE,
];

const AUDIO: [Permissions; 11] = [
    Permissions::CONNECT,
    Permissions::SPEAK,
    Permissions::STREAM,
    Permissions::USE_VAD,
    Permissions::PRIORITY_SPEAKER,
    Permissions::USE_SOUNDBOARD,
    Permissions::USE_EXTERNAL_SOUNDS,
    Permissions::MUTE_MEMBERS,
    Permissions::DEAFEN_MEMBERS,
    Permissions::MOVE_MEMBERS,
    Permissions::UPDATE_RTC_REGION,
];

/// The channel "Messages & media" group: the guild's without SEND_TTS_MESSAGES.
fn channel_messages() -> Vec<Permissions> {
    GUILD_MESSAGES
        .into_iter()
        .filter(|flag| *flag != Permissions::SEND_TTS_MESSAGES)
        .collect()
}

#[test]
fn guild_groups_and_order() {
    let app = Setup::owner().app();
    let groups = perm_spec::guild(&app, GUILD);
    assert_eq!(
        titles(&groups),
        [
            COMMUNITY_WIDE,
            CHANNEL_ACCESS,
            MESSAGES_MEDIA,
            MODERATION,
            AUDIO_VIDEO
        ]
    );
    assert_eq!(flags(&groups[0]), GUILD_COMMUNITY_WIDE);
    assert_eq!(
        flags(&groups[1]),
        [Permissions::VIEW_CHANNEL, Permissions::VIEW_CHANNEL_MEMBERS]
    );
    assert_eq!(flags(&groups[2]), GUILD_MESSAGES);
    assert_eq!(flags(&groups[3]), [Permissions::MODERATE_MEMBERS]);
    assert_eq!(flags(&groups[4]), AUDIO);

    // The original's labels, at community scope.
    let admin = &groups[0].permissions[0];
    assert_eq!(admin.title, "Administrator");
    assert_eq!(
        admin.description,
        "Grants all permissions and bypasses channel restrictions. Highly sensitive."
    );
    let manage_roles = &groups[0].permissions[3];
    assert_eq!(manage_roles.title, "Manage roles");
    assert_eq!(
        manage_roles.description,
        "Create, edit, or delete roles below your highest role. Also allows editing channel permission overwrites."
    );
    let mention = &groups[2].permissions[7];
    assert_eq!(mention.title, "Use @everyone/@here and @roles");
    assert_eq!(
        mention.description,
        "Mention everyone or any role (even if the role isn't set to be mentionable)."
    );
    assert_eq!(groups[3].permissions[0].title, "Time out members");
    assert_eq!(
        groups[1].permissions[0].description,
        "See channels by default. Channels that deny it stay hidden."
    );

    // A guild the client does not know has no list.
    assert!(perm_spec::guild(&app, Snowflake(42)).is_empty());
}

#[test]
fn thread_bits_only_when_active() {
    let inactive = Setup::owner().app();
    for group in perm_spec::guild(&inactive, GUILD) {
        for flag in THREAD_BITS {
            assert!(
                !flags(&group).contains(&flag),
                "{flag:?} shown in {} without threads",
                group.title
            );
        }
    }

    let active = Setup {
        threads: true,
        ..Setup::owner()
    }
    .app();
    let groups = perm_spec::guild(&active, GUILD);
    let messages = flags(group(&groups, MESSAGES_MEDIA));
    let mut expected = GUILD_MESSAGES.to_vec();
    expected.extend(THREAD_BITS);
    assert_eq!(messages, expected);
    let threads = &group(&groups, MESSAGES_MEDIA).permissions[GUILD_MESSAGES.len()..];
    assert_eq!(
        threads.iter().map(|row| row.title).collect::<Vec<_>>(),
        [
            "Create public threads",
            "Create private threads",
            "Send messages in threads",
            "Manage threads"
        ]
    );
}

#[test]
fn channel_groups_by_type() {
    let access = vec![Permissions::VIEW_CHANNEL, Permissions::VIEW_CHANNEL_MEMBERS];
    let management = vec![
        Permissions::CREATE_INSTANT_INVITE,
        Permissions::MANAGE_CHANNELS,
        Permissions::MANAGE_ROLES,
        Permissions::MANAGE_WEBHOOKS,
    ];
    let messages = channel_messages();
    let with = |extra: &[Permissions]| {
        let mut list = messages.clone();
        list.extend_from_slice(extra);
        list
    };
    let no_private = [
        Permissions::CREATE_PUBLIC_THREADS,
        Permissions::SEND_MESSAGES_IN_THREADS,
        Permissions::MANAGE_THREADS,
    ];

    // (channel, its name, threads active, expected groups as (title, flags)).
    type Row = (
        Snowflake,
        &'static str,
        bool,
        Vec<(&'static str, Vec<Permissions>)>,
    );
    let common = || {
        vec![
            (CHANNEL_ACCESS, access.clone()),
            (CHANNEL_MANAGEMENT, management.clone()),
        ]
    };
    let plus = |extra: Vec<(&'static str, Vec<Permissions>)>| {
        let mut groups = common();
        groups.extend(extra);
        groups
    };
    let rows: Vec<Row> = vec![
        (
            C_TEXT,
            "text",
            false,
            plus(vec![(MESSAGES_MEDIA, with(&[]))]),
        ),
        (
            C_TEXT,
            "text, threads",
            true,
            plus(vec![(MESSAGES_MEDIA, with(&THREAD_BITS))]),
        ),
        (
            C_ANNOUNCEMENT,
            "announcement",
            false,
            plus(vec![(MESSAGES_MEDIA, with(&[]))]),
        ),
        (
            C_ANNOUNCEMENT,
            "announcement, threads",
            true,
            plus(vec![(MESSAGES_MEDIA, with(&no_private))]),
        ),
        (
            C_LINK,
            "link",
            false,
            plus(vec![(MESSAGES_MEDIA, with(&[]))]),
        ),
        (
            C_LINK,
            "link, threads",
            true,
            plus(vec![(MESSAGES_MEDIA, with(&[]))]),
        ),
        (
            C_VOICE,
            "voice",
            false,
            plus(vec![
                (MESSAGES_MEDIA, with(&[])),
                (AUDIO_VIDEO, AUDIO.to_vec()),
            ]),
        ),
        (
            C_VOICE,
            "voice, threads",
            true,
            plus(vec![
                (MESSAGES_MEDIA, with(&[])),
                (AUDIO_VIDEO, AUDIO.to_vec()),
            ]),
        ),
        (
            C_CATEGORY,
            "category",
            false,
            plus(vec![
                (MESSAGES_MEDIA, with(&[])),
                (AUDIO_VIDEO, AUDIO.to_vec()),
            ]),
        ),
        (
            C_CATEGORY,
            "category, threads",
            true,
            plus(vec![
                (MESSAGES_MEDIA, with(&THREAD_BITS)),
                (AUDIO_VIDEO, AUDIO.to_vec()),
            ]),
        ),
        (C_FORUM, "forum", false, common()),
        (C_FORUM, "forum, threads", true, common()),
        (C_MEDIA, "media", false, common()),
        (C_MEDIA, "media, threads", true, common()),
    ];
    for (channel_id, name, threads, expected) in rows {
        let app = Setup {
            threads,
            ..Setup::owner()
        }
        .app();
        let groups = perm_spec::channel(&app, channel_id);
        let actual: Vec<(&str, Vec<Permissions>)> = groups
            .iter()
            .map(|group| (group.title, flags(group)))
            .collect();
        assert_eq!(actual, expected, "{name}");
    }

    // Channel scope relabels some rows.
    let app = Setup::owner().app();
    let groups = perm_spec::channel(&app, C_TEXT);
    let management = &group(&groups, CHANNEL_MANAGEMENT).permissions;
    assert_eq!(management[1].title, "Manage channel");
    assert_eq!(
        management[1].description,
        "Rename and edit this channel's settings."
    );
    assert_eq!(management[2].title, "Manage permissions");
    assert_eq!(
        management[2].description,
        "Edit overwrites for roles and members in this channel."
    );
    assert_eq!(management[3].title, "Manage webhooks");
    assert_eq!(
        group(&groups, CHANNEL_ACCESS).permissions[0].description,
        "See this channel. Denying it for @everyone makes the channel private."
    );
    let voice = perm_spec::channel(&app, C_VOICE);
    assert_eq!(
        group(&voice, AUDIO_VIDEO).permissions[0].description,
        "Join this voice channel and hear others. Denying it along with View channel for @everyone makes the channel private."
    );

    // Unknown channels, and channels that are no guild's, have none.
    assert!(perm_spec::channel(&app, Snowflake(42)).is_empty());
}

#[test]
fn every_row_has_title_and_description() {
    let app = Setup {
        threads: true,
        ..Setup::owner()
    }
    .app();
    let mut lists = vec![("guild", perm_spec::guild(&app, GUILD))];
    for (id, name) in [
        (C_TEXT, "text"),
        (C_ANNOUNCEMENT, "announcement"),
        (C_LINK, "link"),
        (C_VOICE, "voice"),
        (C_CATEGORY, "category"),
        (C_FORUM, "forum"),
        (C_MEDIA, "media"),
    ] {
        lists.push((name, perm_spec::channel(&app, id)));
    }
    for (name, groups) in lists {
        assert!(!groups.is_empty(), "{name}");
        for group in &groups {
            assert!(!group.title.is_empty());
            assert!(!group.permissions.is_empty(), "{name} {}", group.title);
            for row in &group.permissions {
                assert!(!row.title.is_empty(), "{name} {:?}", row.permission);
                assert!(!row.description.is_empty(), "{name} {:?}", row.permission);
                for text in [row.title, row.description] {
                    assert!(
                        !text.contains('{') && !text.contains('}'),
                        "placeholder left in {text}"
                    );
                }
                assert_eq!(
                    row.permission.bits().count_ones(),
                    1,
                    "one bit per row ({name} {})",
                    row.title
                );
            }
        }
    }
}

#[test]
fn search_ranks_title_before_description() {
    let app = Setup::owner().app();
    let groups = perm_spec::guild(&app, GUILD);

    // An empty query keeps everything as it is.
    assert_eq!(perm_spec::search(&groups, ""), groups);

    // The expected lists are what `matchSorter` 8.3.0 (the fork's version) answers for the
    // same rows with `{keys: ['title', 'description']}`.
    let rows = |found: &[PermissionGroup]| -> Vec<(&'static str, Vec<&'static str>)> {
        found
            .iter()
            .map(|group| {
                (
                    group.title,
                    group.permissions.iter().map(|row| row.title).collect(),
                )
            })
            .collect()
    };

    // Groups without a match are dropped.
    assert_eq!(
        rows(&perm_spec::search(&groups, "webhooks")),
        [(COMMUNITY_WIDE, vec!["Manage webhooks"])]
    );

    // A title match before a description match of the same rank ("Change other members'
    // nicknames."), ties broken alphabetically.
    assert_eq!(
        rows(&perm_spec::search(&groups, "members")),
        [
            (
                COMMUNITY_WIDE,
                vec![
                    "Ban members",
                    "Kick members",
                    "Manage nicknames",
                    "Manage emoji & stickers"
                ]
            ),
            (CHANNEL_ACCESS, vec!["View channel members"]),
            (
                MESSAGES_MEDIA,
                vec![
                    "Manage messages",
                    "Create polls",
                    "Read message history",
                    "Send TTS messages"
                ]
            ),
            (MODERATION, vec!["Time out members"]),
            (
                AUDIO_VIDEO,
                vec![
                    "Deafen members",
                    "Move members",
                    "Mute members",
                    "Priority speaker",
                    "Speak"
                ]
            ),
        ]
    );

    // Starts-with before word-starts-with before the fuzzy in-order match.
    assert_eq!(
        rows(&perm_spec::search(&groups, "Manage")),
        [
            (
                COMMUNITY_WIDE,
                vec![
                    "Manage channels",
                    "Manage community",
                    "Manage emoji & stickers",
                    "Manage nicknames",
                    "Manage roles",
                    "Manage webhooks",
                    "Create emoji & stickers",
                    "Administrator"
                ]
            ),
            (
                MESSAGES_MEDIA,
                vec!["Manage messages", "Attach files", "Read message history"]
            ),
            (MODERATION, vec!["Time out members"]),
        ]
    );

    // A case-insensitive equal title first.
    assert_eq!(
        rows(&perm_spec::search(&groups, "speak")),
        [(
            AUDIO_VIDEO,
            vec![
                "Speak",
                "Priority speaker",
                "Deafen members",
                "Use voice activity"
            ]
        )]
    );

    assert_eq!(
        rows(&perm_spec::search(&groups, "mngrls")),
        [
            (COMMUNITY_WIDE, vec!["Manage roles"]),
            (
                MESSAGES_MEDIA,
                vec!["Manage messages", "Read message history"]
            ),
        ]
    );

    assert!(perm_spec::search(&groups, "zzzz").is_empty());
}

#[test]
fn role_switch_disabled_reasons() {
    let moderator = Permissions::MANAGE_ROLES | Permissions::KICK_MEMBERS;
    // (case, setup, role, permission, expected on, expected reason).
    type Row = (
        &'static str,
        Setup,
        Snowflake,
        Permissions,
        bool,
        Option<DisabledReason>,
    );
    let rows: Vec<Row> = vec![
        (
            "without MANAGE_ROLES",
            Setup::member(Permissions::KICK_MEMBERS),
            BELOW,
            Permissions::KICK_MEMBERS,
            false,
            Some(DisabledReason::NeedManageRoles),
        ),
        (
            "role above",
            Setup::member(moderator),
            ABOVE,
            Permissions::KICK_MEMBERS,
            false,
            Some(DisabledReason::RoleAtOrAboveYours),
        ),
        (
            "own highest role",
            Setup::member(moderator),
            ACTOR_ROLE,
            Permissions::KICK_MEMBERS,
            true,
            Some(DisabledReason::RoleAtOrAboveYours),
        ),
        (
            "a permission the user lacks",
            Setup::member(moderator),
            BELOW,
            Permissions::BAN_MEMBERS,
            false,
            Some(DisabledReason::CannotGrantWhatYouLack),
        ),
        (
            "a thread bit the user lacks",
            Setup::member(moderator),
            BELOW,
            Permissions::MANAGE_THREADS,
            false,
            Some(DisabledReason::CannotGrantWhatYouLack),
        ),
        (
            "a permission the user has",
            Setup::member(moderator),
            BELOW,
            Permissions::KICK_MEMBERS,
            false,
            None,
        ),
        (
            "the only role giving the user a permission",
            Setup {
                my_roles: vec![ACTOR_ROLE, BELOW],
                below: Permissions::BAN_MEMBERS,
                ..Setup::member(moderator)
            },
            BELOW,
            Permissions::BAN_MEMBERS,
            true,
            Some(DisabledReason::WouldRemoveYourOwn),
        ),
        (
            "another role also gives it",
            Setup {
                my_roles: vec![ACTOR_ROLE, BELOW],
                below: Permissions::KICK_MEMBERS,
                ..Setup::member(moderator)
            },
            BELOW,
            Permissions::KICK_MEMBERS,
            true,
            None,
        ),
        (
            // The original counts @everyone's own permissions as kept
            // (`GuildRolesTab.tsx:195-214`: it starts from them), so it never blocks here.
            "@everyone gives it",
            Setup {
                everyone: Permissions::CHANGE_NICKNAME,
                ..Setup::member(moderator)
            },
            GUILD,
            Permissions::CHANGE_NICKNAME,
            true,
            None,
        ),
        (
            "a role the user does not hold",
            Setup {
                below: Permissions::KICK_MEMBERS,
                ..Setup::member(moderator)
            },
            BELOW,
            Permissions::KICK_MEMBERS,
            true,
            None,
        ),
        (
            "administrator keeps everything",
            Setup {
                my_roles: vec![ACTOR_ROLE, BELOW],
                below: Permissions::BAN_MEMBERS,
                ..Setup::member(Permissions::ADMINISTRATOR)
            },
            BELOW,
            Permissions::BAN_MEMBERS,
            true,
            None,
        ),
        (
            "administrator, role above",
            Setup::member(Permissions::ADMINISTRATOR),
            ABOVE,
            Permissions::BAN_MEMBERS,
            false,
            Some(DisabledReason::RoleAtOrAboveYours),
        ),
        (
            "administrator, any bit of a lower role",
            Setup::member(Permissions::ADMINISTRATOR),
            BELOW,
            Permissions::MANAGE_THREADS,
            false,
            None,
        ),
    ];
    for (case, setup, role_id, permission, on, reason) in rows {
        let app = setup.app();
        let target = guild_role(&app, role_id);
        assert_eq!(
            perm_spec::role_switch(&app, GUILD, &target, permission),
            SwitchState {
                on,
                disabled: reason
            },
            "{case}"
        );
    }

    // `on` reads the role as edited, the reasons the role as the server has it: removing a
    // permission the server still gives is the one that would take it away.
    let app = Setup {
        my_roles: vec![ACTOR_ROLE, BELOW],
        below: Permissions::BAN_MEMBERS,
        ..Setup::member(moderator)
    }
    .app();
    let mut edited = guild_role(&app, BELOW);
    edited.permissions.remove(Permissions::BAN_MEMBERS);
    assert_eq!(
        perm_spec::role_switch(&app, GUILD, &edited, Permissions::BAN_MEMBERS),
        SwitchState {
            on: false,
            disabled: Some(DisabledReason::WouldRemoveYourOwn)
        }
    );

    // Unknown guild: nothing can be edited.
    let target = guild_role(&app, BELOW);
    assert_eq!(
        perm_spec::role_switch(&app, Snowflake(42), &target, Permissions::KICK_MEMBERS).disabled,
        Some(DisabledReason::NeedManageRoles)
    );
}

#[test]
fn overwrite_switch_disabled_reasons() {
    let editor = Permissions::MANAGE_CHANNELS | Permissions::MANAGE_ROLES;
    // (case, setup, channel, overwrite id and type, permission, expected reason).
    type Row = (
        &'static str,
        Setup,
        Snowflake,
        (Snowflake, u8),
        Permissions,
        Option<DisabledReason>,
    );
    let rows: Vec<Row> = vec![
        (
            "without MANAGE_CHANNELS",
            Setup::member(Permissions::MANAGE_ROLES | Permissions::SEND_MESSAGES),
            C_TEXT,
            (BELOW, 0),
            Permissions::SEND_MESSAGES,
            Some(DisabledReason::NeedManageChannels),
        ),
        (
            "without MANAGE_ROLES",
            Setup::member(Permissions::MANAGE_CHANNELS | Permissions::SEND_MESSAGES),
            C_TEXT,
            (BELOW, 0),
            Permissions::SEND_MESSAGES,
            Some(DisabledReason::NeedManageRoles),
        ),
        (
            "a permission the user lacks in the channel",
            Setup::member(editor),
            C_TEXT,
            (BELOW, 0),
            Permissions::ATTACH_FILES,
            Some(DisabledReason::CannotGrantWhatYouLack),
        ),
        (
            "a permission an override gives the user in this channel",
            Setup::member(editor),
            C_OVERRIDES,
            (BELOW, 0),
            Permissions::ATTACH_FILES,
            None,
        ),
        (
            "a permission an override denies the user in this channel",
            Setup::member(editor | Permissions::EMBED_LINKS),
            C_OVERRIDES,
            (BELOW, 0),
            Permissions::EMBED_LINKS,
            Some(DisabledReason::CannotGrantWhatYouLack),
        ),
        (
            "a permission the user has",
            Setup::member(editor | Permissions::SEND_MESSAGES),
            C_TEXT,
            (BELOW, 0),
            Permissions::SEND_MESSAGES,
            None,
        ),
        (
            "the override of the user's role is what gives it",
            Setup::member(editor),
            C_OVERRIDES,
            (ACTOR_ROLE, 0),
            Permissions::ATTACH_FILES,
            Some(DisabledReason::WouldRemoveYourOwn),
        ),
        (
            "the guild gives it anyway",
            Setup::member(editor | Permissions::ATTACH_FILES),
            C_OVERRIDES,
            (ACTOR_ROLE, 0),
            Permissions::ATTACH_FILES,
            None,
        ),
        (
            "the user's own override is what gives it",
            Setup::member(editor),
            C_OVERRIDES,
            (ME, 1),
            Permissions::SEND_TTS_MESSAGES,
            Some(DisabledReason::WouldRemoveYourOwn),
        ),
        (
            "@everyone's override is what gives it",
            Setup::member(editor),
            C_OVERRIDES,
            (GUILD, 0),
            Permissions::ADD_REACTIONS,
            Some(DisabledReason::WouldRemoveYourOwn),
        ),
        (
            "the override of a role the user does not hold",
            Setup::member(editor),
            C_OVERRIDES,
            (BELOW, 0),
            Permissions::SEND_MESSAGES,
            None,
        ),
        (
            "administrator",
            Setup::member(Permissions::ADMINISTRATOR),
            C_OVERRIDES,
            (ACTOR_ROLE, 0),
            Permissions::ATTACH_FILES,
            None,
        ),
    ];
    for (case, setup, channel_id, (id, kind), permission, reason) in rows {
        let app = setup.app();
        let edited = app.channels.by_id[&channel_id]
            .permission_overwrites
            .iter()
            .find(|overwrite| overwrite.id == id)
            .cloned()
            .unwrap_or_else(|| neutral(id, kind));
        let (_, disabled) = perm_spec::overwrite_switch(&app, channel_id, &edited, permission);
        assert_eq!(disabled, reason, "{case}");
    }

    // The tri-state reads the override as edited; a deny wins over an allow.
    let app = Setup::owner().app();
    let both = PermissionOverwrite {
        id: BELOW,
        kind: 0,
        allow: Permissions::SEND_MESSAGES | Permissions::ATTACH_FILES,
        deny: Permissions::SEND_MESSAGES | Permissions::EMBED_LINKS,
    };
    for (permission, state) in [
        (Permissions::SEND_MESSAGES, TriState::Deny),
        (Permissions::ATTACH_FILES, TriState::Allow),
        (Permissions::EMBED_LINKS, TriState::Deny),
        (Permissions::ADD_REACTIONS, TriState::Neutral),
    ] {
        assert_eq!(
            perm_spec::overwrite_switch(&app, C_TEXT, &both, permission),
            (state, None),
            "{permission:?}"
        );
    }

    // The reason reads the server's override: an allow added in the draft is not the user's
    // to lose yet.
    let app = Setup::member(editor).app();
    let server = server_overwrite(&app, C_OVERRIDES, ACTOR_ROLE);
    let mut draft = server.clone();
    draft.allow.remove(Permissions::ATTACH_FILES);
    assert_eq!(
        perm_spec::overwrite_switch(&app, C_OVERRIDES, &draft, Permissions::ATTACH_FILES),
        (TriState::Neutral, Some(DisabledReason::WouldRemoveYourOwn))
    );

    // Unknown channel: nothing can be edited.
    assert_eq!(
        perm_spec::overwrite_switch(
            &app,
            Snowflake(42),
            &neutral(BELOW, 0),
            Permissions::SEND_MESSAGES
        )
        .1,
        Some(DisabledReason::NeedManageChannels)
    );
}

#[test]
fn owner_is_never_blocked() {
    for threads in [false, true] {
        let app = Setup {
            threads,
            ..Setup::owner()
        }
        .app();
        for group in perm_spec::guild(&app, GUILD) {
            for row in &group.permissions {
                for role_id in [ABOVE, ACTOR_ROLE, BELOW, GUILD] {
                    let target = guild_role(&app, role_id);
                    assert_eq!(
                        perm_spec::role_switch(&app, GUILD, &target, row.permission).disabled,
                        None,
                        "{}",
                        row.title
                    );
                }
            }
        }
        for channel_id in [C_TEXT, C_VOICE, C_CATEGORY, C_OVERRIDES] {
            for group in perm_spec::channel(&app, channel_id) {
                for row in &group.permissions {
                    for target in [
                        server_overwrite(&app, C_OVERRIDES, GUILD),
                        neutral(ME, 1),
                        neutral(ABOVE, 0),
                    ] {
                        assert_eq!(
                            perm_spec::overwrite_switch(&app, channel_id, &target, row.permission)
                                .1,
                            None,
                            "{}",
                            row.title
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn mask_for_save_drops_thread_bits() {
    let unknown = Permissions::from_bits_retain(1 << 60);
    let all_threads = THREAD_BITS
        .into_iter()
        .fold(Permissions::empty(), |acc, flag| acc | flag);
    let value = Permissions::SEND_MESSAGES | Permissions::KICK_MEMBERS | all_threads | unknown;

    let inactive = Setup::owner().app();
    assert_eq!(
        perm_spec::mask_for_save(&inactive, GUILD, value),
        Permissions::SEND_MESSAGES | Permissions::KICK_MEMBERS | unknown
    );

    let active = Setup {
        threads: true,
        ..Setup::owner()
    }
    .app();
    assert_eq!(perm_spec::mask_for_save(&active, GUILD, value), value);
}

#[test]
fn disabled_reason_texts() {
    use DisabledReason::{
        CannotGrantWhatYouLack, NeedManageChannels, NeedManageRoles, RoleAtOrAboveYours,
        WouldRemoveYourOwn,
    };
    // `GT/GuildRolesTab.tsx:90-105`.
    for (reason, text) in [
        (
            NeedManageRoles,
            "You need the \"Manage roles\" permission to edit these permissions",
        ),
        (
            RoleAtOrAboveYours,
            "You cannot edit a role at or above your highest role",
        ),
        (
            CannotGrantWhatYouLack,
            "You cannot grant a permission you don't have",
        ),
        (
            WouldRemoveYourOwn,
            "You cannot remove this permission because it would remove it from you",
        ),
    ] {
        assert_eq!(reason.text(PermissionScope::Guild), text);
    }
    // `CT/ChannelPermissionsTab.tsx:46-63`.
    for (reason, text) in [
        (
            NeedManageChannels,
            "You need the \"Manage channels\" permission to edit these permissions.",
        ),
        (
            NeedManageRoles,
            "You need the \"Manage roles\" permission to edit these permissions.",
        ),
        (
            CannotGrantWhatYouLack,
            "You can't grant a permission you don't have in this channel.",
        ),
        (
            WouldRemoveYourOwn,
            "You can't remove this permission because it would remove it from you.",
        ),
    ] {
        assert_eq!(reason.text(PermissionScope::Channel), text);
    }
}
