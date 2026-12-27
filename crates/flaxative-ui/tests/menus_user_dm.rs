//! The user, member and DM context menus (Daily use plan, Task 31; spec §3.2 (e), (f)),
//! against the devserver `dailyuse` scenario's READY (`fixtures/gateway/dailyuse_ready.json`):
//! charlie (the user, a moderator of Forked), ada, grace and linus friends, hedy an incoming
//! request, nova an outgoing one, mallory blocked; the DM with ada and the group "Weekend
//! plans" (charlie owns it).
//!
//! A right press on a member row, a message author, a user mention or a DM row opens the menu
//! that `flaxative_core::menus` builds; its rows act through the store, the relationship ones
//! asking first through the generic confirm (Task 33) and skipping it with Shift only where
//! `social::confirm_rule` says so. "Change friend nickname" opens its modal. The voice
//! participant menu gains "Mention" and "Message" from the same builder (#476).

use std::collections::{BTreeSet, HashSet};

use flaxative_core::chat::Confirm;
use flaxative_core::menus::{MenuRow, UserMenuContext};
use flaxative_core::{App, CoreEvent, Effect, FriendAction, FriendSurface, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::menus::{self, Target};
use flaxative_ui::screens::main::modals::friend_nickname;
use flaxative_ui::screens::main::{self, Message, messages, participant_menu};
use flaxative_ui::widgets::message_row::{self, RowCtx};
use flaxative_ui::widgets::rich_text::{self, RenderCtx};
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::{Point, mouse};

mod common;
mod headless;
use common::{
    ADA, BOB, CHARLIE, DM_ADA, GENERAL, GRACE, GROUP_DM, GUILD, HEDY, LINUS, MALLORY, NEW, NOVA,
    dailyuse_app, message, user,
};
use headless::Harness;

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

/// Where the menus open.
const AT: Point = Point::new(200.0, 120.0);

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

/// The `dailyuse` READY with Forked's #general open and one message from `author` in it.
fn general_with_message_from(author: u64) -> App {
    let mut app = dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![message(NEW, author, "2026-11-14T10:00:00Z", "hello there")],
    }));
    app
}

/// The labels of the open menu, separators as `"-"`.
fn labels(app: &App, local: &Local) -> Vec<String> {
    let open = local.account.menus.open.as_ref().expect("an open menu");
    menus::model(app, open.target)
        .flatten()
        .into_iter()
        .map(|row| match row {
            MenuRow::Item(item) => item.label.clone(),
            MenuRow::Separator => "-".to_owned(),
        })
        .collect()
}

/// The index of the row labelled `label` among the open menu's drawn rows.
fn row(app: &App, local: &Local, label: &str) -> usize {
    labels(app, local)
        .iter()
        .position(|row| row == label)
        .unwrap_or_else(|| panic!("no row {label:?} in {:?}", labels(app, local)))
}

/// Opens the menu of `target` through the main screen.
fn open(app: &App, local: &mut Local, target: Target) {
    let actions = main::update(
        local,
        Message::Menus(menus::Message::Open {
            target,
            position: AT,
        }),
        app,
    );
    assert!(actions.is_empty());
}

/// Picks the row labelled `label` of the open menu, Shift held or not.
fn pick(app: &App, local: &mut Local, label: &str, shift: bool) -> Vec<UserAction> {
    let index = row(app, local, label);
    local.account.messages.actions.shift = shift;
    main::update(local, Message::Menus(menus::Message::Pick(index)), app)
}

#[test]
fn author_right_press_carries_message_for_report() {
    let app = general_with_message_from(ADA);
    let record = app.messages.by_channel[&GENERAL]
        .items
        .get(&Snowflake(NEW))
        .expect("ada's message");
    let spoilers = BTreeSet::new();
    let attachments = HashSet::new();
    let ctx = RowCtx {
        app: &app,
        guild: Some(GUILD),
        utc_offset: time::UtcOffset::UTC,
        now_unix: 0,
        media: None,
        nodes: None,
        revealed_spoilers: &spoilers,
        revealed_attachments: &attachments,
        selection: flaxative_ui::widgets::text_selection::RowSelection::Off,
        poll: None,
    };
    // A right press on the author's avatar asks for her menu, where the pointer is.
    let mut harness = Harness::new();
    let mut frame = harness.frame(message_row::view(record, false, &ctx));
    let pressed = harness.click(&mut frame, Point::new(36.0, 20.0), mouse::Button::Right);
    assert!(
        pressed.iter().any(|message| matches!(
            message,
            message_row::Message::OpenUserMenu { user_id, .. } if *user_id == Snowflake(ADA)
        )),
        "{pressed:?}"
    );
    assert!(matches!(
        message_row::author_menu(record, AT),
        Some(message_row::Message::OpenUserMenu { user_id, position })
            if user_id == Snowflake(ADA) && position == AT
    ));

    // The message view passes the message on, so the menu can report it.
    let mut local = Local::default();
    let actions = main::update(
        &mut local,
        Message::Messages(messages::Message::OpenUserMenu {
            user_id: Snowflake(ADA),
            channel_id: GENERAL,
            message: Some(Snowflake(NEW)),
            position: AT,
        }),
        &app,
    );
    assert!(actions.is_empty());
    let opened = local.account.menus.open.clone().expect("the menu");
    assert_eq!(
        opened.target,
        Target::User(UserMenuContext {
            user_id: Snowflake(ADA),
            guild_id: Some(GUILD),
            channel_id: Some(GENERAL),
            message: Some((GENERAL, Snowflake(NEW))),
        })
    );
    assert_eq!(opened.position, AT);
    assert_eq!(
        labels(&app, &local).last().map(String::as_str),
        Some("Copy user ID")
    );
    assert_actions!(
        pick(&app, &mut local, "Report message", false),
        [UserAction::Report(flaxative_core::ReportAction::Open {
            channel_id: GENERAL,
            message_id: Snowflake(NEW),
        })]
    );
    assert!(local.account.menus.open.is_none(), "a pick closes the menu");

    // From the member list there is no message to report.
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(ADA))),
    );
    assert!(
        !labels(&app, &local)
            .iter()
            .any(|row| row == "Report message")
    );
    assert_eq!(
        local.account.menus.open.as_ref().map(|open| open.target),
        Some(Target::User(UserMenuContext {
            user_id: Snowflake(ADA),
            guild_id: Some(GUILD),
            channel_id: Some(GENERAL),
            message: None,
        }))
    );
}

#[test]
fn mention_right_press() {
    let app = general_with_message_from(ADA);
    let content = format!("hi <@{GRACE}> and <@{MALLORY}>");
    let nodes = rich_text::parse_message(&content);
    let revealed = BTreeSet::new();
    let name = |id: Snowflake| {
        if id == Snowflake(GRACE) {
            "grace".to_owned()
        } else {
            "someone".to_owned()
        }
    };
    let none = |_: Snowflake| String::new();
    let no_color = |_: Snowflake| None;
    let ctx = RenderCtx {
        resolve_user: &name,
        resolve_channel: &none,
        resolve_role: &none,
        resolve_role_color: &no_color,
        revealed_spoilers: &revealed,
        utc_offset: time::UtcOffset::UTC,
        now_unix: 0,
        emoji: None,
        animate_emoji: false,
        display: Default::default(),
    };
    // The span model knows whose mention a pill is.
    let spans = rich_text::spans(&nodes, &ctx);
    let pill = spans
        .iter()
        .find(|span| span.text == "@grace")
        .expect("grace's pill");
    assert_eq!(pill.user, Some(Snowflake(GRACE)));

    // A right press on the pill asks for grace's menu; one on the plain text does not.
    let mut harness = Harness::new();
    let mut frame = harness.frame(rich_text::rich_text(&nodes, &ctx));
    let pressed = harness.click(&mut frame, Point::new(40.0, 10.0), mouse::Button::Right);
    assert!(
        pressed.iter().any(|message| matches!(
            message,
            rich_text::Message::UserMenu { user_id, .. } if *user_id == Snowflake(GRACE)
        )),
        "{pressed:?}"
    );
    let mut frame = harness.frame(rich_text::rich_text(&nodes, &ctx));
    let pressed = harness.click(&mut frame, Point::new(4.0, 10.0), mouse::Button::Right);
    assert!(pressed.is_empty(), "{pressed:?}");

    // A mention opens the menu of the channel's guild, without the message
    // (`MentionRenderer.tsx`: no channel, no message).
    let mut local = Local::default();
    let actions = main::update(
        &mut local,
        Message::Messages(messages::Message::RichText {
            message: Snowflake(NEW),
            event: rich_text::Message::UserMenu {
                user_id: Snowflake(GRACE),
                position: AT,
            },
        }),
        &app,
    );
    assert!(actions.is_empty());
    assert_eq!(
        local.account.menus.open.as_ref().map(|open| open.target),
        Some(Target::User(UserMenuContext {
            user_id: Snowflake(GRACE),
            guild_id: Some(GUILD),
            channel_id: None,
            message: None,
        }))
    );
    let rows = labels(&app, &local);
    assert_eq!(rows.first().map(String::as_str), Some("View profile"));
    assert!(
        !rows
            .iter()
            .any(|row| row == "Mention" || row == "Report message")
    );
}

#[test]
fn member_rows_and_dm_rows_open_their_menus() {
    let app = general_with_message_from(ADA);
    let mut local = Local::default();
    // Grace, a friend, from the member list: her rows in the original's order.
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(GRACE))),
    );
    assert_eq!(
        labels(&app, &local),
        [
            "View profile",
            "Mention",
            "Message",
            "Add note",
            "Change friend nickname",
            "-",
            "Remove friend",
            "-",
            "Block",
            "-",
            "Copy user ID",
        ]
    );
    // Escape (the window's) and a click outside close it.
    assert!(local.account.menus.close());
    assert!(local.account.menus.open.is_none());

    // The DM with ada, from the DM list.
    let mut app = dailyuse_app();
    user(&mut app, UserAction::SelectGuild(None));
    open(&app, &mut local, menus::dm::target(DM_ADA));
    let rows = labels(&app, &local);
    assert!(rows.contains(&"Close DM".to_owned()), "{rows:?}");
    assert_eq!(rows.last().map(String::as_str), Some("Mute @Ada L."));
    // The group.
    open(&app, &mut local, menus::dm::target(GROUP_DM));
    let rows = labels(&app, &local);
    assert!(rows.contains(&"Leave group".to_owned()), "{rows:?}");
    assert_eq!(
        rows.last().map(String::as_str),
        Some("Unmute Weekend plans")
    );
    // "Leave group" asks first, with its switch (Task 33's modal).
    let actions = pick(&app, &mut local, "Leave group", true);
    assert_actions!(
        actions,
        [UserAction::LeaveGroup {
            channel_id: GROUP_DM,
            silent: false,
            confirmed: false,
        }]
    );
    apply(&mut app, actions);
    assert!(matches!(
        app.chat.confirm,
        Some(Confirm::LeaveGroup { channel_id }) if channel_id == GROUP_DM
    ));
    // A menu opening closes the participant menu, and the other way round.
    local.participant_menu = Some(participant_menu::State {
        user_id: Snowflake(ADA),
        connection_id: None,
        position: AT,
        submenu: None,
        surface: participant_menu::Surface::List,
    });
    open(&app, &mut local, menus::dm::target(DM_ADA));
    assert!(local.participant_menu.is_none());
}

#[test]
fn shift_click_on_block_skips_confirm_but_not_on_close_dm() {
    let mut app = general_with_message_from(ADA);
    let mut local = Local::default();

    // "Block" on linus: without Shift it asks first ("Block user").
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(LINUS))),
    );
    let plain = pick(&app, &mut local, "Block", false);
    assert_actions!(
        plain,
        [UserAction::Friend {
            action: FriendAction::Block(Snowflake(LINUS)),
            surface: FriendSurface::Menu,
            confirmed: false,
        }]
    );
    let mut asked = app.clone();
    apply(&mut asked, plain);
    assert!(matches!(
        asked.chat.confirm,
        Some(Confirm::Relationship { .. })
    ));

    // With Shift it does not ask (`shouldBypassRelationshipConfirmation`).
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(LINUS))),
    );
    assert_actions!(
        pick(&app, &mut local, "Block", true),
        [UserAction::Friend {
            action: FriendAction::Block(Snowflake(LINUS)),
            surface: FriendSurface::Menu,
            confirmed: true,
        }]
    );
    // "Remove friend" too; "Unblock" on mallory too.
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(LINUS))),
    );
    assert_actions!(
        pick(&app, &mut local, "Remove friend", true),
        [UserAction::Friend {
            action: FriendAction::Remove(Snowflake(LINUS)),
            surface: FriendSurface::Menu,
            confirmed: true,
        }]
    );
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(MALLORY))),
    );
    assert_actions!(
        pick(&app, &mut local, "Unblock", true),
        [UserAction::Friend {
            action: FriendAction::Unblock(Snowflake(MALLORY)),
            surface: FriendSurface::Menu,
            confirmed: true,
        }]
    );
    // "Open DM" for a blocked user asks, Shift or not (`MessageUserMenuItem.tsx:40-60`).
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(MALLORY))),
    );
    assert_actions!(
        pick(&app, &mut local, "Open DM", true),
        [UserAction::MessageUser {
            user_id: Snowflake(MALLORY),
            confirmed: false,
        }]
    );

    // "Close DM" asks, Shift or not (`CloseDMConfirmation.tsx`).
    user(&mut app, UserAction::SelectGuild(None));
    open(&app, &mut local, menus::dm::target(DM_ADA));
    let actions = pick(&app, &mut local, "Close DM", true);
    assert_actions!(
        actions,
        [UserAction::CloseDm {
            channel_id: DM_ADA,
            confirmed: false,
        }]
    );
    apply(&mut app, actions);
    assert!(matches!(
        app.chat.confirm,
        Some(Confirm::CloseDm { channel_id }) if channel_id == DM_ADA
    ));
    // The confirm modal (Task 33) shows no Shift tip for it.
    let shown = main::message_actions::confirm::model(&app, &local.account.messages.actions)
        .expect("the close confirm");
    assert!(!shown.shift_tip, "{shown:?}");
}

/// A message of the nickname modal through the main screen.
fn nick(app: &App, local: &mut Local, message: friend_nickname::Message) -> Vec<UserAction> {
    main::update(local, Message::FriendNickname(message), app)
}

#[test]
fn nickname_modal_validation() {
    let mut app = general_with_message_from(ADA);
    let mut local = Local::default();
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(GRACE))),
    );
    // The row opens the modal and tells the store nothing yet.
    let actions = pick(&app, &mut local, "Change friend nickname", false);
    assert!(actions.is_empty(), "{actions:?}");
    let form = local.account.menus.nickname.clone().expect("the modal");
    assert_eq!(form.user_id, Snowflake(GRACE));
    assert_eq!(form.input, "");
    let shown = friend_nickname::model(&app, &form);
    assert_eq!(shown.title, "Change nickname");
    assert_eq!(shown.label, "Nickname");
    assert_eq!(shown.placeholder, "Grace H.");
    assert_eq!(shown.save, "Save");
    assert!(!shown.clear, "no X while the field is empty");
    assert_eq!(shown.error, None);

    // More than 32 characters: the original's message, nothing sent, the modal stays.
    let long = "x".repeat(33);
    assert!(
        nick(
            &app,
            &mut local,
            friend_nickname::Message::Input(long.clone())
        )
        .is_empty()
    );
    assert!(
        friend_nickname::model(&app, local.account.menus.nickname.as_ref().expect("open")).clear
    );
    assert!(nick(&app, &mut local, friend_nickname::Message::Save).is_empty());
    let form = local.account.menus.nickname.clone().expect("still open");
    assert_eq!(
        friend_nickname::model(&app, &form).error.as_deref(),
        Some("Nickname must not exceed 32 characters")
    );
    // The X clears the field; typing clears the error.
    assert!(nick(&app, &mut local, friend_nickname::Message::Clear).is_empty());
    assert_eq!(
        local
            .account
            .menus
            .nickname
            .as_ref()
            .map(|form| form.input.as_str()),
        Some("")
    );
    let _ = nick(
        &app,
        &mut local,
        friend_nickname::Message::Input(" Gracie ".to_owned()),
    );
    let form = local.account.menus.nickname.clone().expect("open");
    assert_eq!(friend_nickname::model(&app, &form).error, None);
    // Save sends the trimmed nickname; the modal waits for the server's answer, "Save"
    // disabled (#633).
    let actions = nick(&app, &mut local, friend_nickname::Message::Save);
    assert_actions!(
        actions,
        [UserAction::Friend {
            action: FriendAction::SetNickname(Snowflake(GRACE), Some("Gracie".to_owned())),
            surface: FriendSurface::Menu,
            confirmed: false,
        }]
    );
    let form = local.account.menus.nickname.clone().expect("waiting");
    assert!(form.sending());
    assert!(friend_nickname::model(&app, &form).sending);
    assert!(nick(&app, &mut local, friend_nickname::Message::Save).is_empty());
    let effects: Vec<Effect> = actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    let request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the nickname request");
    main::sync_camera(&mut local, &app);
    assert!(local.account.menus.nickname.is_some(), "still waiting");
    assert_eq!(local.account.menus.toast(0), None);
    // Refused: the modal stays, "Save" again (the store's error dialog says why).
    app.apply(CoreEvent::EffectFailed {
        id: request,
        error: flaxative_core::CoreError::Http {
            status: 400,
            code: None,
            message: "Nope".to_owned(),
        },
    });
    main::sync_camera(&mut local, &app);
    let form = local.account.menus.nickname.clone().expect("still open");
    assert!(!form.sending());
    // Taken: "Nickname updated", and the modal closes (`BaseChangeNicknameModal.tsx`).
    let actions = nick(&app, &mut local, friend_nickname::Message::Save);
    apply(&mut app, actions);
    app.apply(CoreEvent::Api(
        flaxative_core::ApiResult::FriendNicknameSet {
            user_id: Snowflake(GRACE),
            nickname: Some("Gracie".to_owned()),
        },
    ));
    main::sync_camera(&mut local, &app);
    assert!(local.account.menus.nickname.is_none());
    assert_eq!(local.account.menus.toast(0), Some("Nickname updated"));

    // An empty field clears the nickname (`data.nick.trim() || null`); Cancel sends nothing.
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(GRACE))),
    );
    let _ = pick(&app, &mut local, "Change friend nickname", false);
    let _ = nick(
        &app,
        &mut local,
        friend_nickname::Message::Input("   ".to_owned()),
    );
    assert_actions!(
        nick(&app, &mut local, friend_nickname::Message::Save),
        [UserAction::Friend {
            action: FriendAction::SetNickname(Snowflake(GRACE), None),
            surface: FriendSurface::Menu,
            confirmed: false,
        }]
    );
    local.account.menus.nickname = None;
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(GRACE))),
    );
    let _ = pick(&app, &mut local, "Change friend nickname", false);
    assert!(nick(&app, &mut local, friend_nickname::Message::Close).is_empty());
    assert!(local.account.menus.nickname.is_none());
}

#[test]
fn mention_row_inserts_into_the_composer() {
    let app = general_with_message_from(ADA);
    let mut local = Local::default();
    open(
        &app,
        &mut local,
        Target::User(menus::user::member(&app, Snowflake(GRACE))),
    );
    assert_actions!(
        pick(&app, &mut local, "Mention", false),
        [UserAction::MentionUser {
            user_id: Snowflake(GRACE),
            channel_id: None,
        }]
    );
}

/// The participant menu's relationship rows end the local controls of another user, in the
/// original's order (`VoiceParticipantMenuData.tsx:604-626,1056-1175`): "Change friend
/// nickname", then the friend rows ("Remove friend", "Accept friend request" and "Ignore
/// friend request", "Add friend"; none for a request sent), then "Block" / "Unblock" (#636).
#[test]
fn participant_menu_has_profile_note_friend_and_block_rows() {
    use participant_menu::UserRow;
    let app = general_with_message_from(ADA);
    // The rows of the user menu after the first group, in order (the participant menu's own
    // rows around them are `participant_menu.rs`'s).
    let tail = |user_id: u64| -> Vec<&'static str> {
        participant_menu::model(&app, Snowflake(user_id), None)
            .groups
            .iter()
            .skip(1)
            .flatten()
            .filter_map(|entry| match entry {
                participant_menu::Entry::User(row) => Some(row.label()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        tail(LINUS),
        ["Change friend nickname", "Remove friend", "Block"]
    );
    assert_eq!(
        tail(HEDY),
        ["Accept friend request", "Ignore friend request", "Block"]
    );
    // A request sent: no row (the original's participant menu has no "Friend request sent").
    assert_eq!(tail(NOVA), ["Block"]);
    assert_eq!(tail(MALLORY), ["Unblock"]);
    // A bot: no friend rows, as in the user menu.
    assert_eq!(tail(BOB), ["Block"]);
    // Somebody without a relationship: "Add friend".
    let mut unfriended = app.clone();
    unfriended.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "RELATIONSHIP_REMOVE",
            serde_json::json!({"id": GRACE.to_string(), "type": 1}),
        )
        .expect("a relationship removal"),
    ));
    let rows: Vec<&str> = participant_menu::model(&unfriended, Snowflake(GRACE), None)
        .labels()
        .into_iter()
        .filter(|label| ["Add friend", "Remove friend", "Block"].contains(label))
        .collect();
    assert_eq!(rows, ["Add friend", "Block"]);
    // "Block" is red, as the user menu's.
    assert!(participant_menu::UserRow::Block.danger());
    assert!(!participant_menu::UserRow::Unblock.danger());

    let open = |local: &mut Local, user_id: u64| {
        main::update(
            local,
            Message::OpenParticipantMenu {
                user_id: Snowflake(user_id),
                connection_id: None,
                position: AT,
            },
            &app,
        );
    };
    let click = |local: &mut Local, row: UserRow, shift: bool| {
        local.account.messages.actions.shift = shift;
        main::update(
            local,
            Message::ParticipantMenu(participant_menu::Message::User(row)),
            &app,
        )
    };
    let mut local = Local::default();
    // "View profile" opens the profile in the participant's community (linus is in voice
    // there), "Add note" the profile with its note.
    open(&mut local, LINUS);
    assert_actions!(
        click(&mut local, UserRow::ViewProfile, false),
        [UserAction::OpenProfileModal {
            user_id: Snowflake(LINUS),
            guild_id: Some(GUILD),
            tab: flaxative_core::ProfileTab::Overview,
        }]
    );
    assert!(local.participant_menu.is_none(), "the row closes the menu");
    open(&mut local, LINUS);
    assert_actions!(
        click(&mut local, UserRow::AddNote, false),
        [UserAction::AddNote {
            user_id: Snowflake(LINUS),
        }]
    );
    // "Change friend nickname" opens its modal and tells the store nothing yet.
    open(&mut local, LINUS);
    assert!(click(&mut local, UserRow::ChangeFriendNickname, false).is_empty());
    assert!(local.account.menus.nickname.is_some());
    local.account.menus.nickname = None;
    // "Block" asks first; Shift skips that, as in the user menu.
    open(&mut local, LINUS);
    assert_actions!(
        click(&mut local, UserRow::Block, false),
        [UserAction::Friend {
            action: FriendAction::Block(Snowflake(LINUS)),
            surface: FriendSurface::Menu,
            confirmed: false,
        }]
    );
    open(&mut local, LINUS);
    assert_actions!(
        click(&mut local, UserRow::Block, true),
        [UserAction::Friend {
            action: FriendAction::Block(Snowflake(LINUS)),
            surface: FriendSurface::Menu,
            confirmed: true,
        }]
    );
    open(&mut local, HEDY);
    assert_actions!(
        click(&mut local, UserRow::IgnoreFriendRequest, false),
        [UserAction::Friend {
            action: FriendAction::Ignore(Snowflake(HEDY)),
            surface: FriendSurface::Menu,
            confirmed: false,
        }]
    );
}

#[test]
fn participant_menu_gains_mention_and_message() {
    let app = general_with_message_from(ADA);
    use participant_menu::{Entry, UserRow};
    // Another user: "View profile", "Mention" (#general allows sending), "Message", "Start
    // voice call" (their DM is known) and "Add note" first (#476, #636).
    let model = participant_menu::model(&app, Snowflake(ADA), None);
    assert_eq!(
        model.groups[0],
        [
            Entry::User(UserRow::ViewProfile),
            Entry::Mention,
            Entry::Message { blocked: false },
            Entry::User(UserRow::StartVoiceCall),
            Entry::User(UserRow::AddNote),
        ]
    );
    // A blocked user: "Open DM", which asks first.
    let model = participant_menu::model(&app, Snowflake(MALLORY), None);
    assert_eq!(model.labels()[..3], ["View profile", "Mention", "Open DM"]);
    // Oneself: "View profile" and "Mention" only.
    let model = participant_menu::model(&app, Snowflake(CHARLIE), None);
    assert_eq!(
        model.groups[0],
        [Entry::User(UserRow::ViewProfile), Entry::Mention]
    );

    let mut menu = Some(participant_menu::State {
        user_id: Snowflake(ADA),
        connection_id: None,
        position: AT,
        submenu: None,
        surface: participant_menu::Surface::List,
    });
    assert_actions!(
        participant_menu::update(&mut menu, participant_menu::Message::Mention, &app),
        [UserAction::MentionUser {
            user_id: Snowflake(ADA),
            channel_id: None,
        }]
    );
    assert!(menu.is_none(), "the row closes the menu");
    let mut menu = Some(participant_menu::State {
        user_id: Snowflake(ADA),
        connection_id: None,
        position: AT,
        submenu: None,
        surface: participant_menu::Surface::List,
    });
    assert_actions!(
        participant_menu::update(&mut menu, participant_menu::Message::MessageUser, &app),
        [UserAction::MessageUser {
            user_id: Snowflake(ADA),
            confirmed: false,
        }]
    );
    assert!(menu.is_none());
}
