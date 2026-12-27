//! Member moderation (Server administration plan, Task 13; spec §3.5, §6.2 "Member
//! actions"): the "Roles ▸" checkboxes, the nickname, timeout and ban modals, the remove
//! timeout and kick confirms.
//!
//! The original: `feat/member/commands/GuildMemberCommands.ts`,
//! `AM/items/GuildMemberMenuItems.tsx` (`ManageRolesMenuItem`),
//! `feat/user/components/modals/{BaseChangeNicknameModal,ChangeNicknameModal}.tsx`,
//! `feat/moderation/components/modals/{TimeoutMemberModal,TimeoutMemberOptions,
//! RemoveTimeoutModal,KickMemberModal,BanMemberModal}.tsx` and
//! `feat/moderation/constants/BanDeleteMessageOptions.ts`.

use std::time::Duration;

use flaxative_core::admin::members::{
    self, BAN_DURATIONS, BAN_HISTORY, BanDuration, ModerationModalBody, TIMEOUT_DURATIONS,
};
use flaxative_core::admin::perms::TimeoutCap;
use flaxative_core::admin::{AdminAction, BanForm, MemberAction, ModerationModal};
use flaxative_core::chat::Confirm;
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use fluxer_proto::models::{
    BanCreateRequest, MemberUpdateRequest, SelfAssignableRole, SelfAssignableRoleSection,
    UserProfileResponse, guild_features,
};
use fluxer_proto::{
    GatewayEvent, GuildMember, GuildReadyData, LoginResponse, Permissions, ReadyPayload, Snowflake,
    Timestamp, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const TIMEOUT_BODIES: &str = include_str!("../../../fixtures/rest/member_update_timeout.json");
const NICK_BODIES: &str = include_str!("../../../fixtures/rest/member_update_nick.json");
const BAN_BODY: &str = include_str!("../../../fixtures/rest/ban_create.json");
const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");

/// The logged-in user (Charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test guild and its owner.
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);

/// The user's role, position 2.
const ACTOR_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// Position 3.
const ABOVE: Snowflake = Snowflake(1_533_500_000_000_000_003);
/// Position 2, a lower id than [`ACTOR_ROLE`]: higher than it.
const EQUAL_LOWER_ID: Snowflake = Snowflake(1_533_504_967_690_694_000);
/// Position 2, a higher id than [`ACTOR_ROLE`]: lower than it.
const EQUAL_HIGHER_ID: Snowflake = Snowflake(1_533_504_967_690_695_000);
/// Position 1.
const BELOW: Snowflake = Snowflake(1_533_771_692_336_222_211);

/// Members of the test guild.
const T_BELOW: Snowflake = Snowflake(1_533_600_000_000_000_003);
const T_TIMED_OUT: Snowflake = Snowflake(1_533_600_000_000_000_007);
/// Ada: not in the member cache; `user_profile.json` is her profile with her member.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

const NOW: &str = "2026-11-15T12:00:00.000Z";

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

#[derive(Clone, Copy, Debug)]
enum Actor {
    Owner,
    Moderator,
    Member,
}

fn role(id: Snowflake, position: i32, permissions: Permissions) -> Value {
    json!({
        "id": id.0.to_string(),
        "name": format!("role-{}", id.0 % 1000),
        "color": (id.0 % 1000) as u32,
        "position": position,
        "hoist_position": null,
        "permissions": permissions.bits().to_string(),
        "hoist": false,
        "mentionable": false,
        "icon": null,
        "unicode_emoji": null
    })
}

fn member_json(id: Snowflake, roles: &[Snowflake], timed_out_until: Option<&str>) -> Value {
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
        "nick": if id == T_BELOW { json!("Below") } else { Value::Null },
        "avatar": null,
        "roles": roles.iter().map(|role| role.0.to_string()).collect::<Vec<_>>(),
        "joined_at": "2026-10-02T18:04:11.000Z",
        "mute": false,
        "deaf": false,
        "communication_disabled_until": timed_out_until
    })
}

fn guild_snapshot(actor: Actor) -> GuildReadyData {
    let (owner, my_roles, permissions): (Snowflake, &[Snowflake], Permissions) = match actor {
        Actor::Owner => (ME, &[], Permissions::empty()),
        Actor::Moderator => (
            OWNER,
            &[ACTOR_ROLE],
            Permissions::MANAGE_ROLES
                | Permissions::MANAGE_NICKNAMES
                | Permissions::CHANGE_NICKNAME
                | Permissions::KICK_MEMBERS
                | Permissions::BAN_MEMBERS
                | Permissions::MODERATE_MEMBERS,
        ),
        Actor::Member => (OWNER, &[ACTOR_ROLE], Permissions::CHANGE_NICKNAME),
    };
    serde_json::from_value(json!({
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
            role(GUILD, 0, Permissions::empty()),
            role(ACTOR_ROLE, 2, permissions),
            role(ABOVE, 3, Permissions::empty()),
            role(EQUAL_LOWER_ID, 2, Permissions::empty()),
            role(EQUAL_HIGHER_ID, 2, Permissions::empty()),
            role(BELOW, 1, Permissions::empty()),
        ],
        "members": [
            member_json(ME, my_roles, None),
            member_json(OWNER, &[], None),
            member_json(T_BELOW, &[BELOW], None),
            member_json(T_TIMED_OUT, &[BELOW], Some("2026-11-15T13:00:00.000Z")),
        ],
        "channels": [],
        "member_count": 4
    }))
    .expect("guild snapshot")
}

fn app_as(actor: Actor) -> App {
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
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        guild_snapshot(actor),
    ))));
    app
}

fn member_action(app: &mut App, action: MemberAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Member(
        action,
    ))))
}

/// The one REST call of `effects`.
fn only_api(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let calls: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 1, "one request expected: {effects:?}");
    calls.into_iter().next().expect("one request")
}

fn no_api(effects: &[Effect]) {
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Api { .. })),
        "no request expected: {effects:?}"
    );
}

fn member(app: &App, user_id: Snowflake) -> GuildMember {
    app.guilds.by_id[&GUILD].members[&user_id].clone()
}

fn failed(id: EffectId, code: Option<&str>, message: &str) -> CoreEvent {
    CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: code.map(str::to_owned),
            message: message.to_owned(),
        },
    }
}

fn member_update(app: &mut App, member: &GuildMember) {
    let mut data = serde_json::to_value(member).expect("member");
    data["guild_id"] = json!(GUILD.0.to_string());
    let event = GatewayEvent::from_dispatch("GUILD_MEMBER_UPDATE", data).expect("member update");
    app.apply(CoreEvent::Gateway(event));
}

fn member_remove(app: &mut App, user_id: Snowflake) {
    let event = GatewayEvent::from_dispatch(
        "GUILD_MEMBER_REMOVE",
        json!({"guild_id": GUILD.0.to_string(), "user": {"id": user_id.0.to_string()}}),
    )
    .expect("member remove");
    app.apply(CoreEvent::Gateway(event));
}

fn checked(app: &App, user_id: Snowflake, role_id: Snowflake) -> bool {
    members::roles_menu(app, GUILD, user_id)
        .into_iter()
        .find(|check| check.role == role_id)
        .expect("role in the menu")
        .checked
}

fn toggle(app: &mut App, user_id: Snowflake, role_id: Snowflake) -> (EffectId, ApiRequest) {
    let effects = member_action(
        app,
        MemberAction::ToggleRole {
            guild_id: GUILD,
            user_id,
            role_id,
        },
    );
    only_api(&effects)
}

#[test]
fn toggle_role_puts_and_deletes() {
    let mut app = app_as(Actor::Moderator);
    // Held: DELETE, and the box is clear at once.
    let (_, request) = toggle(&mut app, T_BELOW, BELOW);
    assert!(matches!(
        request,
        ApiRequest::RemoveMemberRole {
            guild_id: GUILD,
            user_id: T_BELOW,
            role_id: BELOW
        }
    ));
    assert!(!checked(&app, T_BELOW, BELOW));
    // Not held: PUT, and the box is ticked at once.
    let (_, request) = toggle(&mut app, T_BELOW, EQUAL_HIGHER_ID);
    assert!(matches!(
        request,
        ApiRequest::AddMemberRole {
            guild_id: GUILD,
            user_id: T_BELOW,
            role_id: EQUAL_HIGHER_ID
        }
    ));
    assert!(checked(&app, T_BELOW, EQUAL_HIGHER_ID));
    // The answers come, the store does not know yet: the boxes keep what was sent.
    app.apply(CoreEvent::Api(ApiResult::MemberRoleRemoved {
        guild_id: GUILD,
        user_id: T_BELOW,
        role_id: BELOW,
    }));
    app.apply(CoreEvent::Api(ApiResult::MemberRoleAdded {
        guild_id: GUILD,
        user_id: T_BELOW,
        role_id: EQUAL_HIGHER_ID,
    }));
    assert!(!checked(&app, T_BELOW, BELOW));
    assert!(checked(&app, T_BELOW, EQUAL_HIGHER_ID));
    // The store changes through the gateway event only.
    assert_eq!(member(&app, T_BELOW).roles, vec![BELOW]);
    let mut updated = member(&app, T_BELOW);
    updated.roles = vec![EQUAL_HIGHER_ID];
    member_update(&mut app, &updated);
    assert!(!checked(&app, T_BELOW, BELOW));
    assert!(checked(&app, T_BELOW, EQUAL_HIGHER_ID));
    // Nothing left over: a role removed elsewhere shows at once.
    let mut updated = member(&app, T_BELOW);
    updated.roles = vec![];
    member_update(&mut app, &updated);
    assert!(!checked(&app, T_BELOW, EQUAL_HIGHER_ID));
    // A second click on a box whose request is on its way sends the opposite.
    let (_, first) = toggle(&mut app, T_BELOW, BELOW);
    assert!(matches!(first, ApiRequest::AddMemberRole { .. }));
    let (_, second) = toggle(&mut app, T_BELOW, BELOW);
    assert!(matches!(second, ApiRequest::RemoveMemberRole { .. }));
    assert!(!checked(&app, T_BELOW, BELOW));
}

#[test]
fn toggle_role_reverts_on_failure() {
    let mut app = app_as(Actor::Moderator);
    let (id, _) = toggle(&mut app, T_BELOW, EQUAL_HIGHER_ID);
    assert!(checked(&app, T_BELOW, EQUAL_HIGHER_ID));
    app.apply(failed(
        id,
        Some("MISSING_PERMISSIONS"),
        "Missing permissions",
    ));
    assert!(!checked(&app, T_BELOW, EQUAL_HIGHER_ID));
    assert_eq!(
        app.admin.error.as_deref(),
        Some("You don't have the permissions required to perform this action.")
    );
    let (id, _) = toggle(&mut app, T_BELOW, BELOW);
    assert!(!checked(&app, T_BELOW, BELOW));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert!(checked(&app, T_BELOW, BELOW));
    assert_eq!(
        app.admin.error.as_deref(),
        Some("An unexpected error occurred. Try again.")
    );
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::DismissError,
    )));
    assert!(app.admin.error.is_none());
}

#[test]
fn self_assignable_role_picker_obeys_feature_and_required_role_gate() {
    let mut app = app_as(Actor::Member);
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    record
        .guild
        .features
        .push(guild_features::SELF_ASSIGNABLE_ROLES_ENABLED.to_owned());
    record.guild.self_assignable_role_sections = vec![SelfAssignableRoleSection {
        id: Snowflake(1_533_500_000_000_000_010),
        content: "Choose access".to_owned(),
        roles: vec![SelfAssignableRole {
            id: BELOW,
            description: "Read updates".to_owned(),
        }],
        max_roles: Some(1),
        required_role_ids: vec![ACTOR_ROLE],
    }];

    let choices = members::self_assignable_roles_menu(&app, GUILD, ME);
    assert_eq!(choices.len(), 1);
    assert!(choices[0][0].enabled);
    assert!(!choices[0][0].checked);
    let (id, request) = only_api(&member_action(
        &mut app,
        MemberAction::ToggleSelfAssignableRole {
            guild_id: GUILD,
            role_id: BELOW,
        },
    ));
    assert!(matches!(
        request,
        ApiRequest::AddOwnMemberRole {
            guild_id: GUILD,
            user_id: ME,
            role_id: BELOW
        }
    ));
    assert!(members::self_assignable_roles_menu(&app, GUILD, ME)[0][0].checked);
    app.apply(CoreEvent::Api(ApiResult::MemberRoleAdded {
        guild_id: GUILD,
        user_id: ME,
        role_id: BELOW,
    }));
    let mut updated = member(&app, ME);
    updated.roles.push(BELOW);
    member_update(&mut app, &updated);
    assert!(members::self_assignable_roles_menu(&app, GUILD, ME)[0][0].checked);

    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    record
        .members
        .get_mut(&ME)
        .expect("own member")
        .roles
        .clear();
    assert!(!members::self_assignable_roles_menu(&app, GUILD, ME)[0][0].enabled);
    no_api(&member_action(
        &mut app,
        MemberAction::ToggleSelfAssignableRole {
            guild_id: GUILD,
            role_id: BELOW,
        },
    ));
    let _ = id;
}

#[test]
fn single_role_section_keeps_alternative_choices_enabled_for_server_replacement() {
    let mut app = app_as(Actor::Member);
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    record
        .guild
        .features
        .push(guild_features::SELF_ASSIGNABLE_ROLES_ENABLED.to_owned());
    record.guild.self_assignable_role_sections = vec![SelfAssignableRoleSection {
        id: Snowflake(1_533_500_000_000_000_011),
        content: "Choose one".to_owned(),
        roles: vec![
            SelfAssignableRole { id: BELOW, description: String::new() },
            SelfAssignableRole { id: EQUAL_HIGHER_ID, description: String::new() },
        ],
        max_roles: Some(1),
        required_role_ids: Vec::new(),
    }];
    record.members.get_mut(&ME).expect("own member").roles.push(BELOW);

    let choices = members::self_assignable_roles_menu(&app, GUILD, ME);
    assert_eq!(choices.len(), 1);
    assert!(choices[0][0].checked);
    assert!(choices[0][1].enabled, "the API replaces the previously selected role");
    let (id, request) = only_api(&member_action(
        &mut app,
        MemberAction::ToggleSelfAssignableRole {
            guild_id: GUILD,
            role_id: EQUAL_HIGHER_ID,
        },
    ));
    assert!(matches!(request, ApiRequest::AddOwnMemberRole { role_id: EQUAL_HIGHER_ID, .. }));

    let pending = members::self_assignable_roles_menu(&app, GUILD, ME);
    assert!(!pending[0][0].checked, "the pending replacement clears the previous choice");
    assert!(pending[0][1].checked, "the pending addition is the optimistic selection");
    assert!(!pending[0][0].enabled && !pending[0][1].enabled);

    no_api(&member_action(
        &mut app,
        MemberAction::ToggleSelfAssignableRole {
            guild_id: GUILD,
            role_id: BELOW,
        },
    ));
    assert_eq!(
        members::self_assignable_roles_menu(&app, GUILD, ME)[0]
            .iter()
            .filter(|choice| choice.enabled)
            .count(),
        0,
        "a stale action cannot start another request in the pending section",
    );
    app.apply(failed(id, None, "rejected"));
    let restored = members::self_assignable_roles_menu(&app, GUILD, ME);
    assert!(restored[0][0].checked && !restored[0][1].checked);
    assert!(restored[0][1].enabled);
    let (_, request) = only_api(&member_action(&mut app, MemberAction::ToggleSelfAssignableRole {
        guild_id: GUILD, role_id: EQUAL_HIGHER_ID,
    }));
    assert!(matches!(request, ApiRequest::AddOwnMemberRole { .. }));
    app.apply(CoreEvent::Api(ApiResult::MemberRoleAdded {
        guild_id: GUILD, user_id: ME, role_id: EQUAL_HIGHER_ID,
    }));
    let mut updated = member(&app, ME);
    updated.roles.retain(|role| *role != BELOW);
    updated.roles.push(EQUAL_HIGHER_ID);
    member_update(&mut app, &updated);
    let accepted = members::self_assignable_roles_menu(&app, GUILD, ME);
    assert!(!accepted[0][0].checked && accepted[0][1].checked);
    assert!(accepted[0][0].enabled && accepted[0][1].enabled);
}

#[test]
fn roles_menu_enabled_by_hierarchy() {
    // Every role but @everyone, highest first (position, then the lower id).
    let order = [ABOVE, EQUAL_LOWER_ID, ACTOR_ROLE, EQUAL_HIGHER_ID, BELOW];
    let cases: [(Actor, [bool; 5]); 3] = [
        (Actor::Owner, [true; 5]),
        (Actor::Moderator, [false, false, false, true, true]),
        // Without MANAGE_ROLES nothing is enabled.
        (Actor::Member, [false; 5]),
    ];
    for (actor, enabled) in cases {
        let app = app_as(actor);
        let menu = members::roles_menu(&app, GUILD, T_BELOW);
        let ids: Vec<_> = menu.iter().map(|check| check.role).collect();
        assert_eq!(ids, order, "{actor:?}");
        let got: Vec<_> = menu.iter().map(|check| check.enabled).collect();
        assert_eq!(got, enabled, "{actor:?}");
        let below = &menu[4];
        assert!(below.checked);
        assert_eq!(below.name, "role-211");
        assert_eq!(below.color, 211);
        assert!(menu[..4].iter().all(|check| !check.checked));
    }
    // An unknown member or guild has no checkboxes.
    let app = app_as(Actor::Owner);
    assert!(members::roles_menu(&app, GUILD, ADA).is_empty());
    assert!(members::roles_menu(&app, Snowflake(7), T_BELOW).is_empty());
}

#[test]
fn nickname_self_goes_to_me() {
    let bodies: Vec<MemberUpdateRequest> = serde_json::from_str(NICK_BODIES).expect("nick");
    let mut app = app_as(Actor::Moderator);
    member_action(
        &mut app,
        MemberAction::OpenNickname {
            guild_id: GUILD,
            user_id: ME,
        },
    );
    assert_eq!(
        app.admin.moderation,
        Some(ModerationModal::Nickname {
            guild_id: GUILD,
            user_id: ME
        })
    );
    let model = members::modal(&app).expect("nickname modal");
    assert_eq!(model.title, "Change nickname");
    assert!(matches!(model.body, ModerationModalBody::Nickname { .. }));
    let effects = member_action(&mut app, MemberAction::SetNickname("  Ada ".to_owned()));
    let (_, request) = only_api(&effects);
    let ApiRequest::UpdateOwnMember { guild_id, request } = request else {
        panic!("own nickname goes to @me: {request:?}");
    };
    assert_eq!(guild_id, GUILD);
    assert_eq!(*request, bodies[0]);
    assert!(members::modal(&app).expect("still open").submitting);
    // Another member's goes to theirs; the modal shows their nickname and display name.
    let mut app = app_as(Actor::Moderator);
    member_action(
        &mut app,
        MemberAction::OpenNickname {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    let model = members::modal(&app).expect("nickname modal");
    assert_eq!(
        model.body,
        ModerationModalBody::Nickname {
            current: "Below".to_owned(),
            placeholder: "user3".to_owned(),
        }
    );
    let effects = member_action(&mut app, MemberAction::SetNickname("Ada".to_owned()));
    let (_, request) = only_api(&effects);
    let ApiRequest::UpdateMember {
        guild_id,
        user_id,
        request,
    } = request
    else {
        panic!("another's nickname: {request:?}");
    };
    assert_eq!((guild_id, user_id), (GUILD, T_BELOW));
    assert_eq!(*request, bodies[0]);
}

#[test]
fn empty_nickname_clears() {
    let bodies: Vec<MemberUpdateRequest> = serde_json::from_str(NICK_BODIES).expect("nick");
    for text in ["", "   "] {
        let mut app = app_as(Actor::Moderator);
        member_action(
            &mut app,
            MemberAction::OpenNickname {
                guild_id: GUILD,
                user_id: T_BELOW,
            },
        );
        let effects = member_action(&mut app, MemberAction::SetNickname(text.to_owned()));
        let (_, request) = only_api(&effects);
        let ApiRequest::UpdateMember { request, .. } = request else {
            panic!("{request:?}");
        };
        assert_eq!(*request, bodies[1]);
        assert_eq!(
            serde_json::to_value(&*request).expect("body"),
            json!({"nick": null})
        );
    }
    // More than 32 characters is refused with the original's text, nothing sent.
    let mut app = app_as(Actor::Moderator);
    member_action(
        &mut app,
        MemberAction::OpenNickname {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    let effects = member_action(&mut app, MemberAction::SetNickname("x".repeat(33)));
    no_api(&effects);
    let model = members::modal(&app).expect("still open");
    assert_eq!(
        model.error.as_deref(),
        Some("Nickname must not exceed 32 characters")
    );
    assert!(!model.submitting);
    // 32 characters (not bytes) is fine.
    let effects = member_action(&mut app, MemberAction::SetNickname("é".repeat(32)));
    only_api(&effects);
}

#[test]
fn timeout_options_and_iso_time() {
    let bodies: Vec<MemberUpdateRequest> = serde_json::from_str(TIMEOUT_BODIES).expect("timeout");
    let values: Vec<_> = TIMEOUT_DURATIONS.iter().map(|o| o.seconds).collect();
    assert_eq!(values, [60, 300, 600, 3600, 86_400, 604_800]);
    let labels: Vec<_> = TIMEOUT_DURATIONS.iter().map(|o| o.label).collect();
    assert_eq!(
        labels,
        [
            "60 seconds",
            "5 minutes",
            "10 minutes",
            "1 hour",
            "1 day",
            "1 week"
        ]
    );

    let mut app = app_as(Actor::Moderator);
    assert_eq!(
        members::caps(&app, GUILD, T_BELOW).map(|c| c.timeout),
        Some(TimeoutCap::Timeout)
    );
    member_action(
        &mut app,
        MemberAction::OpenTimeout {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    let model = members::modal(&app).expect("timeout modal");
    assert_eq!(model.title, "Time out user3#0000");
    let ModerationModalBody::Timeout {
        description,
        default_seconds,
    } = &model.body
    else {
        panic!("{model:?}");
    };
    assert_eq!(*default_seconds, 3600);
    assert_eq!(
        description,
        "Prevent user3#0000 from sending messages, reacting, and joining voice channels for the specified duration."
    );
    // One hour from the store's clock, with the reason.
    let effects = member_action(
        &mut app,
        MemberAction::Timeout {
            duration: Duration::from_secs(3600),
            reason: " Flooding #general ".to_owned(),
        },
    );
    let (_, request) = only_api(&effects);
    let ApiRequest::UpdateMember {
        user_id, request, ..
    } = request
    else {
        panic!("{request:?}");
    };
    assert_eq!(user_id, T_BELOW);
    assert_eq!(*request, bodies[0]);
    // 60 seconds without a reason: no reason field.
    let mut app = app_as(Actor::Moderator);
    member_action(
        &mut app,
        MemberAction::OpenTimeout {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    let effects = member_action(
        &mut app,
        MemberAction::Timeout {
            duration: Duration::from_secs(60),
            reason: "   ".to_owned(),
        },
    );
    let (_, request) = only_api(&effects);
    let ApiRequest::UpdateMember { request, .. } = request else {
        panic!("{request:?}");
    };
    assert_eq!(*request, bodies[1]);
    // Without an open timeout modal the action does nothing.
    let mut app = app_as(Actor::Moderator);
    no_api(&member_action(
        &mut app,
        MemberAction::Timeout {
            duration: Duration::from_secs(60),
            reason: String::new(),
        },
    ));
}

#[test]
fn remove_timeout_sends_null() {
    let bodies: Vec<MemberUpdateRequest> = serde_json::from_str(TIMEOUT_BODIES).expect("timeout");
    let mut app = app_as(Actor::Moderator);
    assert_eq!(
        members::caps(&app, GUILD, T_TIMED_OUT).map(|c| c.timeout),
        Some(TimeoutCap::Remove)
    );
    let ask = MemberAction::RemoveTimeout {
        guild_id: GUILD,
        user_id: T_TIMED_OUT,
        confirmed: false,
    };
    no_api(&member_action(&mut app, ask));
    let confirm = Confirm::RemoveTimeout {
        guild_id: GUILD,
        user_id: T_TIMED_OUT,
    };
    assert_eq!(app.chat.confirm, Some(confirm.clone()));
    let text = members::confirm_text(&app, &confirm).expect("text");
    assert_eq!(text.title, "Remove timeout");
    assert_eq!(
        text.body,
        "Removing the timeout will allow user7#0000 to send messages, react, and join voice channels again."
    );
    assert_eq!(text.confirm, "Remove timeout");
    assert!(text.danger);
    let accept = members::confirm_accept(&confirm).expect("accept");
    let effects = app.apply(CoreEvent::User(accept));
    let (_, request) = only_api(&effects);
    let ApiRequest::UpdateMember {
        user_id, request, ..
    } = request
    else {
        panic!("{request:?}");
    };
    assert_eq!(user_id, T_TIMED_OUT);
    assert_eq!(*request, bodies[2]);
    assert_eq!(
        serde_json::to_value(&*request).expect("body"),
        json!({"communication_disabled_until": null})
    );
    // The confirm stays until the answer, and a second press sends nothing.
    assert_eq!(app.chat.confirm, Some(confirm.clone()));
    no_api(&app.apply(CoreEvent::User(
        members::confirm_accept(&confirm).expect("accept"),
    )));
    let mut answer = member(&app, T_TIMED_OUT);
    answer.communication_disabled_until = None;
    app.apply(CoreEvent::Api(ApiResult::MemberUpdated {
        guild_id: GUILD,
        member: Box::new(answer),
    }));
    assert!(app.chat.confirm.is_none());
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Removed timeout from user7#0000")
    );
}

#[test]
fn kick_confirms_and_has_no_reason() {
    let mut app = app_as(Actor::Moderator);
    no_api(&member_action(
        &mut app,
        MemberAction::Kick {
            guild_id: GUILD,
            user_id: T_BELOW,
            confirmed: false,
        },
    ));
    let confirm = Confirm::KickMember {
        guild_id: GUILD,
        user_id: T_BELOW,
    };
    assert_eq!(app.chat.confirm, Some(confirm.clone()));
    let text = members::confirm_text(&app, &confirm).expect("text");
    assert_eq!(text.title, "Kick member");
    assert_eq!(
        text.body,
        "Are you sure you want to kick user3#0000 from the community? They will be able to rejoin with a new invite."
    );
    assert_eq!(text.confirm, "Kick");
    assert_eq!(text.cancel, "Cancel");
    assert!(text.switch.is_none());
    let effects = app.apply(CoreEvent::User(
        members::confirm_accept(&confirm).expect("accept"),
    ));
    let (id, request) = only_api(&effects);
    assert!(matches!(
        request,
        ApiRequest::KickMember {
            guild_id: GUILD,
            user_id: T_BELOW
        }
    ));
    // A failure closes the confirm and tells why.
    app.apply(failed(id, Some("UNKNOWN_MEMBER"), "Unknown member"));
    assert!(app.chat.confirm.is_none());
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Member wasn't found in this community.")
    );
    // Success: closed, the original's toast; the member leaves through the event.
    let effects = member_action(
        &mut app,
        MemberAction::Kick {
            guild_id: GUILD,
            user_id: T_BELOW,
            confirmed: true,
        },
    );
    only_api(&effects);
    app.apply(CoreEvent::Api(ApiResult::MemberKicked {
        guild_id: GUILD,
        user_id: T_BELOW,
    }));
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Kicked user3#0000 from the community")
    );
    assert!(app.guilds.by_id[&GUILD].members.contains_key(&T_BELOW));
    member_remove(&mut app, T_BELOW);
    assert!(!app.guilds.by_id[&GUILD].members.contains_key(&T_BELOW));
}

#[test]
fn ban_body_from_form_defaults() {
    let expected: BanCreateRequest = serde_json::from_str(BAN_BODY).expect("ban body");
    let durations: Vec<_> = BAN_DURATIONS.iter().map(|o| (o.value, o.label)).collect();
    assert_eq!(
        durations,
        [
            (BanDuration::Seconds(0), "Permanent"),
            (BanDuration::Seconds(3600), "1 hour"),
            (BanDuration::Seconds(43_200), "12 hours"),
            (BanDuration::Seconds(86_400), "1 day"),
            (BanDuration::Seconds(259_200), "3 days"),
            (BanDuration::Seconds(432_000), "5 days"),
            (BanDuration::Seconds(604_800), "1 week"),
            (BanDuration::Seconds(1_209_600), "2 weeks"),
            (BanDuration::Seconds(2_592_000), "1 month"),
            (BanDuration::Custom, "Custom…"),
        ]
    );
    let history: Vec<_> = BAN_HISTORY.iter().map(|o| (o.seconds, o.label)).collect();
    assert_eq!(
        history,
        [
            (0, "Don't delete any"),
            (3600, "Previous hour"),
            (21_600, "Previous 6 hours"),
            (43_200, "Previous 12 hours"),
            (86_400, "Previous 24 hours"),
            (259_200, "Previous 3 days"),
            (604_800, "Previous 7 days"),
        ]
    );
    assert_eq!(
        BanForm::default(),
        BanForm {
            duration_seconds: 0,
            delete_message_seconds: 86_400,
            reason: String::new(),
        }
    );
    let mut app = app_as(Actor::Moderator);
    member_action(
        &mut app,
        MemberAction::OpenBan {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    let model = members::modal(&app).expect("ban modal");
    assert_eq!(model.title, "Ban user3#0000");
    assert!(matches!(model.body, ModerationModalBody::Ban));
    let effects = member_action(&mut app, MemberAction::Ban(BanForm::default()));
    let (_, request) = only_api(&effects);
    let ApiRequest::BanMember {
        guild_id,
        user_id,
        request,
    } = request
    else {
        panic!("{request:?}");
    };
    assert_eq!((guild_id, user_id), (GUILD, T_BELOW));
    assert_eq!(request, expected);
    assert_eq!(
        serde_json::to_value(&request).expect("body"),
        serde_json::from_str::<Value>(BAN_BODY).expect("ban body")
    );
}

fn ban_request(form: BanForm) -> BanCreateRequest {
    let mut app = app_as(Actor::Moderator);
    member_action(
        &mut app,
        MemberAction::OpenBan {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    let (_, request) = only_api(&member_action(&mut app, MemberAction::Ban(form)));
    let ApiRequest::BanMember { request, .. } = request else {
        panic!("{request:?}");
    };
    request
}

#[test]
fn custom_ban_duration_clamped() {
    for (asked, sent) in [
        (0, 0),
        (1, 60),
        (59, 60),
        (60, 60),
        (90_000, 90_000),
        (63_072_000, 63_072_000),
        (99_999_999, 63_072_000),
    ] {
        let request = ban_request(BanForm {
            duration_seconds: asked,
            ..BanForm::default()
        });
        assert_eq!(request.ban_duration_seconds, sent, "{asked}");
    }
    let request = ban_request(BanForm {
        duration_seconds: 3600,
        delete_message_seconds: 9_999_999,
        reason: "Spam".to_owned(),
    });
    assert_eq!(request.delete_message_seconds, 604_800);
    assert_eq!(request.reason.as_deref(), Some("Spam"));
    let request = ban_request(BanForm {
        reason: "r".repeat(600),
        ..BanForm::default()
    });
    assert_eq!(request.reason.map(|r| r.chars().count()), Some(512));
}

#[test]
fn failure_texts_by_code() {
    let cases = [
        (
            Some("MISSING_PERMISSIONS"),
            "You don't have the permissions required to perform this action.",
        ),
        (
            Some("UNKNOWN_MEMBER"),
            "Member wasn't found in this community.",
        ),
        (
            Some("TIMEOUT_CANNOT_EXCEED_365_DAYS"),
            "Timeout can't be longer than 365 days from now.",
        ),
        (
            Some("TWO_FACTOR_REQUIRED"),
            "Two-factor authentication is required.",
        ),
        (
            Some("SOMETHING_ELSE"),
            "Failed to time out member. Try again.",
        ),
        (None, "Failed to time out member. Try again."),
    ];
    for (code, text) in cases {
        let mut app = app_as(Actor::Moderator);
        member_action(
            &mut app,
            MemberAction::OpenTimeout {
                guild_id: GUILD,
                user_id: T_BELOW,
            },
        );
        let (id, _) = only_api(&member_action(
            &mut app,
            MemberAction::Timeout {
                duration: Duration::from_secs(60),
                reason: String::new(),
            },
        ));
        app.apply(failed(id, code, "server text"));
        // The modal stays open with the text, ready for another try.
        let model = members::modal(&app).expect("still open");
        assert_eq!(model.error.as_deref(), Some(text), "{code:?}");
        assert!(!model.submitting);
    }
    // The default of each action is its own.
    let mut app = app_as(Actor::Moderator);
    member_action(
        &mut app,
        MemberAction::OpenBan {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    let (id, _) = only_api(&member_action(
        &mut app,
        MemberAction::Ban(BanForm::default()),
    ));
    app.apply(failed(id, None, "Bad"));
    assert_eq!(
        members::modal(&app).and_then(|m| m.error).as_deref(),
        Some("Failed to ban member. Try again.")
    );
    let effects = member_action(
        &mut app,
        MemberAction::RemoveTimeout {
            guild_id: GUILD,
            user_id: T_TIMED_OUT,
            confirmed: true,
        },
    );
    let (id, _) = only_api(&effects);
    app.apply(failed(id, None, "Bad"));
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Failed to remove timeout. Try again.")
    );
    let (id, _) = only_api(&member_action(
        &mut app,
        MemberAction::Kick {
            guild_id: GUILD,
            user_id: T_BELOW,
            confirmed: true,
        },
    ));
    app.apply(failed(id, None, "Bad"));
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Failed to kick member. Try again.")
    );
    // The nickname shows the server's message, as the original's form does.
    member_action(
        &mut app,
        MemberAction::OpenNickname {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    let (id, _) = only_api(&member_action(
        &mut app,
        MemberAction::SetNickname("Ada".to_owned()),
    ));
    app.apply(failed(
        id,
        Some("INVALID_FORM_BODY"),
        "Nickname is not allowed.",
    ));
    assert_eq!(
        members::modal(&app).and_then(|m| m.error).as_deref(),
        Some("Nickname is not allowed.")
    );
}

#[test]
fn modal_closes_on_answer_member_removed_by_event() {
    // The timeout modal closes on its answer, with the original's toast.
    let mut app = app_as(Actor::Moderator);
    member_action(
        &mut app,
        MemberAction::OpenTimeout {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    only_api(&member_action(
        &mut app,
        MemberAction::Timeout {
            duration: Duration::from_secs(60),
            reason: String::new(),
        },
    ));
    let mut answer = member(&app, T_BELOW);
    answer.communication_disabled_until = Some(at("2026-11-15T12:01:00.000Z"));
    app.apply(CoreEvent::Api(ApiResult::MemberUpdated {
        guild_id: GUILD,
        member: Box::new(answer),
    }));
    assert!(app.admin.moderation.is_none());
    assert!(members::modal(&app).is_none());
    assert_eq!(app.admin.toast.as_deref(), Some("Timed out user3#0000"));
    // The store is not changed by the answer: the gateway event does it.
    assert!(member(&app, T_BELOW).communication_disabled_until.is_none());

    // The nickname modal, for oneself.
    member_action(
        &mut app,
        MemberAction::OpenNickname {
            guild_id: GUILD,
            user_id: ME,
        },
    );
    only_api(&member_action(
        &mut app,
        MemberAction::SetNickname("C".to_owned()),
    ));
    app.apply(CoreEvent::Api(ApiResult::OwnMemberUpdated {
        guild_id: GUILD,
        member: Box::new(member(&app, ME)),
    }));
    assert!(app.admin.moderation.is_none());
    assert_eq!(app.admin.toast.as_deref(), Some("Nickname updated"));

    // The ban modal closes on its answer; the member leaves with the events.
    member_action(
        &mut app,
        MemberAction::OpenBan {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    only_api(&member_action(
        &mut app,
        MemberAction::Ban(BanForm::default()),
    ));
    let ban_add = GatewayEvent::from_dispatch(
        "GUILD_BAN_ADD",
        json!({"guild_id": GUILD.0.to_string(), "user": {"id": T_BELOW.0.to_string()}}),
    )
    .expect("ban add");
    app.apply(CoreEvent::Gateway(ban_add));
    member_remove(&mut app, T_BELOW);
    // Still open: a ban does not need the member.
    assert!(members::modal(&app).is_some());
    app.apply(CoreEvent::Api(ApiResult::MemberBanned {
        guild_id: GUILD,
        user_id: T_BELOW,
    }));
    assert!(app.admin.moderation.is_none());
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Banned user3#0000 from the community")
    );
    assert!(!app.guilds.by_id[&GUILD].members.contains_key(&T_BELOW));

    // A member who leaves while their timeout or nickname modal is open closes it.
    member_action(
        &mut app,
        MemberAction::OpenTimeout {
            guild_id: GUILD,
            user_id: T_TIMED_OUT,
        },
    );
    assert!(app.admin.moderation.is_some());
    member_remove(&mut app, T_TIMED_OUT);
    assert!(app.admin.moderation.is_none());

    // "Cancel" closes and forgets the error.
    let mut app = app_as(Actor::Moderator);
    member_action(
        &mut app,
        MemberAction::OpenBan {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    );
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::CloseModal)));
    assert!(app.admin.moderation.is_none());
    assert!(members::modal(&app).is_none());
}

#[test]
fn uncached_target_is_fetched_first() {
    let mut app = app_as(Actor::Moderator);
    assert!(members::caps(&app, GUILD, ADA).is_none());
    let effects = member_action(
        &mut app,
        MemberAction::OpenTimeout {
            guild_id: GUILD,
            user_id: ADA,
        },
    );
    let (_, request) = only_api(&effects);
    assert!(matches!(
        request,
        ApiRequest::FetchProfile {
            user_id: ADA,
            guild_id: Some(GUILD)
        }
    ));
    assert!(app.admin.moderation.is_none());
    assert!(members::modal(&app).is_none());
    let profile: UserProfileResponse = serde_json::from_str(PROFILE).expect("profile");
    assert!(profile.guild_member.is_some());
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: ADA,
        guild_id: Some(GUILD),
        profile: Box::new(profile.clone()),
    }));
    assert_eq!(
        app.admin.moderation,
        Some(ModerationModal::Timeout {
            guild_id: GUILD,
            user_id: ADA
        })
    );
    let caps = members::caps(&app, GUILD, ADA).expect("now known");
    assert_eq!(caps.timeout, TimeoutCap::Timeout);
    assert!(caps.kick && caps.ban && caps.nickname);

    // Someone who is not a member: the ban opens anyway, the others do not.
    let mut not_member = profile;
    not_member.guild_member = None;
    let mut app = app_as(Actor::Moderator);
    only_api(&member_action(
        &mut app,
        MemberAction::OpenNickname {
            guild_id: GUILD,
            user_id: ADA,
        },
    ));
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: ADA,
        guild_id: Some(GUILD),
        profile: Box::new(not_member.clone()),
    }));
    assert!(app.admin.moderation.is_none());
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Member wasn't found in this community.")
    );
    only_api(&member_action(
        &mut app,
        MemberAction::OpenBan {
            guild_id: GUILD,
            user_id: ADA,
        },
    ));
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: ADA,
        guild_id: Some(GUILD),
        profile: Box::new(not_member),
    }));
    assert_eq!(
        app.admin.moderation,
        Some(ModerationModal::Ban {
            guild_id: GUILD,
            user_id: ADA
        })
    );
    // A failed fetch opens nothing.
    let mut app = app_as(Actor::Moderator);
    let (id, _) = only_api(&member_action(
        &mut app,
        MemberAction::OpenTimeout {
            guild_id: GUILD,
            user_id: ADA,
        },
    ));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert!(app.admin.moderation.is_none());
    // A cached member opens at once, without a request.
    let mut app = app_as(Actor::Moderator);
    no_api(&member_action(
        &mut app,
        MemberAction::OpenTimeout {
            guild_id: GUILD,
            user_id: T_BELOW,
        },
    ));
    assert!(app.admin.moderation.is_some());
}
