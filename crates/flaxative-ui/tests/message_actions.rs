//! Message actions (Text chat plan, Task 29; spec §3.6, §9.6, #129): the hover bar with
//! Shift and its settings, the context menu against the store's `ActionsModel`, the confirms
//! with their strings and their Shift bypass, the forward modal's limit and the double-click
//! setting. The store is the devserver `textchat` scenario's READY
//! (`fixtures/gateway/textchat_ready.json`, where the user, charlie, is a moderator of Forked)
//! driven through `App::apply`, with a few messages in #general.
//!
//! Nothing here builds a renderer, so this binary runs on every CI runner; the pictures are
//! the `message_hover_bar`, `message_context_menu`, `delete_confirm` and `forward_modal`
//! screenshot tests.

use flaxative_core::chat::{CopyWhat, EmojiRef, MessageAction, PickTarget};
use flaxative_core::selectors::message_actions;
use flaxative_core::{ApiResult, App, Auth, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::message_actions::{
    self, Message, State, confirm, forward, hover_bar, menu,
};
use flaxative_ui::screens::main::{self, expressions, messages};
use fluxer_proto::{GatewayEvent, Message as ProtoMessage, Permissions, Snowflake};
use iced::keyboard::Modifiers;
use iced::{Point, Rectangle, Size};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
/// #releases, an announcement channel (Text chat 41's fixture), where the moderator may send.
const RELEASES: Snowflake = Snowflake(1_554_245_923_565_993_990);
const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
const GROUP_DM: Snowflake = Snowflake(1_554_246_065_299_914_760);
const ME: &str = "1554240000000000001";
const ADA: &str = "1554240000000000002";
/// Ada's message in #general.
const ADAS: Snowflake = Snowflake(1_554_249_000_000_000_300);
/// The user's own message in #general.
const MINE: Snowflake = Snowflake(1_554_249_000_000_000_301);

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn author(id: &str, username: &str) -> Value {
    json!({ "id": id, "username": username, "discriminator": "0000", "avatar": null })
}

fn message(id: Snowflake, author: Value, content: &str, extra: &Value) -> ProtoMessage {
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": author,
        "type": 0,
        "content": content,
        "timestamp": "2026-11-11T13:50:00Z",
    });
    if let (Some(value), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (key, field) in extra {
            value.insert(key.clone(), field.clone());
        }
    }
    serde_json::from_value(value).expect("a message")
}

/// Logged in with the textchat READY, #general open with Ada's message (with a 🎉 reaction)
/// and the user's own.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    let reactions = json!({
        "reactions": [{ "emoji": { "id": null, "name": "🎉" }, "count": 2, "me": false }]
    });
    let items = vec![
        message(MINE, author(ME, "charlie"), "I can take it.", &json!({})),
        message(
            ADAS,
            author(ADA, "ada"),
            "Who is writing the changelog?",
            &reactions,
        ),
    ];
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items,
    }));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app
}

fn labels(entries: &[hover_bar::BarEntry]) -> Vec<&'static str> {
    entries
        .iter()
        .map(|entry| match entry {
            hover_bar::BarEntry::Reaction(_) => "<emoji>",
            hover_bar::BarEntry::Divider => "|",
            hover_bar::BarEntry::Button(button) => button.label,
        })
        .collect()
}

fn bar(app: &App, message: Snowflake, shift: bool) -> Vec<&'static str> {
    labels(&hover_bar::model(app, GENERAL, message, shift).expect("the bar shows"))
}

/// What opening a menu or an expanded bar with a bookmark item sends.
fn refresh(message_id: Snowflake) -> UserAction {
    UserAction::RefreshBookmark {
        channel_id: GENERAL,
        message_id,
    }
}

/// The bookmark state is asked for when the bar that shows it is on screen: Shift over a
/// hovered row, or a row hovered with Shift held. A plain hover asks nothing.
#[test]
fn only_the_expanded_bar_asks_for_the_bookmark() {
    let mut app = app();
    let mut local = Local::default();
    local.account.messages.sync(&app);
    let hover = |local: &mut Local, app: &App, message, entered| {
        let hovered = messages::Message::Hovered { message, entered };
        bookmark_actions(main::update(local, main::Message::Messages(hovered), app))
    };
    let modifiers = |local: &mut Local, app: &App, held| {
        let modifiers = expressions::Message::Modifiers(held);
        bookmark_actions(main::update(
            local,
            main::Message::Expressions(modifiers),
            app,
        ))
    };
    let none: [UserAction; 0] = [];

    assert_actions!(hover(&mut local, &app, ADAS, true), none);
    assert_actions!(
        modifiers(&mut local, &app, Modifiers::SHIFT),
        [refresh(ADAS)]
    );
    assert_actions!(hover(&mut local, &app, ADAS, false), none);
    assert_actions!(hover(&mut local, &app, MINE, true), [refresh(MINE)]);
    assert_actions!(modifiers(&mut local, &app, Modifiers::empty()), none);
    // No row hovered: Shift alone asks nothing.
    assert_actions!(hover(&mut local, &app, MINE, false), none);
    assert_actions!(modifiers(&mut local, &app, Modifiers::SHIFT), none);
    // The bar does not expand: it has no bookmark button.
    app.chat.settings.show_message_action_bar_shift_expand = false;
    assert_actions!(hover(&mut local, &app, ADAS, true), none);
}

fn bookmark_actions(actions: Vec<UserAction>) -> Vec<UserAction> {
    actions
        .into_iter()
        .filter(|action| matches!(action, UserAction::RefreshBookmark { .. }))
        .collect()
}

#[test]
fn hover_bar_items_and_shift() {
    let mut app = app();
    // `MessageActionBar.tsx:463-690`: three quick reactions, the divider, Add reaction, Reply
    // (or Edit on the user's own), Forward, More.
    assert_eq!(
        bar(&app, ADAS, false),
        [
            "<emoji>",
            "<emoji>",
            "<emoji>",
            "|",
            "Add reaction",
            "Reply",
            "Forward",
            "More"
        ]
    );
    assert_eq!(
        bar(&app, MINE, false),
        [
            "<emoji>",
            "<emoji>",
            "<emoji>",
            "|",
            "Add reaction",
            "Edit message",
            "Forward",
            "More"
        ]
    );
    // Shift: the quick reactions and their divider give way to Copy message ID, Copy message
    // link, Mark as unread, Bookmark, Pin and Create thread (Forked has threads); More
    // becomes Delete (the user moderates Forked).
    assert_eq!(
        bar(&app, ADAS, true),
        [
            "Copy message ID",
            "Copy message link",
            "Mark as unread",
            "Bookmark message",
            "Pin message",
            "Create thread",
            "Reply",
            "Add reaction",
            "Forward",
            "Delete message"
        ]
    );
    assert_eq!(
        bar(&app, MINE, true),
        [
            "Copy message ID",
            "Copy message link",
            "Mark as unread",
            "Bookmark message",
            "Pin message",
            "Create thread",
            "Reply",
            "Add reaction",
            "Edit message",
            "Forward",
            "Delete message"
        ]
    );
    // Delete is red; the icons are 20 px Phosphor icons in 1.75 rem buttons.
    let shifted = hover_bar::model(&app, GENERAL, ADAS, true).expect("the bar");
    let delete = shifted
        .iter()
        .find_map(|entry| match entry {
            hover_bar::BarEntry::Button(button) if button.action == MessageAction::Delete => {
                Some(button)
            }
            _ => None,
        })
        .expect("Delete under Shift");
    assert!(delete.danger);
    assert!((hover_bar::ITEM_SIZE - 28.0).abs() < f32::EPSILON);
    assert!((hover_bar::ICON_SIZE - 20.0).abs() < f32::EPSILON);

    // The quick reactions are the frecency's, then 👍 👌 🎉.
    let reactions: Vec<_> = hover_bar::model(&app, GENERAL, ADAS, false)
        .expect("the bar")
        .into_iter()
        .filter_map(|entry| match entry {
            hover_bar::BarEntry::Reaction(emoji) => Some(emoji),
            hover_bar::BarEntry::Divider | hover_bar::BarEntry::Button(_) => None,
        })
        .collect();
    assert_eq!(
        reactions,
        flaxative_core::selectors::quick_reactions(&app, Some(GENERAL), 3),
        "the store's first three quick reactions"
    );
    assert_eq!(
        hover_bar::quick_reaction_tooltip(&EmojiRef::Unicode("👍".into())),
        "👍 · Click to react"
    );
    assert_eq!(
        hover_bar::quick_reaction_tooltip(&EmojiRef::Custom {
            id: Snowflake(999),
            name: "parrot".into(),
            animated: false,
        }),
        ":parrot: · Click to react"
    );

    // "Show quick reactions" off: no emoji and no divider.
    app.chat.settings.show_message_action_bar_quick_reactions = false;
    assert_eq!(
        bar(&app, ADAS, false),
        ["Add reaction", "Reply", "Forward", "More"]
    );
    // "Expand with Shift" off: Shift changes nothing.
    app.chat.settings.show_message_action_bar_shift_expand = false;
    assert_eq!(
        bar(&app, ADAS, true),
        ["Add reaction", "Reply", "Forward", "More"]
    );
    // "Only show More": More alone, Shift or not.
    app.chat.settings.show_message_action_bar_only_more = true;
    app.chat.settings.show_message_action_bar_shift_expand = true;
    assert_eq!(bar(&app, ADAS, false), ["More"]);
    assert_eq!(bar(&app, ADAS, true), ["More"]);
    // The bar off: none.
    app.chat.settings.show_message_action_bar = false;
    assert!(hover_bar::model(&app, GENERAL, ADAS, false).is_none());
    // An unknown message has none either.
    app.chat.settings.show_message_action_bar = true;
    assert!(hover_bar::model(&app, GENERAL, Snowflake(42), false).is_none());

    // More opens the context menu beside the button; Add reaction the emoji picker for a
    // reaction to the message.
    let mut state = State::default();
    let anchor = Rectangle::new(Point::new(900.0, 300.0), Size::new(28.0, 28.0));
    let outcome = message_actions::update(
        &mut state,
        Message::Action {
            channel_id: GENERAL,
            message_id: ADAS,
            action: MessageAction::More,
            anchor: Some(anchor),
        },
        &app,
    );
    assert_actions!(outcome.actions, [refresh(ADAS)]);
    let open = state.menu.as_ref().expect("More opens the menu");
    assert_eq!((open.channel_id, open.message_id), (GENERAL, ADAS));
    assert!(
        open.position.x < anchor.x,
        "the menu opens left of the button"
    );
    let outcome = message_actions::update(
        &mut state,
        Message::Action {
            channel_id: GENERAL,
            message_id: ADAS,
            action: MessageAction::AddReaction,
            anchor: Some(anchor),
        },
        &app,
    );
    assert!(state.menu.is_none(), "an action closes the menu");
    assert_eq!(
        outcome.picker,
        Some(expressions::Message::Open {
            target: PickTarget::Reaction {
                channel_id: GENERAL,
                message_id: ADAS,
            },
            anchor: Some(anchor),
        })
    );
    // A quick reaction reacts with that emoji.
    let thumbs = flaxative_core::selectors::quick_reactions(&app, Some(GENERAL), 1)
        .pop()
        .expect("a quick reaction");
    let outcome = message_actions::update(
        &mut state,
        Message::QuickReaction {
            channel_id: GENERAL,
            message_id: ADAS,
            emoji: thumbs.clone(),
        },
        &app,
    );
    assert_actions!(
        outcome.actions,
        [UserAction::PickEmoji {
            target: PickTarget::Reaction {
                channel_id: GENERAL,
                message_id: ADAS,
            },
            emoji: thumbs,
            keep_open: false,
        }]
    );
}

/// The bar draws no button a permission denies, and Edit in a closed thread disabled with the
/// reason as its tooltip; the menu has the reason under its disabled Edit.
#[test]
fn denied_buttons_hide_and_a_blocked_edit_says_why() {
    const THREAD: Snowflake = Snowflake(1_554_249_000_000_000_400);
    const CLOSED: &str = "This thread is closed. Reopen it to edit messages.";
    let mut app = app();
    let thread = json!({
        "t": "THREAD_CREATE",
        "d": {
            "id": THREAD.to_string(),
            "type": 11,
            "guild_id": GUILD.to_string(),
            "parent_id": GENERAL.to_string(),
            "owner_id": ADA,
            "name": "release notes",
            // The user may read here, but neither react, pin nor reply.
            "permission_overwrites": [{
                "id": ME,
                "type": 1,
                "allow": "0",
                "deny": (Permissions::ADD_REACTIONS
                    | Permissions::PIN_MESSAGES
                    | Permissions::SEND_MESSAGES).bits().to_string(),
            }],
            "thread_metadata": {
                "archived": true,
                "auto_archive_duration": 4320,
                "archive_timestamp": "2026-11-12T09:00:00.000Z",
                "locked": false,
            },
        },
    });
    app.apply(CoreEvent::Gateway(dispatch(&thread.to_string())));
    app.apply(CoreEvent::User(UserAction::SelectChannel(THREAD)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: THREAD,
        before: None,
        items: vec![message(
            MINE,
            author(ME, "charlie"),
            "Mine.",
            &json!({ "channel_id": THREAD.to_string() }),
        )],
    }));

    let entries = |shift| hover_bar::model(&app, THREAD, MINE, shift).expect("the bar shows");
    assert_eq!(labels(&entries(false)), [CLOSED, "Forward", "More"]);
    assert_eq!(
        labels(&entries(true)),
        [
            "Copy message ID",
            "Copy message link",
            "Mark as unread",
            "Bookmark message",
            CLOSED,
            "Forward",
            "Delete message"
        ]
    );
    for shift in [false, true] {
        for entry in entries(shift) {
            let hover_bar::BarEntry::Button(button) = entry else {
                panic!("no quick reactions without ADD_REACTIONS: {entry:?}");
            };
            assert_eq!(button.enabled, button.action != MessageAction::Edit);
        }
    }

    let rows: Vec<_> = menu::model(&app, THREAD, MINE)
        .groups
        .into_iter()
        .flatten()
        .collect();
    let edit = rows
        .iter()
        .find(|row| row.action == MessageAction::Edit)
        .expect("Edit in the menu");
    assert_eq!((edit.label, edit.blocked), ("Edit message", Some(CLOSED)));
    assert!(
        rows.iter()
            .all(|row| { row.action == MessageAction::Edit || row.blocked.is_none() })
    );
    assert!(!rows.iter().any(|row| row.action == MessageAction::Reply));
}

#[test]
fn menu_matches_actions_model() {
    let app = app();
    for (id, shift) in [(ADAS, false), (MINE, false), (ADAS, true)] {
        let model = menu::model(&app, GENERAL, id);
        let expected: Vec<Vec<MessageAction>> = message_actions(&app, GENERAL, id, shift)
            .menu
            .into_iter()
            .map(|group| {
                group
                    .items
                    .into_iter()
                    .filter(|item| item.enabled)
                    .map(|item| item.action)
                    .collect::<Vec<_>>()
            })
            .filter(|group| !group.is_empty())
            .collect();
        let got: Vec<Vec<MessageAction>> = model
            .groups
            .iter()
            .map(|group| group.iter().map(|row| row.action).collect())
            .collect();
        assert_eq!(got, expected, "the menu of {id} is the store's");
    }
    // Ada's message, as the user (a moderator) sees it (`MessageContextMenu.tsx:423-664`).
    let model = menu::model(&app, GENERAL, ADAS);
    let text: Vec<Vec<&str>> = model
        .groups
        .iter()
        .map(|group| group.iter().map(|row| row.label).collect())
        .collect();
    assert_eq!(
        text,
        [
            vec!["", "Add reaction", "View reactions"],
            vec!["Reply", "Forward", "Create thread"],
            vec![
                "Copy text",
                "Speak message",
                "Pin message",
                "Bookmark message",
                "Mark as unread",
                "Copy message link"
            ],
            vec![
                "Remove reactions",
                "Remove all reactions",
                "Delete message",
                "Report message"
            ],
            vec!["Copy message ID"],
        ]
    );
    // Four quick reactions in their row; up to 16 in the submenu (`submenuReactionCount`:
    // the frecent emoji, then the four defaults, as `getQuickReactionEmojis`), then "Other
    // reaction…"; the message's reactions under "Remove reactions".
    let quick = &model.groups[0][0];
    assert!(matches!(&quick.kind, menu::RowKind::QuickReactions(emoji) if emoji.len() == 4));
    let add = &model.groups[0][1];
    assert!(
        matches!(&add.kind, menu::RowKind::AddReaction(emoji) if *emoji == flaxative_core::selectors::quick_reactions(&app, Some(GENERAL), 16))
    );
    assert_eq!(menu::ADD_REACTION_COUNT, 16);
    assert_eq!(menu::OTHER_REACTION, "Other reaction…");
    let remove = &model.groups[3][0];
    assert!(
        matches!(&remove.kind, menu::RowKind::RemoveReactions(reactions) if reactions.len() == 1 && reactions[0].name == "🎉")
    );
    assert!(model.groups[3].iter().all(|row| row.danger));

    // A right click opens the menu where the cursor is; Escape or a click outside closes it.
    let mut state = State::default();
    let outcome = message_actions::update(
        &mut state,
        Message::OpenMenu {
            channel_id: GENERAL,
            message_id: ADAS,
            position: Point::new(400.0, 200.0),
        },
        &app,
    );
    assert_actions!(outcome.actions, [refresh(ADAS)]);
    assert_eq!(
        state.menu.as_ref().map(|menu| menu.position),
        Some(Point::new(400.0, 200.0))
    );
    let _ = message_actions::update(&mut state, Message::Submenu(Some(1)), &app);
    assert_eq!(state.menu.as_ref().and_then(|menu| menu.submenu), Some(1));
    let _ = message_actions::update(&mut state, Message::CloseMenu, &app);
    assert!(state.menu.is_none());

    // What the items do.
    let click = |action, shift| {
        let mut state = State {
            shift,
            ..State::default()
        };
        message_actions::update(
            &mut state,
            Message::Action {
                channel_id: GENERAL,
                message_id: ADAS,
                action,
                anchor: None,
            },
            &app,
        )
        .actions
    };
    assert_actions!(
        click(MessageAction::CopyText, false),
        [UserAction::CopyMessage(CopyWhat::Text, GENERAL, ADAS)]
    );
    assert_actions!(
        click(MessageAction::CopyLink, false),
        [UserAction::CopyMessage(CopyWhat::Link, GENERAL, ADAS)]
    );
    assert_actions!(
        click(MessageAction::CopyId, false),
        [UserAction::CopyMessage(CopyWhat::Id, GENERAL, ADAS)]
    );
    // Shift-click on "Copy message ID" copies `{channel}-{message}`.
    assert_actions!(
        click(MessageAction::CopyId, true),
        [UserAction::CopyMessage(CopyWhat::IdPair, GENERAL, ADAS)]
    );
    assert_actions!(
        click(MessageAction::Reply, false),
        [UserAction::StartReply {
            channel_id: GENERAL,
            message_id: ADAS,
            mention: true
        }]
    );
    // Shift-click replies without the mention.
    assert_actions!(
        click(MessageAction::Reply, true),
        [UserAction::StartReply {
            channel_id: GENERAL,
            message_id: ADAS,
            mention: false
        }]
    );
    assert_actions!(
        click(MessageAction::Bookmark, false),
        [UserAction::ToggleBookmark {
            channel_id: GENERAL,
            message_id: ADAS
        }]
    );
    assert_actions!(
        click(MessageAction::MarkUnread, false),
        [UserAction::MarkUnread {
            channel_id: GENERAL,
            message_id: ADAS
        }]
    );
    assert_actions!(
        click(MessageAction::ViewReactions, false),
        [UserAction::OpenReactors {
            channel_id: GENERAL,
            message_id: ADAS,
            emoji: fluxer_proto::ReactionEmoji {
                id: None,
                name: "🎉".to_owned(),
                animated: false,
            },
        }]
    );
}

#[test]
fn shift_click_delete_skips_confirm() {
    let app = app();
    let delete = |shift| {
        let mut state = State {
            shift,
            ..State::default()
        };
        message_actions::update(
            &mut state,
            Message::Action {
                channel_id: GENERAL,
                message_id: ADAS,
                action: MessageAction::Delete,
                anchor: None,
            },
            &app,
        )
        .actions
    };
    assert_actions!(
        delete(false),
        [UserAction::DeleteMessage {
            channel_id: GENERAL,
            message_id: ADAS,
            confirmed: false
        }]
    );
    assert_actions!(
        delete(true),
        [UserAction::DeleteMessage {
            channel_id: GENERAL,
            message_id: ADAS,
            confirmed: true
        }]
    );
    // Pin and unpin too.
    let mut state = State {
        shift: true,
        ..State::default()
    };
    let outcome = message_actions::update(
        &mut state,
        Message::Action {
            channel_id: GENERAL,
            message_id: ADAS,
            action: MessageAction::Pin,
            anchor: None,
        },
        &app,
    );
    assert_actions!(
        outcome.actions,
        [UserAction::PinMessage {
            channel_id: GENERAL,
            message_id: ADAS,
            pin: true,
            confirmed: true
        }]
    );
    // "Remove all reactions" asks first (a confirm of this view), unless Shift.
    let mut state = State::default();
    let outcome = message_actions::update(
        &mut state,
        Message::Action {
            channel_id: GENERAL,
            message_id: ADAS,
            action: MessageAction::RemoveAllReactions,
            anchor: None,
        },
        &app,
    );
    assert!(outcome.actions.is_empty());
    let shown = confirm::model(&app, &state).expect("the remove-all confirm");
    assert_eq!(shown.title, "Remove all reactions");
    let outcome = message_actions::update(
        &mut state,
        Message::Confirm(confirm::Message::Confirm),
        &app,
    );
    assert_actions!(
        outcome.actions,
        [UserAction::RemoveAllReactions {
            channel_id: GENERAL,
            message_id: ADAS,
            emoji: None
        }]
    );
    assert!(confirm::model(&app, &state).is_none());
}

#[test]
fn confirm_modal_strings() {
    let mut app = app();
    let state = State::default();
    assert!(confirm::model(&app, &state).is_none());

    // The store asks; the modal shows its strings (`MessageCommands.tsx:119-123`,
    // `MessageActionUtils.tsx:57-76`, `EmbedLink.tsx:59-78`).
    let mut ask = |action: UserAction| {
        app.apply(CoreEvent::User(action));
        confirm::model(&app, &state).expect("a confirm")
    };
    let delete = ask(UserAction::DeleteMessage {
        channel_id: GENERAL,
        message_id: ADAS,
        confirmed: false,
    });
    assert_eq!(
        (
            delete.title.as_str(),
            delete.body.as_str(),
            delete.primary.as_str()
        ),
        (
            "Delete message",
            "Delete this message? Can't be undone.",
            "Delete"
        )
    );
    assert!(delete.danger && delete.shift_tip && delete.preview);
    let pin = ask(UserAction::PinMessage {
        channel_id: GENERAL,
        message_id: ADAS,
        pin: true,
        confirmed: false,
    });
    assert_eq!(
        (pin.title.as_str(), pin.body.as_str(), pin.primary.as_str()),
        (
            "Pin message",
            "Pin this message to the channel for everyone to see.",
            "Pin"
        )
    );
    assert!(!pin.danger && pin.shift_tip && pin.preview);
    let unpin = ask(UserAction::PinMessage {
        channel_id: GENERAL,
        message_id: ADAS,
        pin: false,
        confirmed: false,
    });
    assert_eq!(
        (
            unpin.title.as_str(),
            unpin.body.as_str(),
            unpin.primary.as_str()
        ),
        ("Unpin message", "Unpin this message?", "Unpin")
    );
    assert!(unpin.shift_tip);
    let suppress = ask(UserAction::SuppressEmbeds {
        channel_id: GENERAL,
        message_id: MINE,
        confirmed: false,
    });
    assert_eq!(
        (suppress.title.as_str(), suppress.primary.as_str()),
        ("Suppress embeds", "Suppress embeds")
    );
    assert_eq!(
        suppress.body,
        "Are you sure you want to suppress all link embeds on this message? This action will \
         hide all embeds from this message."
    );
    assert!(suppress.danger && !suppress.shift_tip);
    // `ConfirmModal.tsx`: "Pro tip:" and the Shift line; "Cancel".
    assert_eq!(confirm::SHIFT_TIP_LABEL, "Pro tip:");
    assert_eq!(
        confirm::SHIFT_TIP,
        "Hold Shift while choosing this action to skip this confirmation."
    );
    assert_eq!(confirm::CANCEL, "Cancel");
    assert!((confirm::WIDTH - 440.0).abs() < f32::EPSILON);

    // Cancel closes the store's confirm; the primary button confirms.
    let mut state = State::default();
    app.apply(CoreEvent::User(UserAction::DeleteMessage {
        channel_id: GENERAL,
        message_id: ADAS,
        confirmed: false,
    }));
    let outcome =
        message_actions::update(&mut state, Message::Confirm(confirm::Message::Cancel), &app);
    assert_actions!(outcome.actions, [UserAction::CloseConfirm]);
    let outcome = message_actions::update(
        &mut state,
        Message::Confirm(confirm::Message::Confirm),
        &app,
    );
    assert_actions!(
        outcome.actions,
        [UserAction::DeleteMessage {
            channel_id: GENERAL,
            message_id: ADAS,
            confirmed: true
        }]
    );
    // The `@everyone` confirm is the composer's, not a modal.
    app.apply(CoreEvent::User(UserAction::CloseConfirm));
    assert!(confirm::model(&app, &State::default()).is_none());
}

#[test]
fn forward_limit_5() {
    let app = app();
    let mut state = State::default();
    let _ = message_actions::update(
        &mut state,
        Message::Action {
            channel_id: GENERAL,
            message_id: ADAS,
            action: MessageAction::Forward,
            anchor: None,
        },
        &app,
    );
    let open = state.forward.as_ref().expect("Forward opens the modal");
    assert_eq!((open.channel_id, open.message_id), (GENERAL, ADAS));
    let model = forward::model(&app, open);
    assert_eq!(model.send_label, "Send (0/5)");
    assert!(!model.can_send);
    // Destinations: the DMs (latest first), then the guild's text channels the user may
    // send in; the channel the message is in is not offered, nor #announcements, where
    // `@everyone` may not send. Announcement channels count as text channels.
    let ids: Vec<Snowflake> = model.rows.iter().map(|row| row.channel_id).collect();
    assert_eq!(ids, [GROUP_DM, DM_ADA, RELEASES]);
    assert!(!ids.contains(&ANNOUNCEMENTS));
    assert_eq!(model.rows[0].name, "Weekend plans");
    assert_eq!(model.rows[1].name, "ada");
    assert_eq!(model.rows[1].kind, forward::DestinationKind::Dm);
    assert_eq!(model.rows[1].detail, None);

    // The search filters by name.
    let _ = message_actions::update(
        &mut state,
        Message::Forward(forward::Message::Query("ADA".to_owned())),
        &app,
    );
    let open = state.forward.as_ref().expect("still open");
    let ids: Vec<Snowflake> = forward::model(&app, open)
        .rows
        .iter()
        .map(|row| row.channel_id)
        .collect();
    assert_eq!(ids, [DM_ADA]);

    // Up to five: a sixth is refused, and the rows not chosen are disabled.
    let mut open = forward::State::new(GENERAL, ADAS);
    for n in 0..6u64 {
        open.toggle(Snowflake(100 + n));
    }
    assert_eq!(open.selected.len(), forward::LIMIT);
    assert_eq!(forward::LIMIT, 5);
    assert_eq!(forward::send_label(5, 5), "Send (5/5)");
    open.toggle(Snowflake(100));
    assert_eq!(open.selected.len(), 4, "a second click unselects");

    // Send forwards to the chosen channels with the comment, and closes the modal.
    let _ = message_actions::update(
        &mut state,
        Message::Forward(forward::Message::Query(String::new())),
        &app,
    );
    for destination in [DM_ADA, GROUP_DM] {
        let _ = message_actions::update(
            &mut state,
            Message::Forward(forward::Message::Toggle(destination)),
            &app,
        );
    }
    let _ = message_actions::update(
        &mut state,
        Message::Forward(forward::Message::Comment("for the notes".to_owned())),
        &app,
    );
    let shown = forward::model(&app, state.forward.as_ref().expect("open"));
    assert_eq!(shown.send_label, "Send (2/5)");
    assert!(shown.can_send);
    let outcome =
        message_actions::update(&mut state, Message::Forward(forward::Message::Send), &app);
    assert_actions!(
        outcome.actions,
        [UserAction::Forward {
            channel_id: GENERAL,
            message_id: ADAS,
            destinations: vec![DM_ADA, GROUP_DM],
            comment: "for the notes".to_owned(),
        }]
    );
    assert!(state.forward.is_none());
    assert_eq!(forward::TITLE, "Forward message");
    assert_eq!(forward::COMMENT_PLACEHOLDER, "Add a comment (optional)");
}

/// The warning before a reply goes against its author's preference (`ChannelReplyBar.tsx`), in
/// both directions.
#[test]
fn reply_mention_warning_strings_and_answers() {
    for (flags, body) in [
        (
            1,
            "ada prefers to be @mentioned on replies. Send without the mention anyway?",
        ),
        (
            2,
            "ada prefers replies without an @mention. Send with the mention anyway?",
        ),
    ] {
        let mut app = app();
        let mut user = author(ADA, "ada");
        user["mention_flags"] = json!(flags);
        let update = json!({
            "guild_id": GUILD.to_string(),
            "user": user,
            "roles": [],
            "joined_at": "2026-11-11T14:02:07.120Z",
        });
        app.apply(CoreEvent::Gateway(
            GatewayEvent::from_dispatch("GUILD_MEMBER_UPDATE", update).expect("member update"),
        ));
        app.apply(CoreEvent::User(UserAction::StartReply {
            channel_id: GENERAL,
            message_id: ADAS,
            mention: true,
        }));
        let mut state = State::default();
        assert_eq!(confirm::model(&app, &state), None);
        app.apply(CoreEvent::User(UserAction::ToggleReplyMention(GENERAL)));

        let shown = confirm::model(&app, &state).expect("the warning");
        assert_eq!(shown.title, "Override mention preference?");
        assert_eq!(shown.body, body);
        assert_eq!(shown.primary, "Ignore preference");
        assert!(!shown.danger && !shown.shift_tip && !shown.preview && !shown.alert);
        for (message, action) in [
            (confirm::Message::Cancel, UserAction::CloseConfirm),
            (confirm::Message::Confirm, UserAction::ConfirmReplyMention),
        ] {
            let outcome = message_actions::update(&mut state, Message::Confirm(message), &app);
            assert_actions!(outcome.actions, [action]);
        }
    }
}

/// The token warning (fluxerapp/fluxer#4879) over the forward modal: it never shows the
/// token, "Cancel" goes back to the modal as it was, "Send anyway" closes both.
#[test]
fn token_warning_over_the_forward_modal() {
    let mut app = app();
    let token = format!("flx_{}", "A1b2".repeat(9));
    let mut open = forward::State::new(GENERAL, ADAS);
    open.toggle(DM_ADA);
    open.comment = token.clone();
    let mut state = State {
        forward: Some(open),
        ..State::default()
    };
    let send = |state: &mut State, app: &mut App| {
        let outcome = message_actions::update(state, Message::Forward(forward::Message::Send), app);
        for action in outcome.actions {
            app.apply(CoreEvent::User(action));
        }
    };
    send(&mut state, &mut app);
    let shown = confirm::model(&app, &state).expect("the warning");
    assert_eq!(shown.title, confirm::TOKEN_WARNING_TITLE);
    assert_eq!(shown.body, confirm::TOKEN_WARNING_BODY);
    assert_eq!(shown.primary, confirm::SEND_ANYWAY);
    assert!(!shown.shift_tip && !shown.preview);
    assert!(!format!("{shown:?}").contains(&token));

    let outcome =
        message_actions::update(&mut state, Message::Confirm(confirm::Message::Cancel), &app);
    assert_actions!(outcome.actions, [UserAction::CloseConfirm]);
    app.apply(CoreEvent::User(UserAction::CloseConfirm));
    let open = state.forward.as_ref().expect("the modal is still open");
    assert_eq!(open.selected, [DM_ADA]);
    assert_eq!(open.comment, token);

    send(&mut state, &mut app);
    let outcome = message_actions::update(
        &mut state,
        Message::Confirm(confirm::Message::Confirm),
        &app,
    );
    assert_actions!(outcome.actions, [UserAction::ConfirmAuthToken]);
    assert!(state.forward.is_none());
}

/// The forwarded message's own token asks too, with no comment. When the message changes under
/// the warning, "Send anyway" sends nothing and goes back to the modal.
#[test]
fn token_in_the_message_keeps_the_forward_modal_open() {
    let mut app = app();
    let change = |app: &mut App, content: &str| {
        let update = json!({
            "id": ADAS.to_string(),
            "channel_id": GENERAL.to_string(),
            "content": content,
        });
        app.apply(CoreEvent::Gateway(GatewayEvent::MessageUpdate(Box::new(
            serde_json::from_value(update).expect("update"),
        ))));
    };
    change(&mut app, &format!("flx_{}", "A1b2".repeat(9)));
    let mut open = forward::State::new(GENERAL, ADAS);
    open.toggle(DM_ADA);
    let mut state = State {
        forward: Some(open),
        ..State::default()
    };
    let outcome =
        message_actions::update(&mut state, Message::Forward(forward::Message::Send), &app);
    assert!(state.forward.is_some());
    for action in outcome.actions {
        app.apply(CoreEvent::User(action));
    }
    let shown = confirm::model(&app, &state).expect("the warning");
    assert_eq!(shown.title, confirm::TOKEN_WARNING_TITLE);

    change(&mut app, "no token any more");
    let outcome = message_actions::update(
        &mut state,
        Message::Confirm(confirm::Message::Confirm),
        &app,
    );
    assert_actions!(outcome.actions, [UserAction::ConfirmAuthToken]);
    let effects = app.apply(CoreEvent::User(UserAction::ConfirmAuthToken));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(app.chat.confirm, None);
    let open = state.forward.as_ref().expect("the modal is still open");
    assert_eq!(open.selected, [DM_ADA]);
}

#[test]
fn double_click_edit_or_reply_setting() {
    let mut app = app();
    let double = |app: &App, message_id| {
        message_actions::update(
            &mut State::default(),
            Message::DoubleClick {
                channel_id: GENERAL,
                message_id,
            },
            app,
        )
        .actions
    };
    // Off by default (`messageDoubleClickActions`).
    assert!(double(&app, MINE).is_empty());
    assert!(double(&app, ADAS).is_empty());
    app.chat.settings.message_double_click_actions = true;
    assert_actions!(
        double(&app, MINE),
        [UserAction::StartEdit {
            channel_id: GENERAL,
            message_id: MINE
        }]
    );
    assert_actions!(
        double(&app, ADAS),
        [UserAction::StartReply {
            channel_id: GENERAL,
            message_id: ADAS,
            mention: true
        }]
    );
    // Nothing for a message the store does not have.
    assert!(double(&app, Snowflake(42)).is_empty());
}

/// "Create thread" tells the store nothing: it opens Text chat 31's create pane on the
/// message, through `Outcome::create_thread`.
#[test]
fn create_thread_opens_the_create_pane() {
    let app = app();
    let mut state = State::default();
    let outcome = message_actions::update(
        &mut state,
        Message::Action {
            channel_id: GENERAL,
            message_id: ADAS,
            action: MessageAction::CreateThread,
            anchor: None,
        },
        &app,
    );
    assert!(outcome.actions.is_empty());
    assert!(outcome.picker.is_none());
    assert_eq!(outcome.create_thread, Some((GENERAL, ADAS)));
}

/// The generic confirm (Daily use 33) draws every daily-use confirm of the store with the
/// original's strings (`RelationshipActionUtils.tsx`, `FriendListItem.tsx:120-167`,
/// `CloseDMConfirmation.tsx`, `DMActionUtils.tsx:23-38`, `useDeleteAttachment.tsx:33-50`)
/// and sends the action that accepts it.
#[test]
fn confirm_strings_for_each_new_variant() {
    use flaxative_core::chat::RelationshipConfirm;
    use flaxative_core::{FriendAction, FriendSurface};
    let mut app = daily::dailyuse_app();
    let state = State::default();
    let hedy = Snowflake(daily::HEDY);
    let nova = Snowflake(daily::NOVA);
    let ada = Snowflake(daily::ADA);
    let mallory = Snowflake(daily::MALLORY);
    let mut ask = |confirm: flaxative_core::chat::Confirm| {
        app.chat.confirm = Some(confirm);
        let shown = confirm::model(&app, &state).expect("a confirm");
        let accept = confirm::update(&mut State::default(), confirm::Message::Confirm, &app);
        (shown, accept)
    };
    let relationship =
        |action, user_id| flaxative_core::chat::Confirm::Relationship { action, user_id };
    let table = [
        (
            relationship(RelationshipConfirm::Accept, hedy),
            "Accept friend request",
            "Accept the friend request from Hedy?",
            "Accept",
            false,
            FriendAction::Accept(hedy),
            FriendSurface::Menu,
        ),
        (
            relationship(RelationshipConfirm::Ignore, hedy),
            "Ignore friend request",
            "Ignore the friend request from Hedy?",
            "Ignore",
            true,
            FriendAction::Ignore(hedy),
            FriendSurface::FriendsRow,
        ),
        (
            relationship(RelationshipConfirm::Cancel, nova),
            "Cancel friend request",
            "Cancel your friend request to Nova?",
            "Cancel friend request",
            true,
            FriendAction::Cancel(nova),
            FriendSurface::FriendsRow,
        ),
        (
            relationship(RelationshipConfirm::Remove, ada),
            "Remove friend",
            "Remove Ada L. from your friends?",
            "Remove friend",
            true,
            FriendAction::Remove(ada),
            FriendSurface::Menu,
        ),
        (
            relationship(RelationshipConfirm::Block, ada),
            "Block user",
            "Block Ada L.? They won't be able to message or friend you.",
            "Block",
            true,
            FriendAction::Block(ada),
            FriendSurface::Menu,
        ),
        (
            relationship(RelationshipConfirm::Unblock, mallory),
            "Unblock user",
            "Unblock mallory?",
            "Unblock",
            false,
            FriendAction::Unblock(mallory),
            FriendSurface::Menu,
        ),
    ];
    for (asked, title, body, primary, danger, action, surface) in table {
        let (shown, accept) = ask(asked);
        assert_eq!(
            (
                shown.title.as_str(),
                shown.body.as_str(),
                shown.primary.as_str()
            ),
            (title, body, primary)
        );
        assert_eq!(shown.danger, danger, "{title}");
        assert!(!shown.preview && shown.message.is_none());
        assert_actions!(
            accept,
            [UserAction::Friend {
                action,
                surface,
                confirmed: true
            }]
        );
    }
    let (shown, accept) = ask(flaxative_core::chat::Confirm::CloseDm { channel_id: DM_ADA });
    assert_eq!(
        (
            shown.title.as_str(),
            shown.body.as_str(),
            shown.primary.as_str()
        ),
        (
            "Close DM",
            "Close your DM with Ada L.? You can reopen it anytime.",
            "Close DM"
        )
    );
    assert!(shown.danger);
    assert_actions!(
        accept,
        [UserAction::CloseDm {
            channel_id: DM_ADA,
            confirmed: true
        }]
    );
    let (shown, accept) = ask(flaxative_core::chat::Confirm::OpenBlockedDm { user_id: mallory });
    assert_eq!(
        (
            shown.title.as_str(),
            shown.body.as_str(),
            shown.primary.as_str()
        ),
        (
            "Open DM",
            "You blocked mallory. You won't be able to send messages unless you unblock them.",
            "Open DM"
        )
    );
    assert!(!shown.danger);
    assert_actions!(
        accept,
        [UserAction::MessageUser {
            user_id: mallory,
            confirmed: true
        }]
    );
    let attachment = Snowflake(7);
    let (shown, accept) = ask(flaxative_core::chat::Confirm::DeleteAttachment {
        channel_id: GENERAL,
        message_id: ADAS,
        attachment_id: attachment,
    });
    assert_eq!(
        (
            shown.title.as_str(),
            shown.body.as_str(),
            shown.primary.as_str()
        ),
        (
            "Delete attachment",
            "Are you sure you want to delete this attachment? This action cannot be undone and \
             will remove the attachment from this message.",
            "Delete attachment"
        )
    );
    assert!(shown.danger);
    assert_actions!(
        accept,
        [UserAction::DeleteAttachment {
            channel_id: GENERAL,
            message_id: ADAS,
            attachment_id: attachment,
            confirmed: true
        }]
    );
    // The leave confirms have their own modal (`modals::leave`), with its switch.
    app.chat.confirm = Some(flaxative_core::chat::Confirm::LeaveGroup {
        channel_id: GROUP_DM,
    });
    assert!(confirm::model(&app, &state).is_none());
    // Cancel closes them all.
    app.chat.confirm = Some(flaxative_core::chat::Confirm::CloseDm { channel_id: DM_ADA });
    assert_actions!(
        confirm::update(&mut State::default(), confirm::Message::Cancel, &app),
        [UserAction::CloseConfirm]
    );
    // A failed relationship request is an alert with "Close" only.
    app.chat.confirm = None;
    app.social.error = Some(flaxative_core::social::RelationshipError {
        title: "Couldn't send".to_owned(),
        message: "Try again.".to_owned(),
    });
    let alert = confirm::model(&app, &state).expect("the error alert");
    assert!(alert.alert);
    assert_eq!(alert.title, "Couldn't send");
    assert_actions!(
        confirm::update(&mut State::default(), confirm::Message::Confirm, &app),
        [UserAction::CloseConfirm]
    );
}

/// The "Pro tip" about Shift shows only where Shift skips the confirm
/// (`social::confirm_rule`): accept, remove, block and unblock, not ignore and cancel (friend
/// rows only), close DM, open a blocked DM or delete attachment (the original passes no
/// `showShiftBypassConfirmationTip` there).
#[test]
fn shift_tip_only_where_allowed() {
    use flaxative_core::chat::{Confirm, RelationshipConfirm};
    let mut app = daily::dailyuse_app();
    let user_id = Snowflake(daily::ADA);
    for (confirm, tip) in [
        (
            Confirm::Relationship {
                action: RelationshipConfirm::Accept,
                user_id,
            },
            true,
        ),
        (
            Confirm::Relationship {
                action: RelationshipConfirm::Ignore,
                user_id,
            },
            false,
        ),
        (
            Confirm::Relationship {
                action: RelationshipConfirm::Cancel,
                user_id,
            },
            false,
        ),
        (
            Confirm::Relationship {
                action: RelationshipConfirm::Remove,
                user_id,
            },
            true,
        ),
        (
            Confirm::Relationship {
                action: RelationshipConfirm::Block,
                user_id,
            },
            true,
        ),
        (
            Confirm::Relationship {
                action: RelationshipConfirm::Unblock,
                user_id,
            },
            true,
        ),
        (Confirm::CloseDm { channel_id: DM_ADA }, false),
        (Confirm::OpenBlockedDm { user_id }, false),
        (
            Confirm::DeleteAttachment {
                channel_id: GENERAL,
                message_id: ADAS,
                attachment_id: Snowflake(7),
            },
            false,
        ),
    ] {
        app.chat.confirm = Some(confirm.clone());
        let shown = confirm::model(&app, &State::default()).expect("a confirm");
        assert_eq!(shown.shift_tip, tip, "{confirm:?}");
    }
}

#[path = "common/mod.rs"]
mod daily;

/// The animated `partyparrot` of Forked.
const PARROT: Snowflake = Snowflake(1_554_247_000_000_000_002);

/// Animated custom emoji among the quick reactions play: in the hover bar while "Animate
/// emoji" is on, or while the pointer is on that emoji (`MessageActionBar.tsx`,
/// `QuickReactionButton`: `useShouldAnimate({kind: 'emoji', isHovering})`); in the context
/// menu's row always (`QuickReactionsRow.tsx`, `renderQuickReactionEmoji`). Their animated
/// URLs join the screen's playing set, so the animation clock runs (#535).
#[test]
fn animated_quick_reactions_play() {
    use flaxative_ui::Local;
    use flaxative_ui::screens::main::{self, media::Hovered, messages};
    use flaxative_ui::widgets::emoji::{self, EmojiRef as WidgetEmoji};

    let mut app = app();
    let parrot = flaxative_core::chat::EmojiRef::Custom {
        id: PARROT,
        name: "partyparrot".to_owned(),
        animated: true,
    };
    app.apply(CoreEvent::User(UserAction::PickEmoji {
        target: PickTarget::Reaction {
            channel_id: GENERAL,
            message_id: ADAS,
        },
        emoji: parrot.clone(),
        keep_open: false,
    }));
    assert!(
        flaxative_core::selectors::quick_reactions(&app, Some(GENERAL), 3).contains(&parrot),
        "a used emoji is a quick reaction"
    );
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        panic!("logged in");
    };
    let widget = WidgetEmoji::Custom {
        id: PARROT,
        name: "partyparrot".to_owned(),
        animated: true,
    };
    let in_bar = emoji::url(&widget, endpoints, hover_bar::ICON_SIZE, true).expect("a URL");
    let in_menu = emoji::url(&widget, endpoints, menu::QUICK_EMOJI, true).expect("a URL");
    let playing = |app: &App, local: &Local, url: &Url| {
        main::media::wanted(&main::model(app), app, local)
            .1
            .contains(url)
    };

    let mut local = Local::default();
    assert!(!playing(&app, &local, &in_bar), "no bar shows");
    // The bar of the hovered row plays it: the setting is on by default.
    local.media.hover(Hovered::Message(ADAS));
    assert!(playing(&app, &local, &in_bar), "the bar plays it");

    // "Animate emoji" off: still, but while the pointer is on it.
    // The account's settings as shown (the one source, Settings plan Task 19).
    app.apply(flaxative_core::CoreEvent::User(
        flaxative_core::UserAction::Settings(flaxative_core::settings::SettingsAction::Write(
            Box::new(fluxer_proto::models::UserSettingsPatch {
                animate_emoji: Some(false),
                ..Default::default()
            }),
        )),
    ));
    assert!(!playing(&app, &local, &in_bar), "the setting is off");
    let hover = |entered| Message::QuickReactionHovered {
        message_id: ADAS,
        emoji: PARROT,
        entered,
    };
    let outcome = messages::actions(&mut local.account.messages, hover(true), &app);
    assert!(outcome.actions.is_empty());
    assert!(playing(&app, &local, &in_bar), "hovered, it plays");
    let _ = messages::actions(&mut local.account.messages, hover(false), &app);
    assert!(!playing(&app, &local, &in_bar), "left, it stops");

    // The context menu's row plays it whatever the setting.
    local.media.unhover(Hovered::Message(ADAS));
    local.account.messages.actions.menu = Some(menu::State {
        channel_id: GENERAL,
        message_id: ADAS,
        position: Point::new(400.0, 200.0),
        submenu: None,
        copy: None,
        invite: None,
    });
    assert!(playing(&app, &local, &in_menu), "the menu's row plays it");
}
