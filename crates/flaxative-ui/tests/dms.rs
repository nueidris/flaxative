//! DMs and group DMs (Text chat plan, Task 32): the DM list's rows and their close button,
//! the group avatar cluster (#207), the "Select friends" modal, the group settings, the
//! welcome sections and the header's DM buttons. The store is the devserver `textchat`
//! scenario's READY (`fixtures/gateway/textchat_ready.json`): the DM with ada, the group
//! "Weekend plans" (ada, grace; the user owns it), friends ada, grace and linus.

use std::path::PathBuf;

use flaxative_core::chat::port::{FilePurpose, FileRef, FileSource, FilesPicked};
use flaxative_core::selectors::{DmAvatar, dm_row, dm_welcome};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::dms::{
    self, ADD_FRIENDS_TO_GROUP, HeaderButtonKind, friend_picker, group_settings, welcome,
};
use flaxative_ui::screens::main::{self, Message};
use flaxative_ui::widgets::group_avatar::{self, Slot};
use fluxer_proto::Snowflake;
use iced::widget::container;
use iced::{Point, mouse};

mod common;
mod headless;
use common::{DM_ADA, GENERAL, GROUP_DM as GROUP, GUILD, dailyuse_app, textchat_app, user};
use headless::Harness;

const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_007);

fn app_with_cap(cap: Option<u32>) -> App {
    textchat_app(cap)
}

fn app() -> App {
    app_with_cap(None)
}

/// What the store is told, through `Debug` (`UserAction` has no `PartialEq`).
fn told(actions: Vec<UserAction>) -> Vec<String> {
    actions.iter().map(|action| format!("{action:?}")).collect()
}

fn update(app: &App, local: &mut Local, message: dms::Message) -> Vec<String> {
    told(main::update(local, Message::Dms(message), app))
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn dm_row_close_emits() {
    let app = app();
    let rows = dms::rows(&app);
    let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert!(names.contains(&"Weekend plans"), "{names:?}");
    let ada = rows
        .iter()
        .find(|row| row.channel_id == DM_ADA)
        .expect("the DM with ada")
        .clone();
    assert_eq!(ada.subtext, None);
    let group = rows
        .iter()
        .find(|row| row.channel_id == GROUP)
        .expect("the group");
    assert_eq!(group.subtext.as_deref(), Some("3 members"));

    let local = Local::default();
    let mut harness = Harness::new();
    let width = 240.0;
    let view = |hovered: bool| {
        container(dms::row_view(&ada, false, hovered, &local.media, None)).width(width)
    };
    // The X sits at the row's end: 8 px of margin, 8 of padding, the 24 px button.
    let x_at = Point::new(width - 8.0 - 8.0 - 12.0, dms::ROW_HEIGHT / 2.0);
    let mut frame = harness.frame(view(true));
    let hits = harness.click(&mut frame, x_at, mouse::Button::Left);
    assert_eq!(hits, vec![Message::Dms(dms::Message::Close(DM_ADA))]);
    // Without the pointer on the row there is no X: the click opens the DM.
    let mut frame = harness.frame(view(false));
    let hits = harness.click(&mut frame, x_at, mouse::Button::Left);
    assert_eq!(hits, vec![Message::SelectChannel(DM_ADA)]);
    // On the name, the DM opens.
    let mut frame = harness.frame(view(true));
    let hits = harness.click(&mut frame, Point::new(80.0, 21.0), mouse::Button::Left);
    assert_eq!(hits, vec![Message::SelectChannel(DM_ADA)]);

    let mut local = Local::default();
    assert_eq!(
        update(&app, &mut local, dms::Message::Close(DM_ADA)),
        told(vec![UserAction::CloseDm {
            channel_id: DM_ADA,
            confirmed: true,
        }])
    );
    assert_eq!(
        update(&app, &mut local, dms::Message::CreateDm),
        told(vec![UserAction::OpenFriendPicker(None)])
    );
    assert_eq!(dms::DIRECT_MESSAGES, "Direct messages");
    assert_eq!(dms::CREATE_DM, "Create DM");
}

/// A muted conversation's row is still a button: the half-opacity veil over it
/// (`muted_dm_row_is_dimmed`, #633) lets the click through (#383).
#[test]
fn muted_dm_row_still_opens() {
    let app = app();
    let mut muted = dms::rows(&app)
        .into_iter()
        .find(|row| row.channel_id == DM_ADA)
        .expect("the DM with ada");
    muted.muted = true;
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness
        .frame(container(dms::row_view(&muted, false, false, &local.media, None)).width(240.0));
    let hits = harness.click(&mut frame, Point::new(80.0, 21.0), mouse::Button::Left);
    assert_eq!(hits, vec![Message::SelectChannel(DM_ADA)]);
}

#[test]
fn bot_dm_row_reopens_the_conversation_covered_by_friends() {
    let mut app = app();
    let mut local = Local::default();
    let channel = Snowflake(1_554_246_065_299_914_805);
    let ready: serde_json::Value = serde_json::from_str(common::TEXTCHAT_READY).expect("READY");
    let bot = ready["d"]["users"]
        .as_array()
        .expect("users")
        .iter()
        .find(|user| user["bot"] == true)
        .expect("bot recipient");
    let create = fluxer_proto::GatewayEvent::from_dispatch(
        "CHANNEL_CREATE",
        serde_json::json!({
            "id": channel.to_string(), "type": 1, "recipients": [bot], "last_message_id": null,
        }),
    )
    .expect("bot DM");
    app.apply(CoreEvent::Gateway(create));
    assert!(
        matches!(dm_welcome(&app, channel), Some(flaxative_core::selectors::DmWelcome::Dm {
        bot: true, friend_buttons, ..
    }) if friend_buttons.is_empty())
    );
    user(&mut app, UserAction::SelectChannel(channel));
    for action in main::update(
        &mut local,
        Message::Friends(main::friends::Message::Open),
        &app,
    ) {
        user(&mut app, action);
    }
    local.account.friends.sync(&app);
    assert!(main::friends::shown(&app, &local.account.friends));

    let row = dms::rows(&app)
        .into_iter()
        .find(|row| row.channel_id == channel)
        .expect("listed DM");
    let mut harness = Harness::new();
    let hits = {
        let mut frame = harness
            .frame(container(dms::row_view(&row, false, true, &local.media, None)).width(240.0));
        harness.click(&mut frame, Point::new(80.0, 21.0), mouse::Button::Left)
    };
    assert_eq!(hits, [Message::SelectChannel(channel)]);
    let actions = main::update(&mut local, hits[0].clone(), &app);
    assert!(matches!(actions.as_slice(), [UserAction::SelectChannel(id)] if *id == channel));
    for action in actions {
        user(&mut app, action);
    }
    local.account.friends.sync(&app);
    assert!(!main::friends::shown(&app, &local.account.friends));
    assert_eq!(
        dms::header_model(&app).expect("open DM").channel_id,
        channel
    );
}

#[test]
fn friends_cover_expires_when_switching_from_a_dm_to_a_group() {
    let mut app = app();
    let mut local = Local::default();
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    for action in main::update(
        &mut local,
        Message::Friends(main::friends::Message::Open),
        &app,
    ) {
        user(&mut app, action);
    }
    assert!(main::friends::shown(&app, &local.account.friends));
    for channel in [GROUP, DM_ADA] {
        user(&mut app, UserAction::SelectChannel(channel));
        local.account.friends.sync(&app);
        assert!(!main::friends::shown(&app, &local.account.friends));
    }
}

#[test]
fn friends_cover_expires_on_guild_navigation_and_explicit_friends_still_opens() {
    let mut app = app();
    let mut local = Local::default();
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    for action in main::update(&mut local, Message::Friends(main::friends::Message::Open), &app) {
        user(&mut app, action);
    }
    assert!(main::friends::shown(&app, &local.account.friends));
    for guild in [Some(GUILD), None] {
        for action in main::update(&mut local, Message::SelectGuild(guild), &app) {
            user(&mut app, action);
        }
        local.account.friends.sync(&app);
        assert!(!main::friends::shown(&app, &local.account.friends));
    }
    assert_eq!(app.ui.selected_channel, Some(DM_ADA));
    for action in main::update(&mut local, Message::SelectGuild(Some(GUILD)), &app) {
        user(&mut app, action);
    }
    for action in main::update(&mut local, Message::Friends(main::friends::Message::Open), &app) {
        user(&mut app, action);
    }
    local.account.friends.sync(&app);
    assert!(main::friends::shown(&app, &local.account.friends));
}

/// Escape closes "Select friends" (#383).
#[test]
fn escape_closes_the_friend_picker() {
    use flaxative_ui::app::{Services, TestDaemon};
    use flaxative_ui::shell::WindowSystem;
    use flaxative_ui::{UiMessage, WindowEvent};
    use std::sync::Arc;
    use tokio::sync::{mpsc, watch};

    struct NoFiles;
    impl flaxative_ui::files::SoundFileReader for NoFiles {
        fn read(
            &self,
            _path: std::path::PathBuf,
            _max_bytes: usize,
        ) -> iced::futures::future::BoxFuture<
            'static,
            Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>,
        > {
            Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
        }
    }

    let mut app = app();
    user(&mut app, UserAction::OpenFriendPicker(None));
    assert!(friend_picker::model(&app, "").is_some());
    let (_snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app));
    let (events, mut received) = mpsc::channel(64);
    let services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::Wayland);
    daemon.update(UiMessage::Window(WindowEvent::Escape));
    let mut sent = Vec::new();
    while let Some(event) = received
        .try_recv()
        .ok()
        .and_then(flaxative_ui::testing::account_event)
    {
        sent.push(format!("{event:?}"));
    }
    let close = format!("{:?}", CoreEvent::User(UserAction::CloseFriendPicker));
    assert!(sent.contains(&close), "{sent:?}");
}

#[test]
fn cluster_geometry() {
    // Two members: 0.70 of the edge, the first 6 % down, the second in the opposite corner.
    let two = group_avatar::slots(2, 32.0);
    assert_eq!(two.len(), 2);
    let edge = 32.0 * group_avatar::TWO_RATIO;
    let inset = (32.0f32 * 0.06).min(edge * 0.18);
    assert!(close(two[0].size, 22.4) && close(two[0].left, 0.0) && close(two[0].top, inset));
    assert!(close(two[1].left, 32.0 - edge) && close(two[1].top, 32.0 - edge - inset));

    // Three: 0.68, two on top, one centred under them; never more than 32 px.
    assert!(close(group_avatar::cluster_size(3, 80.0), 32.0));
    assert!(close(group_avatar::cluster_size(2, 80.0), 80.0));
    let three = group_avatar::slots(3, 32.0);
    let edge = 32.0 * group_avatar::THREE_RATIO;
    let inset = (32.0f32 * 0.04).min(edge * 0.12);
    let expected = [
        Slot {
            left: 0.0,
            top: inset,
            size: edge,
        },
        Slot {
            left: 32.0 - edge,
            top: inset,
            size: edge,
        },
        Slot {
            left: (32.0 - edge) / 2.0,
            top: 32.0 - edge - inset,
            size: edge,
        },
    ];
    for (slot, want) in three.iter().zip(expected) {
        assert!(
            close(slot.left, want.left) && close(slot.top, want.top) && close(slot.size, want.size),
            "{slot:?} != {want:?}"
        );
    }
    assert!(close(group_avatar::CUTOUT, 2.0));

    // The fixture's group has no icon: its two others make a cluster of two.
    let app = app();
    let row = dm_row(&app, GROUP).expect("the group's row");
    let DmAvatar::Cluster(members) = row.avatar else {
        panic!("a cluster: {:?}", row.avatar);
    };
    assert_eq!(members.len(), 2);
}

#[test]
fn picker_cap_and_buttons() {
    // A cap of three: the user and two others in a new group.
    let mut app = app_with_cap(Some(3));
    let mut local = Local::default();
    assert_eq!(
        friend_picker::model(&app, ""),
        None,
        "closed until asked for"
    );
    for action in main::update(&mut local, Message::Dms(dms::Message::CreateDm), &app) {
        app.apply(CoreEvent::User(action));
    }
    let model = friend_picker::model(&app, &local.account.dms.query).expect("the modal");
    assert_eq!(model.max, 2);
    let letters: Vec<&str> = model.groups.iter().map(|g| g.letter.as_str()).collect();
    assert_eq!(letters, ["A", "G", "L"]);
    assert_eq!(model.button, friend_picker::CREATE_GROUP_DM);
    assert!(!model.can_submit);

    let pick = |app: &mut App, local: &mut Local, user_id: Snowflake| {
        let message = Message::Dms(dms::Message::Picker(friend_picker::Message::Toggle(
            user_id,
        )));
        for action in main::update(local, message, app) {
            app.apply(CoreEvent::User(action));
        }
    };
    pick(&mut app, &mut local, ADA);
    let model = friend_picker::model(&app, "").expect("the modal");
    assert_eq!(model.button, friend_picker::CREATE_DM);
    assert!(model.can_submit);
    pick(&mut app, &mut local, GRACE);
    let model = friend_picker::model(&app, "").expect("the modal");
    assert_eq!(model.button, friend_picker::CREATE_GROUP_DM);
    // At the cap: linus can no longer be picked, the picked ones can be unpicked.
    let enabled: Vec<(Snowflake, bool)> = model
        .groups
        .iter()
        .flat_map(|g| g.friends.iter().map(|f| (f.row.user_id, f.enabled)))
        .collect();
    assert_eq!(enabled, [(ADA, true), (GRACE, true), (LINUS, false)]);

    // The search narrows the list; the original clears it with each pick.
    local.account.dms.query = "lin".to_owned();
    let model = friend_picker::model(&app, &local.account.dms.query).expect("the modal");
    assert_eq!(model.groups.len(), 1);
    let model = friend_picker::model(&app, "nobody").expect("the modal");
    assert_eq!(model.empty, Some(friend_picker::NO_FRIENDS_FOUND));

    let submitted = main::update(
        &mut local,
        Message::Dms(dms::Message::Picker(friend_picker::Message::Submit)),
        &app,
    );
    assert_eq!(
        told(submitted),
        told(vec![UserAction::CreateDm {
            recipients: vec![ADA, GRACE]
        }])
    );
    assert_eq!(local.account.dms.query, "");
    assert_eq!(
        update(
            &app,
            &mut local,
            dms::Message::Picker(friend_picker::Message::Cancel)
        ),
        told(vec![UserAction::CloseFriendPicker])
    );

    // Adding to the group: "Add", and its members are not listed.
    let mut app = app_with_cap(None);
    user(&mut app, UserAction::OpenFriendPicker(Some(GROUP)));
    let model = friend_picker::model(&app, "").expect("the modal");
    assert_eq!(model.mode, friend_picker::Mode::Add(GROUP));
    assert_eq!(model.button, friend_picker::ADD);
    let listed: Vec<Snowflake> = model
        .groups
        .iter()
        .flat_map(|g| g.friends.iter().map(|f| f.row.user_id))
        .collect();
    assert_eq!(listed, [LINUS]);
    user(&mut app, UserAction::ToggleFriendPick(LINUS));
    let mut local = Local::default();
    assert_eq!(
        update(
            &app,
            &mut local,
            dms::Message::Picker(friend_picker::Message::Submit)
        ),
        told(vec![UserAction::AddRecipients {
            channel_id: GROUP,
            users: vec![LINUS]
        }])
    );
}

#[test]
fn group_settings_emits_edit() {
    let mut app = app();
    let mut local = Local::default();
    assert!(update(&app, &mut local, dms::Message::EditGroup(GROUP)).is_empty());
    let form = local
        .account
        .dms
        .settings
        .clone()
        .expect("the modal is open");
    assert_eq!(form.name, "Weekend plans");
    let model = group_settings::model(&app, &form);
    assert_eq!(model.change_label, group_settings::UPLOAD_ICON);
    assert!(!model.can_remove);
    assert_eq!(model.placeholder, "Weekend plans");

    let settings = |message| dms::Message::Settings(message);
    // The name is cut at 100 characters, as the input's `maxLength`.
    update(
        &app,
        &mut local,
        settings(group_settings::Message::Name("x".repeat(120))),
    );
    assert_eq!(
        local
            .account
            .dms
            .settings
            .as_ref()
            .expect("open")
            .name
            .chars()
            .count(),
        100
    );
    update(
        &app,
        &mut local,
        settings(group_settings::Message::Name("Weekend plans 2".to_owned())),
    );
    assert_eq!(
        update(&app, &mut local, settings(group_settings::Message::Save)),
        told(vec![UserAction::EditGroupDm {
            channel_id: GROUP,
            name: Some("Weekend plans 2".to_owned()),
            icon: None,
        }])
    );
    assert_eq!(local.account.dms.settings, None, "saving closes the modal");

    // "Upload icon" asks the store for the dialog; the picked file goes out with "Save".
    update(&app, &mut local, dms::Message::EditGroup(GROUP));
    let actions = main::update(
        &mut local,
        Message::Dms(settings(group_settings::Message::ChangeIcon)),
        &app,
    );
    assert_eq!(
        told(actions),
        told(vec![UserAction::OpenFileDialog(
            flaxative_core::chat::port::FileDialog::GroupIcon { channel_id: GROUP }
        )])
    );
    let file = FileRef {
        id: 7,
        source: FileSource::Path(PathBuf::from("/tmp/beach.png")),
        name: "beach.png".to_owned(),
        size: 2048,
        content_type: "image/png".to_owned(),
    };
    app.apply(CoreEvent::Files(FilesPicked {
        purpose: FilePurpose::GroupIcon { channel_id: GROUP },
        files: vec![file.clone()],
    }));
    let model = group_settings::model(&app, local.account.dms.settings.as_ref().expect("open"));
    assert_eq!(model.picked.as_deref(), Some("beach.png"));
    assert_eq!(model.change_label, group_settings::CHANGE_ICON);
    assert!(model.can_remove);
    assert_eq!(
        update(&app, &mut local, settings(group_settings::Message::Save)),
        told(vec![UserAction::EditGroupDm {
            channel_id: GROUP,
            name: Some("Weekend plans".to_owned()),
            icon: Some(Some(file)),
        }])
    );

    // "Remove icon" saves without one.
    update(&app, &mut local, dms::Message::EditGroup(GROUP));
    update(
        &app,
        &mut local,
        settings(group_settings::Message::RemoveIcon),
    );
    assert_eq!(
        update(&app, &mut local, settings(group_settings::Message::Save)),
        told(vec![UserAction::EditGroupDm {
            channel_id: GROUP,
            name: Some("Weekend plans".to_owned()),
            icon: Some(None),
        }])
    );
    // Cancel closes without telling the store.
    update(&app, &mut local, dms::Message::EditGroup(GROUP));
    assert!(update(&app, &mut local, settings(group_settings::Message::Cancel)).is_empty());
    assert_eq!(local.account.dms.settings, None);
}

#[test]
fn welcome_strings() {
    let app = app();
    let dm = dm_welcome(&app, DM_ADA).expect("the DM's welcome");
    let text: Vec<(String, bool)> = welcome::sentence(&dm);
    assert_eq!(
        text,
        [
            ("Say hi to ".to_owned(), false),
            ("Ada L.".to_owned(), true),
            (". Your DM starts here.".to_owned(), false),
        ]
    );
    let group = dm_welcome(&app, GROUP).expect("the group's welcome");
    assert_eq!(
        welcome::sentence(&group),
        [
            ("Welcome to ".to_owned(), false),
            ("Weekend plans".to_owned(), true),
            (". Add friends to get the group going.".to_owned(), false),
        ]
    );
    assert_eq!(welcome::EDIT_GROUP, "Edit group");
    assert_eq!(ADD_FRIENDS_TO_GROUP, "Add friends to group");
    let mut local = Local::default();
    assert_eq!(
        update(&app, &mut local, dms::Message::AddFriends(GROUP)),
        told(vec![UserAction::OpenFriendPicker(Some(GROUP))])
    );
}

#[test]
fn header_buttons_by_kind() {
    let mut app = app();
    let kinds = |app: &App| -> Option<Vec<HeaderButtonKind>> {
        dms::header_model(app).map(|model| model.buttons.iter().map(|b| b.kind).collect())
    };

    // A DM with a friend: Pins and "Create group DM"; no member list.
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    assert_eq!(
        kinds(&app),
        Some(vec![
            HeaderButtonKind::Pins,
            HeaderButtonKind::CreateGroupDm
        ])
    );
    assert!(!main::model(&app).header.has_members);
    let header = dms::header_model(&app).expect("a DM header");
    let create = header.buttons[1].clone();
    assert_eq!(create.label, dms::CREATE_GROUP_DM);
    let mut local = Local::default();
    assert_eq!(
        update(&app, &mut local, create.message),
        told(vec![
            UserAction::OpenFriendPicker(None),
            UserAction::ToggleFriendPick(ADA),
        ])
    );
    assert_eq!(
        update(&app, &mut local, header.buttons[0].message.clone()),
        told(vec![UserAction::OpenPins(DM_ADA)])
    );

    // The group: Pins, "Add friends to group" and the members toggle; its member list is
    // the user and the recipients, online first, the owner crowned.
    user(&mut app, UserAction::SelectChannel(GROUP));
    assert_eq!(
        kinds(&app),
        Some(vec![HeaderButtonKind::Pins, HeaderButtonKind::AddFriends])
    );
    let model = main::model(&app);
    assert!(model.header.has_members);
    let groups = model.members.expect("the group's member list").groups();
    let labels: Vec<(&str, u64)> = groups.iter().map(|g| (g.label.as_str(), g.count)).collect();
    assert_eq!(labels.iter().map(|(_, n)| n).sum::<u64>(), 3, "{labels:?}");
    assert_eq!(labels[0].0, dms::ONLINE);
    let owner: Vec<&str> = groups
        .iter()
        .flat_map(|g| {
            g.members
                .iter()
                .filter(|m| m.owner)
                .map(|m| m.name.as_str())
        })
        .collect();
    assert_eq!(owner, ["Charlie"]);

    // A full group has no "Add friends to group".
    let mut full = app_with_cap(Some(3));
    user(&mut full, UserAction::SelectChannel(GROUP));
    assert_eq!(kinds(&full), Some(vec![HeaderButtonKind::Pins]));

    // A guild channel has none of these.
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    assert_eq!(kinds(&app), None);
}

/// The DM list's "Friends" entry carries the count of friend requests waiting for an answer
/// (`MentionBadge mentionCount={pendingCount}`); while the friends page covers a DM, "Friends"
/// is the selected row, not the DM (#633).
#[test]
fn friends_entry_badge_and_selection() {
    let mut app = dailyuse_app();
    // hedy's request waits.
    assert_eq!(flaxative_core::social::pending_requests(&app), 1);
    let rows = dms::rows(&app);
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(dms::list_in(&app, &rows, None, None, &local.media, None));
    let texts = harness.texts(&mut frame);
    let friends = texts
        .iter()
        .position(|text| text == "Friends")
        .expect("the Friends entry");
    assert_eq!(
        texts.get(friends + 1).map(String::as_str),
        Some("1"),
        "{texts:?}"
    );
    // Without a request waiting: no badge.
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch(
            "RELATIONSHIP_REMOVE",
            serde_json::json!({"id": common::HEDY.to_string(), "type": 3}),
        )
        .expect("a relationship removal"),
    ));
    assert_eq!(flaxative_core::social::pending_requests(&app), 0);
    let mut frame = harness.frame(dms::list_in(&app, &rows, None, None, &local.media, None));
    let texts = harness.texts(&mut frame);
    assert!(!texts.iter().any(|text| text == "1"), "{texts:?}");

    // The DM with ada open, then "Friends" over it.
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    let mut local = Local::default();
    assert_eq!(
        dms::list_selection(&app, main::friends::shown(&app, &local.account.friends)),
        Some(DM_ADA)
    );
    let actions = main::update(
        &mut local,
        Message::Friends(main::friends::Message::Open),
        &app,
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    assert!(main::friends::shown(&app, &local.account.friends));
    assert_eq!(
        dms::list_selection(&app, main::friends::shown(&app, &local.account.friends)),
        None
    );
}

/// A muted DM row is drawn as the original's `.dmItemMuted`: `--text-tertiary-muted` unless
/// selected, hovered or unread, and the whole row at half opacity (#633).
#[test]
fn muted_dm_row_is_dimmed() {
    let app = textchat_app(None);
    let theme = flaxative_ui::theme::view_theme();
    assert_eq!(
        dms::row_text_color(&theme, false, true),
        theme.colors().text_tertiary_muted
    );
    assert_eq!(
        dms::row_text_color(&theme, true, true),
        theme.colors().text_primary
    );
    assert_eq!(
        dms::row_text_color(&theme, false, false),
        theme.colors().text_primary_muted
    );
    assert!((dms::MUTED_OPACITY - 0.5).abs() < f32::EPSILON);

    let local = Local::default();
    let mut row = dm_row(&app, DM_ADA).expect("the DM with ada");
    row.unread = false;
    let mut harness = Harness::new();
    let brightness = |harness: &mut Harness, muted: bool| -> u64 {
        let mut model = row.clone();
        model.muted = muted;
        let frame = harness.frame(
            container(dms::row_view(&model, false, false, &local.media, None)).style(
                |theme: &flaxative_ui::theme::Theme| container::Style {
                    background: Some(theme.colors().background_secondary.into()),
                    ..container::Style::default()
                },
            ),
        );
        harness
            .draw(
                &frame,
                Point::new(899.0, 599.0),
                if muted { "dm_row_muted" } else { "dm_row" },
            )
            .chunks(4)
            .map(|pixel| u64::from(pixel[0]) + u64::from(pixel[1]) + u64::from(pixel[2]))
            .sum()
    };
    let plain = brightness(&mut harness, false);
    let muted = brightness(&mut harness, true);
    assert!(muted < plain, "muted {muted}, plain {plain}");
}

/// A DM row's custom status emoji (a community's) is asked for and drawn as the member
/// list's is (#600).
#[test]
fn dm_row_custom_status_emoji_is_wanted() {
    const EMOJI: u64 = 1_554_249_999_999_999_001;
    let mut app = app();
    user(&mut app, UserAction::SelectGuild(None));
    let presence = serde_json::json!({
        "op": 0, "t": "PRESENCE_UPDATE", "s": 9,
        "d": {
            "user": {"id": ADA.to_string()},
            "status": "online", "afk": false, "mobile": false,
            "custom_status": {"text": "shipping", "emoji_id": EMOJI.to_string(), "emoji_name": "party"},
        },
    });
    app.apply(CoreEvent::Gateway(common::dispatch(&presence.to_string())));
    let model = main::model(&app);
    let row = model
        .sidebar
        .dms
        .iter()
        .flatten()
        .find(|row| row.channel_id == DM_ADA)
        .expect("the DM with ada");
    assert!(
        row.custom_status
            .as_ref()
            .is_some_and(|status| status.emoji.is_some()),
        "{:?}",
        row.custom_status
    );
    let local = Local::default();
    let (still, _) = main::media::wanted(&model, &app, &local);
    assert!(
        still
            .iter()
            .any(|url| url.path().contains(&format!("/emojis/{EMOJI}"))),
        "{still:?}"
    );
}
