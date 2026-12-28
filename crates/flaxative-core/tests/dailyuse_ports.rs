//! The daily-use ports (Daily use plan, Task 11a): the new actions, events, effects, REST
//! requests and answers, the store confirms and the menu types. They do nothing yet; the
//! tasks that fill them test their behaviour.

use std::time::Duration;

use flaxative_core::chat::{Confirm, EmojiRef, RelationshipConfirm};
use flaxative_core::keynav::KeyNav;
use flaxative_core::menus::{self, MenuItem, MenuItemId, MenuItemKind, MenuModel, MenuRow};
use flaxative_core::notif_settings;
use flaxative_core::presence::OwnPresence;
use flaxative_core::selectors::{DmWelcome, dm_welcome, friend_picker};
use flaxative_core::social::{self, AddFriendState};
use flaxative_core::switcher::Switcher;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, CustomStatusDraft, Effect,
    FriendAction, FriendSurface, FriendsTab, GuildKey, GuildNotifChange, IdKind, IdleState,
    InviteAction, InviteSettings, MediaItem, MuteDuration, MuteTarget, Notification,
    OverrideChange, ProfileTab, ReportAction, StatusDuration, UserAction, WindowCommand,
};
use fluxer_proto::models::{
    InviteResponse, MessageNotifications, RelationshipType, UserGuildSettings, UserNote,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, UserStatus, WellKnown};
use secrecy::SecretString;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const INVITE_GUILD: &str = include_str!("../../../fixtures/rest/invite_guild.json");
const GUILD_SETTINGS: &str = include_str!("../../../fixtures/rest/user_guild_settings.json");

/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The DM with Ada of the `READY` fixture.
const DM_WITH_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
const ATTACHMENT: Snowflake = Snowflake(1_554_250_000_000_000_009);

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// A store that is logged in and has received `READY`.
fn app() -> App {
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
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

fn item(id: &'static str) -> MenuItem {
    MenuItem::action(id, id, UserAction::CopyId(IdKind::User, ADA))
}

fn ids(model: &MenuModel) -> Vec<&str> {
    model
        .flatten()
        .iter()
        .map(|row| match row {
            MenuRow::Item(item) => item.id.as_str(),
            MenuRow::Separator => "---",
        })
        .collect()
}

#[test]
fn menu_flatten_drops_empty_groups_and_separators() {
    // Empty groups anywhere: none of them leaves a separator behind.
    let model = MenuModel {
        groups: vec![
            vec![],
            vec![item("a"), item("b")],
            vec![],
            vec![],
            vec![item("c")],
            vec![],
        ],
    };
    assert_eq!(ids(&model), ["a", "b", "---", "c"]);

    // One group: no separator at all.
    let model = MenuModel {
        groups: vec![vec![item("a")]],
    };
    assert_eq!(ids(&model), ["a"]);

    // Nothing at all.
    let model = MenuModel {
        groups: vec![vec![], vec![]],
    };
    assert!(model.flatten().is_empty());
    assert!(model.is_empty());
    assert!(MenuModel::default().flatten().is_empty());

    // The rows keep what they were built with.
    let mute = MenuItem {
        id: MenuItemId::from("mute"),
        label: "Mute channel".to_owned(),
        kind: MenuItemKind::Submenu {
            items: MuteDuration::ALL
                .iter()
                .map(|duration| {
                    MenuItem::action(
                        "mute-duration",
                        "For …",
                        UserAction::Mute(MuteTarget::Channel(TEXT), *duration),
                    )
                })
                .collect(),
            on_press: Some(UserAction::Mute(
                MuteTarget::Channel(TEXT),
                MuteDuration::Forever,
            )),
        },
        danger: false,
        hint: None,
    };
    let leave = MenuItem::action(
        "leave",
        "Leave community",
        UserAction::LeaveGuild {
            guild_id: GUILD,
            confirmed: false,
        },
    )
    .with_danger()
    .with_hint("Muted");
    let model = MenuModel {
        groups: vec![vec![mute], vec![], vec![leave]],
    };
    let rows = model.flatten();
    assert_eq!(rows.len(), 3);
    let MenuRow::Item(first) = rows[0] else {
        panic!("a row first");
    };
    assert!(
        matches!(&first.kind, MenuItemKind::Submenu { items, on_press: Some(_) } if items.len() == 9)
    );
    assert!(matches!(rows[1], MenuRow::Separator));
    let MenuRow::Item(last) = rows[2] else {
        panic!("a row last");
    };
    assert!(last.danger);
    assert_eq!(last.hint.as_deref(), Some("Muted"));
    assert_eq!(last.label, "Leave community");
}

#[test]
fn mute_and_status_durations_in_menu_order() {
    // `TimeWindowPresets.ts:82-139`: the mute submenu, then "Until I turn it back on".
    assert_eq!(
        MuteDuration::ALL.map(MuteDuration::as_duration),
        [
            Some(Duration::from_secs(15 * 60)),
            Some(Duration::from_secs(30 * 60)),
            Some(Duration::from_secs(3600)),
            Some(Duration::from_secs(3 * 3600)),
            Some(Duration::from_secs(4 * 3600)),
            Some(Duration::from_secs(8 * 3600)),
            Some(Duration::from_secs(24 * 3600)),
            Some(Duration::from_secs(3 * 86400)),
            None,
        ]
    );
    // The status expiry submenu after "Until I change it" (`None`).
    assert_eq!(
        StatusDuration::ALL.map(StatusDuration::as_duration),
        [
            Duration::from_secs(15 * 60),
            Duration::from_secs(30 * 60),
            Duration::from_secs(3600),
            Duration::from_secs(3 * 3600),
            Duration::from_secs(4 * 3600),
            Duration::from_secs(8 * 3600),
            Duration::from_secs(24 * 3600),
            Duration::from_secs(3 * 86400),
        ]
    );
    // The invite modal opens with 7 days and no limit (`InviteModal.tsx`).
    assert_eq!(
        InviteSettings::default(),
        InviteSettings {
            max_age: 604_800,
            max_uses: 0,
            temporary: false,
        }
    );
    assert_eq!(GuildKey::from(None), GuildKey::Me);
    assert_eq!(GuildKey::from(Some(GUILD)), GuildKey::Guild(GUILD));
    assert_eq!(FriendsTab::default(), FriendsTab::Online);
}

/// The confirms Task 11a adds to the store.
fn new_confirms() -> Vec<Confirm> {
    let mut confirms: Vec<Confirm> = [
        RelationshipConfirm::Accept,
        RelationshipConfirm::Ignore,
        RelationshipConfirm::Cancel,
        RelationshipConfirm::Remove,
        RelationshipConfirm::Block,
        RelationshipConfirm::Unblock,
    ]
    .into_iter()
    .map(|action| Confirm::Relationship {
        action,
        user_id: ADA,
    })
    .collect();
    confirms.extend([
        Confirm::OpenBlockedDm { user_id: ADA },
        Confirm::CloseDm { channel_id: TEXT },
        Confirm::LeaveGroup { channel_id: TEXT },
        Confirm::LeaveGuild { guild_id: GUILD },
        Confirm::DeleteAttachment {
            channel_id: TEXT,
            message_id: MESSAGE,
            attachment_id: ATTACHMENT,
        },
    ]);
    confirms
}

#[test]
fn new_confirm_variants_close_with_close_confirm() {
    let mut app = app();
    for confirm in new_confirms() {
        app.chat.confirm = Some(confirm.clone());
        let effects = app.apply(CoreEvent::User(UserAction::CloseConfirm));
        assert!(effects.is_empty(), "{confirm:?}: {effects:?}");
        assert!(app.chat.confirm.is_none(), "{confirm:?} is still open");
    }
}

/// Every action Task 11a adds (`MessageUser` and `CloseDm`, which it only reshapes, are in
/// [`existing_tests_untouched`]).
#[expect(clippy::too_many_lines, reason = "one entry per new action")]
fn every_new_action() -> Vec<UserAction> {
    let user = ADA;
    let mut actions = vec![
        UserAction::Mute(MuteTarget::Guild(GUILD), MuteDuration::Minutes(15)),
        UserAction::Mute(MuteTarget::Category(TEXT), MuteDuration::Hours(1)),
        UserAction::Mute(MuteTarget::Channel(TEXT), MuteDuration::Days(3)),
        UserAction::Mute(MuteTarget::Dm(TEXT), MuteDuration::Forever),
        UserAction::Unmute(MuteTarget::Channel(TEXT)),
        UserAction::SetHideMutedChannels {
            guild_id: GUILD,
            hide: true,
        },
        UserAction::MarkCategoryRead(TEXT),
        UserAction::MarkGuildRead(GUILD),
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: Some(StatusDuration::Hours(1)),
        },
        UserAction::SetStatus {
            status: UserStatus::Online,
            duration: None,
        },
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: "Gone fishing".to_owned(),
            emoji: Some(EmojiRef::Unicode("🎣".to_owned())),
            clear_after: Some(StatusDuration::Hours(24)),
        })),
        UserAction::SetCustomStatus(None),
        UserAction::OpenStatusPopout,
        UserAction::CloseStatusPopout,
        UserAction::OpenFriends(FriendsTab::Pending),
        UserAction::FriendsSearch("ada".to_owned()),
        // `Invite`, `AddGuild` and `LeaveGuild` act since Daily use 16a and 16b
        // (`tests/invites.rs`, `tests/guild_membership.rs`).
        UserAction::LeaveGroup {
            channel_id: TEXT,
            silent: true,
            confirmed: false,
        },
        UserAction::PinDm {
            channel_id: TEXT,
            pin: true,
        },
        UserAction::CopyId(IdKind::User, user),
        UserAction::CopyId(IdKind::Channel, TEXT),
        UserAction::CopyId(IdKind::Category, TEXT),
        UserAction::CopyId(IdKind::Guild, GUILD),
        UserAction::CopyChannelLink(TEXT),
        UserAction::ToggleCategory { channel_id: TEXT },
        UserAction::CollapseAllCategories {
            guild_id: GUILD,
            collapse: true,
        },
        // `SetDefaultHideMutedChannels` writes since Daily use 22c (`tests/trusted_domains.rs`).
        UserAction::Report(ReportAction::Open {
            channel_id: TEXT,
            message_id: MESSAGE,
        }),
        UserAction::Report(ReportAction::Choose("spam".to_owned())),
        UserAction::Report(ReportAction::ToggleItem("item".to_owned())),
        UserAction::Report(ReportAction::Next),
        UserAction::Report(ReportAction::Back),
        UserAction::Report(ReportAction::Submit),
        UserAction::Report(ReportAction::OpenLink),
        UserAction::Report(ReportAction::BlockAuthor),
        UserAction::Report(ReportAction::Close),
        UserAction::OpenProfileModal {
            user_id: user,
            guild_id: Some(GUILD),
            tab: ProfileTab::MutualFriends,
        },
        UserAction::CloseProfileModal,
        UserAction::SaveNote {
            user_id: user,
            note: "met at the book club".to_owned(),
        },
        UserAction::DeleteAttachment {
            channel_id: TEXT,
            message_id: MESSAGE,
            attachment_id: ATTACHMENT,
            confirmed: false,
        },
        UserAction::FavoriteAttachment {
            channel_id: TEXT,
            message_id: MESSAGE,
            media: MediaItem::Attachment(ATTACHMENT),
            name: "cat".to_owned(),
            alt_text: None,
            tags: vec!["cats".to_owned()],
        },
        UserAction::CopyAttachmentImage {
            channel_id: TEXT,
            message_id: MESSAGE,
            media: MediaItem::Embed(0),
        },
        UserAction::ForwardAttachment {
            channel_id: TEXT,
            message_id: MESSAGE,
            media: MediaItem::Attachment(ATTACHMENT),
            destinations: vec![TEXT],
            comment: String::new(),
        },
        UserAction::MentionUser {
            user_id: user,
            channel_id: None,
        },
        UserAction::NotificationClicked {
            channel_id: TEXT,
            message_id: MESSAGE,
            scope: None,
        },
        UserAction::SeekAttachment {
            message_id: MESSAGE,
            attachment_id: ATTACHMENT,
            fraction: 0.5,
        },
        UserAction::CycleAttachmentRate {
            message_id: MESSAGE,
            attachment_id: ATTACHMENT,
        },
        UserAction::DismissModerationFailure,
    ];
    for change in [
        GuildNotifChange::Level(MessageNotifications::OnlyMentions),
        GuildNotifChange::SuppressEveryone(true),
        GuildNotifChange::SuppressRoles(true),
        GuildNotifChange::MobilePush(false),
        GuildNotifChange::Mute(true),
        GuildNotifChange::Override {
            channel_id: TEXT,
            change: OverrideChange::Add,
        },
        GuildNotifChange::Override {
            channel_id: TEXT,
            change: OverrideChange::Level(MessageNotifications::NoMessages),
        },
        GuildNotifChange::Override {
            channel_id: TEXT,
            change: OverrideChange::Mute(true),
        },
        GuildNotifChange::RemoveOverride { channel_id: TEXT },
    ] {
        actions.push(UserAction::SetGuildNotifications {
            guild: GuildKey::Guild(GUILD),
            change,
        });
    }
    for surface in [
        FriendSurface::FriendsRow,
        FriendSurface::DmWelcome,
        FriendSurface::Menu,
        FriendSurface::BlockedList,
    ] {
        for action in [
            FriendAction::SendByTag("ada#0001".to_owned()),
            FriendAction::Send(user),
            FriendAction::Accept(user),
            FriendAction::Ignore(user),
            FriendAction::Cancel(user),
            FriendAction::Remove(user),
            FriendAction::Block(user),
            FriendAction::Unblock(user),
            FriendAction::SetNickname(user, Some("Ada".to_owned())),
        ] {
            actions.push(UserAction::Friend {
                action,
                surface,
                confirmed: false,
            });
        }
    }
    // The quick switcher acts since Daily use 19 (`tests/switcher.rs`), the navigation keys
    // since Daily use 20 (`tests/keynav.rs`).
    actions
}

#[test]
fn new_actions_are_ignored_until_implemented() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::SelectChannel(TEXT)));
    for action in every_new_action() {
        // Daily use 12 gave the mutes and the notification settings their behaviour
        // (`tests/notif_settings.rs`), Daily use 14 the status writes
        // (`tests/own_presence.rs`), Daily use 15 the friend actions and leaving a group
        // (`tests/social.rs`, `tests/friends_page.rs`), Daily use 17 the channel, category
        // and guild menus' actions (`tests/menus_channel_guild.rs`), Daily use 23 the
        // profile modal, notes and reports (`tests/profile_full.rs`, `tests/report_flow.rs`).
        if matches!(
            action,
            UserAction::Mute(..)
                | UserAction::Unmute(_)
                | UserAction::SetGuildNotifications { .. }
                | UserAction::SetStatus { .. }
                | UserAction::SetCustomStatus(_)
                | UserAction::Friend { .. }
                | UserAction::OpenFriends(_)
                | UserAction::FriendsSearch(_)
                | UserAction::LeaveGroup { .. }
                | UserAction::SetHideMutedChannels { .. }
                | UserAction::MarkCategoryRead(_)
                | UserAction::MarkGuildRead(_)
                | UserAction::CopyId(..)
                | UserAction::CopyChannelLink(_)
                | UserAction::ToggleCategory { .. }
                | UserAction::CollapseAllCategories { .. }
                // Daily use 18: mentions, pinned and closed DMs (`tests/menus_user_dm.rs`).
                | UserAction::MentionUser { .. }
                | UserAction::PinDm { .. }
                | UserAction::CloseDm { .. }
                // Daily use 24: a notification click raises and jumps
                // (`tests/notification_icon.rs`).
                | UserAction::NotificationClicked { .. }
                // Daily use 23: the profile modal, notes and reports.
                | UserAction::Report(_)
                | UserAction::OpenProfileModal { .. }
                | UserAction::SaveNote { .. }
        ) {
            continue;
        }
        let effects = app.apply(CoreEvent::User(action.clone()));
        assert!(effects.is_empty(), "{action:?} did something: {effects:?}");
        assert!(app.chat.confirm.is_none(), "{action:?} opened a confirm");
    }

    // So are the new events and answers.
    let invite: InviteResponse = serde_json::from_str(INVITE_GUILD).expect("invite fixture");
    let settings: UserGuildSettings =
        serde_json::from_str(GUILD_SETTINGS).expect("guild settings fixture");
    // Daily use 12 stores the answer (and times its mute); it never writes back.
    let effects = app.apply(CoreEvent::Api(ApiResult::GuildSettingsPatched(Box::new(
        settings,
    ))));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Api { .. })),
        "{effects:?}"
    );
    // Daily use 14 turns idle input into op 3 (`tests/own_presence.rs`); nothing else.
    let effects = app.apply(CoreEvent::Idle(IdleState {
        idle_for: Duration::from_secs(700),
    }));
    assert!(
        effects
            .iter()
            .all(|effect| matches!(effect, Effect::SendGateway(_))),
        "{effects:?}"
    );
    for event in [
        CoreEvent::Api(ApiResult::Invite {
            code: invite.code.clone(),
            invite: Box::new(invite),
        }),
        // `InviteAccepted` opens the invite's channel since Daily use 16a.
        CoreEvent::Api(ApiResult::FriendRequestSent { user_id: ADA }),
        CoreEvent::Api(ApiResult::FriendRequestAccepted { user_id: ADA }),
        CoreEvent::Api(ApiResult::UserBlocked { user_id: ADA }),
        CoreEvent::Api(ApiResult::RelationshipRemoved { user_id: ADA }),
        CoreEvent::Api(ApiResult::UserNote {
            user_id: ADA,
            note: UserNote {
                note: Some("hello".to_owned()),
            },
        }),
        CoreEvent::Api(ApiResult::NoteSaved { user_id: ADA }),
        CoreEvent::Api(ApiResult::DmPinned {
            channel_id: TEXT,
            pinned: true,
        }),
        // `GuildLeft` removes the guild since Daily use 16b.
    ] {
        let effects = app.apply(event.clone());
        assert!(effects.is_empty(), "{event:?} did something: {effects:?}");
    }
    assert!(app.guilds.by_id.contains_key(&GUILD));
}

#[test]
fn notification_icon_and_window_raise_exist() {
    let notification = Notification {
        title: "Ada".to_owned(),
        body: "hi".to_owned(),
        channel_id: TEXT,
        message_id: MESSAGE,
        scope: None,
        icon: None,
    };
    assert!(notification.icon.is_none());
    let effect = Effect::Window(WindowCommand::Raise);
    assert!(matches!(effect, Effect::Window(WindowCommand::Raise)));
    let request = ApiRequest::PatchUserGuildSettings {
        guild: GuildKey::Me,
        patch: Box::default(),
    };
    assert!(matches!(
        request,
        ApiRequest::PatchUserGuildSettings {
            guild: GuildKey::Me,
            ..
        }
    ));
}

#[test]
fn existing_tests_untouched() {
    // `MarkRead` and `CloseConfirm` are kept as they were.
    let mut app = app();
    let effects = app.apply(CoreEvent::User(UserAction::MarkRead(TEXT)));
    assert!(
        effects
            .iter()
            .all(|effect| matches!(effect, Effect::Api { req: ApiRequest::Ack { channel_id, .. }, .. } if *channel_id == TEXT)
                // Reading the channel updates the app badge (Desktop shell plan, Task 13).
                || matches!(effect, Effect::Shell(flaxative_core::shell::ShellCommand::SetBadge(_)))),
        "{effects:?}"
    );
    app.chat.confirm = Some(Confirm::Delete {
        channel_id: TEXT,
        message_id: MESSAGE,
    });
    app.apply(CoreEvent::User(UserAction::CloseConfirm));
    assert!(app.chat.confirm.is_none());

    // `MessageUser` selects the DM with Ada as before, confirmed or not (the blocked-user
    // confirm is Daily use 18's).
    for confirmed in [false, true] {
        let mut app = self::app();
        app.apply(CoreEvent::User(UserAction::MessageUser {
            user_id: ADA,
            confirmed,
        }));
        assert_eq!(app.ui.selected_channel, Some(DM_WITH_ADA));
        assert!(app.chat.confirm.is_none());
    }

    // `CloseDm` on a guild channel does nothing, as before.
    let effects = app.apply(CoreEvent::User(UserAction::CloseDm {
        channel_id: TEXT,
        confirmed: false,
    }));
    assert!(effects.is_empty());
}

// Daily use 11b: the state skeleton (new domains, stub reducers and selectors) and the
// relationships moved from `chat::dms` to `social`.

const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");
/// The category of the `READY` fixture's guild (any id serves the stubs).
const CATEGORY: Snowflake = Snowflake(1_554_245_923_565_993_983);

fn logged_out() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

#[test]
fn state_defaults() {
    for app in [logged_out(), app()] {
        assert!(app.notif_settings.by_guild.is_empty());
        assert_eq!(app.social.friends_tab, FriendsTab::Online);
        assert!(app.social.search.is_empty());
        assert_eq!(app.social.add_friend, AddFriendState::default());
        assert!(app.invites.cache.is_empty());
        assert!(app.invites.modal.is_none());
        assert!(app.invites.create.is_none());
        assert!(app.invites.add_guild.is_none());
        assert_eq!(app.switcher, Switcher::default());
        assert!(!app.switcher.open);
        assert!(app.switcher.recent_visits.is_empty());
        assert_eq!(app.keynav, KeyNav::default());
        assert!(app.report.is_none());
        // Daily use 14: the presence of `READY` has been sent; nothing else is set.
        let sent_aside = OwnPresence {
            last_sent: None,
            ..app.presence.me.clone()
        };
        assert_eq!(sent_aside, OwnPresence::default());
        assert_eq!(app.presence.me.chosen, UserStatus::Online);
        assert!(app.profiles.notes.is_empty());
        assert!(app.profiles.modal.is_none());
    }
    // Logged out, nobody's relationships are known.
    assert!(logged_out().social.relationships.is_empty());
}

#[test]
fn stubs_emit_nothing() {
    let mut app = app();
    let frame: serde_json::Value = serde_json::from_str(MESSAGE_CREATE).expect("fixture");
    let message: fluxer_proto::Message =
        serde_json::from_value(frame["d"].clone()).expect("message");

    // The notification settings answer the defaults until Daily use 12 and 13.
    assert!(!notif_settings::is_muted(&app, TEXT));
    assert!(!notif_settings::is_muted(&app, DM_WITH_ADA));
    for target in [
        MuteTarget::Guild(GUILD),
        MuteTarget::Category(CATEGORY),
        MuteTarget::Channel(TEXT),
        MuteTarget::Dm(DM_WITH_ADA),
    ] {
        assert_eq!(notif_settings::muted_until(&app, target), None);
    }
    assert_eq!(
        notif_settings::level(&app, TEXT),
        MessageNotifications::AllMessages
    );
    assert!(!notif_settings::mentions_me(&app, &message));
    assert!(!notif_settings::is_collapsed(&app, CATEGORY));

    // The channel, category and guild menus are filled since Daily use 17
    // (`tests/menus_channel_guild.rs`), the user and DM menus since Daily use 18
    // (`tests/menus_user_dm.rs`).
    // The mute row is filled since Daily use 12 (`tests/notif_settings.rs`).
    let mute = menus::mute::item(&app, MuteTarget::Channel(TEXT), "Mute channel");
    assert_eq!(mute.label, "Mute channel");
    assert!(
        matches!(&mute.kind, MenuItemKind::Submenu { items, on_press: Some(_) } if items.len() == 9)
    );

    // The new domains' reducers see every event and do nothing yet.
    for action in [
        UserAction::OpenFriends(FriendsTab::Pending),
        UserAction::FriendsSearch("ada".to_owned()),
        // The report flow is Daily use 23's (`tests/report_flow.rs`).
        UserAction::Invite(InviteAction::Close),
    ] {
        let effects = app.apply(CoreEvent::User(action.clone()));
        assert!(effects.is_empty(), "{action:?} did something: {effects:?}");
    }
    assert!(app.invites.cache.is_empty());
    // The friends page tab and search are kept since Daily use 15 (`tests/friends_page.rs`).
    assert_eq!(app.social.friends_tab, FriendsTab::Pending);
    assert_eq!(app.social.search, "ada");
}

#[test]
fn relationships_still_reach_friend_picker() {
    let mut app = app();
    // `READY`'s relationships are in `social` now: Ada is a friend.
    assert_eq!(
        social::relationship(&app, ADA).map(|r| r.r#type),
        Some(RelationshipType::Friend)
    );
    assert_eq!(
        app.social.relationship(ADA).map(|r| r.r#type),
        Some(RelationshipType::Friend)
    );
    let names = |app: &App| -> Vec<String> {
        friend_picker(app, "")
            .friends
            .into_iter()
            .map(|row| row.name)
            .collect()
    };
    assert_eq!(names(&app), vec!["Ada L.".to_owned()]);
    // The picker's own reducer reads them through `social` too.
    app.apply(CoreEvent::User(UserAction::OpenFriendPicker(None)));
    app.apply(CoreEvent::User(UserAction::ToggleFriendPick(ADA)));
    assert_eq!(friend_picker(&app, "").selected, vec![ADA]);

    // `GET /users/@me/relationships` replaces them, and logging out forgets them.
    app.apply(CoreEvent::Api(ApiResult::Relationships(Vec::new())));
    assert!(social::relationship(&app, ADA).is_none());
    assert!(names(&app).is_empty());
    app.apply(CoreEvent::Api(ApiResult::Relationships(
        ready().relationships.clone(),
    )));
    assert_eq!(names(&app), vec!["Ada L.".to_owned()]);
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.social.relationships.is_empty());
}

#[test]
fn dm_list_friend_flag_unchanged() {
    let app = app();
    match dm_welcome(&app, DM_WITH_ADA) {
        Some(DmWelcome::Dm { relationship, .. }) => {
            assert_eq!(relationship, Some(RelationshipType::Friend));
        }
        other => panic!("expected a DM welcome, got {other:?}"),
    }
}
