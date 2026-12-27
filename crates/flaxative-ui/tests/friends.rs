//! The friends page, the DM welcome's friend buttons, the leave confirm and Settings →
//! "Blocked users" (Daily use plan, Task 33; spec §3.5, #383), against the devserver
//! `dailyuse` scenario's READY (`fixtures/gateway/dailyuse_ready.json`): ada, grace and
//! linus friends, hedy an incoming request, nova an outgoing one, mallory blocked.
//!
//! Nothing here builds a renderer; the pictures are the `friends_*`, `blocked_users` and
//! `leave_group_confirm` screenshot tests.

mod common;

use common::{ADA, DM_ADA, GROUP_DM, HEDY, MALLORY, NOVA, dailyuse_app, user};
use flaxative_core::chat::Confirm;
use flaxative_core::selectors::{DmWelcome, dm_welcome};
use flaxative_core::social::{AddFriendStatus, FriendButtonKind, friends_page};
use flaxative_core::{App, CoreEvent, FriendAction, FriendSurface, FriendsTab, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, dms, friends, message_actions::confirm, modals::leave};
use flaxative_ui::screens::settings::blocked_users;
use fluxer_proto::Snowflake;

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

fn button(
    app: &App,
    tab: FriendsTab,
    user: u64,
    kind: FriendButtonKind,
) -> flaxative_core::social::FriendButton {
    let mut app = app.clone();
    app.apply(CoreEvent::User(UserAction::OpenFriends(tab)));
    friends_page(&app)
        .sections
        .into_iter()
        .flat_map(|section| section.rows)
        .find(|row| row.user == Snowflake(user))
        .and_then(|row| row.buttons.into_iter().find(|button| button.kind == kind))
        .expect("the row's button")
}

#[test]
fn tabs_switch() {
    let mut app = dailyuse_app();
    let mut state = friends::State::default();
    // The DMs with no DM selected: the page.
    assert!(friends::shown(&app, &state));
    assert_eq!(friends_page(&app).tab, FriendsTab::Online);

    let actions = friends::update(
        &mut state,
        friends::Message::Tab(FriendsTab::Pending),
        &app,
        false,
    );
    assert_actions!(actions, [UserAction::OpenFriends(FriendsTab::Pending)]);
    apply(&mut app, actions);
    assert_eq!(friends_page(&app).tab, FriendsTab::Pending);
    // The search goes to the store.
    let actions = friends::update(
        &mut state,
        friends::Message::Search("he".to_owned()),
        &app,
        false,
    );
    assert_actions!(actions, [UserAction::FriendsSearch("he".to_owned())]);

    // A DM selected hides the page; "Friends" shows it over the DM until another is chosen.
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    assert!(!friends::shown(&app, &state));
    let actions = friends::update(&mut state, friends::Message::Open, &app, false);
    assert_actions!(actions, [UserAction::OpenFriends(FriendsTab::Pending)]);
    apply(&mut app, actions);
    assert!(friends::shown(&app, &state));
    user(&mut app, UserAction::SelectChannel(GROUP_DM));
    assert!(!friends::shown(&app, &state));

    // From a guild, "Friends" goes back to the DMs first.
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    let actions = friends::update(&mut state, friends::Message::Open, &app, false);
    assert_actions!(
        actions,
        [
            UserAction::SelectGuild(None),
            UserAction::OpenFriends(FriendsTab::Pending)
        ]
    );
    apply(&mut app, actions);
    assert!(friends::shown(&app, &state));
}

#[test]
fn row_buttons_by_type() {
    let app = dailyuse_app();
    let mut state = friends::State::default();
    let message = button(&app, FriendsTab::All, ADA, FriendButtonKind::SendMessage);
    assert_actions!(
        friends::update(&mut state, friends::Message::Button(message), &app, false),
        [UserAction::MessageUser {
            user_id: Snowflake(ADA),
            confirmed: false
        }]
    );
    let accept = button(&app, FriendsTab::Pending, HEDY, FriendButtonKind::Accept);
    // Accept asks, and Shift skips it.
    assert_actions!(
        friends::update(
            &mut state,
            friends::Message::Button(accept.clone()),
            &app,
            true
        ),
        [UserAction::Friend {
            action: FriendAction::Accept(Snowflake(HEDY)),
            surface: FriendSurface::FriendsRow,
            confirmed: true
        }]
    );
    let cancel = button(&app, FriendsTab::Pending, NOVA, FriendButtonKind::Cancel);
    assert_eq!(cancel.label, "Cancel");
    // "More" opens the menu under the button; its "Remove friend" asks unless Shift.
    let bounds = iced::Rectangle::new(iced::Point::new(10.0, 20.0), iced::Size::new(36.0, 36.0));
    let actions = friends::update(
        &mut state,
        friends::Message::More {
            user_id: Snowflake(ADA),
            bounds,
        },
        &app,
        false,
    );
    assert!(actions.is_empty());
    assert_eq!(
        state.menu,
        Some((Snowflake(ADA), iced::Point::new(10.0, 56.0)))
    );
    let remove = flaxative_core::menus::MenuItemId::from("remove-friend");
    assert_actions!(
        friends::update(&mut state, friends::Message::MenuAction(remove), &app, true),
        [UserAction::Friend {
            action: FriendAction::Remove(Snowflake(ADA)),
            surface: FriendSurface::Menu,
            confirmed: true
        }]
    );
    assert_eq!(state.menu, None);
    // A click on the row opens the profile.
    assert_actions!(
        friends::update(
            &mut state,
            friends::Message::OpenProfile(Snowflake(ADA)),
            &app,
            false
        ),
        [UserAction::OpenProfileModal {
            user_id: Snowflake(ADA),
            guild_id: None,
            tab: flaxative_core::ProfileTab::Overview
        }]
    );
}

#[test]
fn friend_row_ignore_confirms_without_shift() {
    let mut app = dailyuse_app();
    let mut state = friends::State::default();
    let ignore = button(&app, FriendsTab::Pending, HEDY, FriendButtonKind::Ignore);
    // Shift does not skip Ignore on a friend row (`FriendListItem.tsx:120-167`).
    let actions = friends::update(&mut state, friends::Message::Button(ignore), &app, true);
    assert_actions!(
        actions,
        [UserAction::Friend {
            action: FriendAction::Ignore(Snowflake(HEDY)),
            surface: FriendSurface::FriendsRow,
            confirmed: false
        }]
    );
    apply(&mut app, actions);
    let shown = confirm::model(&app, &Default::default()).expect("the ignore confirm");
    assert_eq!(shown.title, "Ignore friend request");
    assert!(!shown.shift_tip);
}

#[test]
fn add_friend_form_errors() {
    let mut app = dailyuse_app();
    let mut state = friends::State::default();
    apply(
        &mut app,
        vec![UserAction::OpenFriends(FriendsTab::AddFriend)],
    );
    let page = friends_page(&app);
    let form = page.add_friend.expect("the Add friend form");
    assert_eq!(form.placeholder, "Username#0000");
    assert_eq!(form.button, "Send request");
    assert_eq!(page.search_placeholder, None);

    // Nothing typed: nothing sent.
    assert!(friends::update(&mut state, friends::Message::Submit, &app, false).is_empty());
    friends::update(
        &mut state,
        friends::Message::Input("nobody#12".to_owned()),
        &app,
        false,
    );
    let actions = friends::update(&mut state, friends::Message::Submit, &app, false);
    assert_actions!(
        actions,
        [UserAction::Friend {
            action: FriendAction::SendByTag("nobody#12".to_owned()),
            surface: FriendSurface::FriendsRow,
            confirmed: false
        }]
    );
    apply(&mut app, actions);
    // Not a tag: the original's line, and what was typed stays.
    assert_eq!(
        friends_page(&app).add_friend.and_then(|form| form.status),
        Some(AddFriendStatus::Error(
            "No user found with that username.".to_owned()
        ))
    );
    state.sync(&app);
    assert_eq!(state.input, "nobody#12");
}

#[test]
fn welcome_buttons() {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    let Some(DmWelcome::Dm { friend_buttons, .. }) = dm_welcome(&app, DM_ADA) else {
        panic!("the DM's welcome");
    };
    let remove = friend_buttons.first().cloned().expect("Remove friend");
    assert_eq!(remove.label, "Remove friend");
    // Remove friend asks, and Shift skips it.
    local.account.messages.actions.shift = true;
    assert_actions!(
        main::update(
            &mut local,
            main::Message::Dms(dms::Message::Friend(remove)),
            &app
        ),
        [UserAction::Friend {
            action: FriendAction::Remove(Snowflake(ADA)),
            surface: FriendSurface::DmWelcome,
            confirmed: true
        }]
    );
    // Ignore from the welcome acts at once: no confirm opens.
    local.account.messages.actions.shift = false;
    let ignore = flaxative_core::social::welcome_buttons(&app, Snowflake(HEDY), false)
        .into_iter()
        .find(|button| button.kind == FriendButtonKind::Ignore)
        .expect("Ignore");
    let actions = main::update(
        &mut local,
        main::Message::Dms(dms::Message::Friend(ignore)),
        &app,
    );
    apply(&mut app, actions);
    assert!(app.chat.confirm.is_none());
}

#[test]
fn leave_group_switches() {
    let mut app = dailyuse_app();
    let mut state = leave::State::default();
    assert!(leave::model(&app, &state).is_none());
    // The DM list's X on a group asks "Leave group" (#383).
    let mut dms_state = dms::State::default();
    let actions = dms::update(&mut dms_state, dms::Message::Close(GROUP_DM), &app);
    assert_actions!(
        actions,
        [UserAction::LeaveGroup {
            channel_id: GROUP_DM,
            silent: false,
            confirmed: false
        }]
    );
    apply(&mut app, actions);
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::LeaveGroup {
            channel_id: GROUP_DM
        })
    );
    let shown = leave::model(&app, &state).expect("the leave confirm");
    assert_eq!(shown.title, "Leave group");
    assert_eq!(shown.confirm, "Leave group");
    assert_eq!(
        shown.body,
        "Leave this group? You won't see its messages anymore."
    );
    let (switch, on) = shown.switch.expect("Leave silently");
    assert_eq!(switch.label, "Leave silently");
    assert!(!on);
    leave::update(&mut state, leave::Message::Silent(true), &app);
    assert!(
        leave::model(&app, &state)
            .and_then(|model| model.switch)
            .is_some_and(|(_, on)| on)
    );
    assert_actions!(
        leave::update(&mut state, leave::Message::Confirm, &app),
        [UserAction::LeaveGroup {
            channel_id: GROUP_DM,
            silent: true,
            confirmed: true
        }]
    );
    // Cancel closes the store's confirm; the switch is off again next time.
    assert!(!state.silent);
    assert_actions!(
        leave::update(&mut state, leave::Message::Cancel, &app),
        [UserAction::CloseConfirm]
    );

    // A DM's X still closes it at once.
    assert_actions!(
        dms::update(&mut dms_state, dms::Message::Close(DM_ADA), &app),
        [UserAction::CloseDm {
            channel_id: DM_ADA,
            confirmed: true
        }]
    );

    // "Leave community": no switch (no "Delete my messages", spec §13).
    app.chat.confirm = Some(Confirm::LeaveGuild {
        guild_id: common::GUILD,
    });
    let shown = leave::model(&app, &state).expect("the community confirm");
    assert_eq!(
        (
            shown.title.as_str(),
            shown.body.as_str(),
            shown.confirm.as_str()
        ),
        (
            "Leave community",
            "Leave this community? You won't see its messages anymore.",
            "Leave community"
        )
    );
    assert!(shown.switch.is_none());
    assert_actions!(
        leave::update(&mut state, leave::Message::Confirm, &app),
        [UserAction::LeaveGuild {
            guild_id: common::GUILD,
            confirmed: true
        }]
    );
}

#[test]
fn blocked_users_unblock_and_menu() {
    let mut app = dailyuse_app();
    user(
        &mut app,
        UserAction::OpenSettings(Some(flaxative_core::SettingsTab::BlockedUsers)),
    );
    let model = blocked_users::model(&app);
    assert_eq!(
        flaxative_ui::screens::settings::model(&app).panels,
        [flaxative_ui::screens::settings::Panel::BlockedUsers(
            model.clone()
        )],
        "the working list is the whole standalone page"
    );
    assert_eq!(model.title, "Blocked users");
    let row = model.rows.first().expect("mallory");
    assert_eq!(row.user, Snowflake(MALLORY));
    assert_eq!(row.unblock.label, "Unblock");
    let mut state = blocked_users::State::default();
    // `BlockedUsersTab.tsx:53-60`: Unblock asks, and Shift skips it.
    match blocked_users::update(
        &mut state,
        blocked_users::Message::Unblock(row.unblock.clone()),
        &app,
        true,
    ) {
        flaxative_ui::screens::settings::Outcome::Action(action) => assert_actions!(
            action,
            UserAction::Friend {
                action: FriendAction::Unblock(Snowflake(MALLORY)),
                surface: FriendSurface::BlockedList,
                confirmed: true
            }
        ),
        other => panic!("{other:?}"),
    }
    match blocked_users::update(
        &mut state,
        blocked_users::Message::CopyUserId(Snowflake(MALLORY)),
        &app,
        false,
    ) {
        flaxative_ui::screens::settings::Outcome::Copy(text) => {
            assert_eq!(text, MALLORY.to_string());
        }
        other => panic!("{other:?}"),
    }
}
