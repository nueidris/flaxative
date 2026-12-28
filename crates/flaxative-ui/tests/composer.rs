//! The rich composer (Text chat plan, Task 25; spec §3.2, §9.1): its model (placeholder,
//! counter, buttons), the key bindings of its text area, and what its messages ask of the
//! store. The store is the devserver `textchat` scenario's READY
//! (`fixtures/gateway/textchat_ready.json`) driven through `App::apply`.
//!
//! Nothing here builds a renderer, so this binary runs on every CI runner; the composer's
//! pictures are the `composer_*` screenshot tests.

use std::time::{Duration, Instant};

use flaxative_core::chat::{AutocompleteAction, ChatSettingChange, FileDialog};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::screens::main::composer::{
    self, ComposerOptions, InputButton, Message as ComposerMessage, State,
};
use flaxative_ui::widgets::composer::{self as text_area, Key, KeyContext, Wrap};
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use iced::keyboard::{self, key};
use iced::widget::text_editor::{self, Binding, KeyPress, Status};
use iced::{Point, Rectangle, Size};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
const WEEKEND: Snowflake = Snowflake(1_554_246_065_299_914_760);
const CHARLIE: u64 = 1_554_240_000_000_000_001;
const ADA: u64 = 1_554_240_000_000_000_002;
const MINE: Snowflake = Snowflake(1_554_260_000_000_000_001);
const ADAS: Snowflake = Snowflake(1_554_260_000_000_000_002);

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn message(id: Snowflake, author: u64, content: &str) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {
            "id": author.to_string(),
            "username": if author == ADA { "ada" } else { "charlie" },
            "discriminator": "0000",
        },
        "type": 0,
        "content": content,
        "timestamp": "2026-11-11T13:50:00Z",
    }))
    .expect("message")
}

/// Logged in with the textchat READY, #general open with one message of the user's and one
/// of ada's.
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
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![
            message(ADAS, ADA, "anyone around?"),
            message(MINE, CHARLIE, "first draft"),
        ],
    }));
    app
}

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

/// Runs `message` through the composer of #general and the store, as the shell does.
fn run(
    state: &mut State,
    app: &mut App,
    message: ComposerMessage,
    now: Instant,
) -> Vec<UserAction> {
    let actions = composer::update(state, message, app, GENERAL, now);
    apply(app, actions.clone());
    state.sync(app, GENERAL);
    actions
}

fn type_text(state: &mut State, app: &mut App, text: &str) -> Vec<UserAction> {
    run(
        state,
        app,
        ComposerMessage::TextArea(text_area::Message::Edit(text_editor::Action::Edit(
            text_editor::Edit::Paste(std::sync::Arc::new(text.to_owned())),
        ))),
        Instant::now(),
    )
}

fn press(key: keyboard::Key, modifiers: keyboard::Modifiers) -> KeyPress {
    KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        modifiers,
        text: None,
        status: Status::Focused { is_hovered: false },
    }
}

fn named(named: key::Named) -> keyboard::Key {
    keyboard::Key::Named(named)
}

fn character(c: &str) -> keyboard::Key {
    keyboard::Key::Character(c.into())
}

fn custom(binding: Option<Binding<text_area::Message>>) -> Option<Key> {
    match binding {
        Some(Binding::Custom(text_area::Message::Key(key))) => Some(key),
        _ => None,
    }
}

/// `UserAction` has no `PartialEq`: compare what it prints.
#[track_caller]
fn assert_actions(actual: &[UserAction], expected: &[UserAction]) {
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

#[test]
fn placeholder_by_channel_kind() {
    let mut app = app();
    let options = ComposerOptions::default();
    assert_eq!(
        composer::model(&app, GENERAL, &options).placeholder,
        "Message #general"
    );
    app.apply(CoreEvent::User(UserAction::SelectGuild(None)));
    assert_eq!(
        composer::model(&app, DM_ADA, &options).placeholder,
        "Message @Ada L."
    );
    assert_eq!(
        composer::model(&app, WEEKEND, &options).placeholder,
        "Message Weekend plans"
    );
    // The thread panel and the forum composer name their own (Text chat 44, 46).
    let thread = ComposerOptions {
        placeholder: Some("Send a message in \"Release checklist\"".to_owned()),
        ..ComposerOptions::default()
    };
    assert_eq!(
        composer::model(&app, GENERAL, &thread).placeholder,
        "Send a message in \"Release checklist\""
    );
}

#[test]
fn ctrl_b_wraps_selection() {
    let ctx = KeyContext::default();
    let ctrl = keyboard::Modifiers::CTRL;
    let shift_ctrl = keyboard::Modifiers::CTRL | keyboard::Modifiers::SHIFT;
    assert_eq!(
        custom(text_area::binding(press(character("b"), ctrl), &ctx)),
        Some(Key::Wrap(Wrap::Bold))
    );
    assert_eq!(
        custom(text_area::binding(press(character("i"), ctrl), &ctx)),
        Some(Key::Wrap(Wrap::Italic))
    );
    // Ctrl+U is the member list's keybind, not underline (#642).
    assert_eq!(
        custom(text_area::binding(press(character("u"), ctrl), &ctx)),
        None
    );
    assert_eq!(
        custom(text_area::binding(press(character("S"), shift_ctrl), &ctx)),
        Some(Key::Wrap(Wrap::Strikethrough))
    );
    // #641: with nothing (or only white space) typed, Ctrl+I is the inbox's keybind; the
    // inline edit box keeps its italic.
    let blank = KeyContext {
        empty: true,
        blank: true,
        ..KeyContext::default()
    };
    assert_eq!(
        custom(text_area::binding(press(character("i"), ctrl), &blank)),
        None
    );
    let blank_edit = KeyContext {
        inline_edit: true,
        ..blank
    };
    assert_eq!(
        custom(text_area::binding(press(character("i"), ctrl), &blank_edit)),
        Some(Key::Wrap(Wrap::Italic))
    );
    // Ctrl+S alone is not a wrap.
    assert_eq!(
        custom(text_area::binding(press(character("s"), ctrl), &ctx)),
        None
    );

    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    type_text(&mut state, &mut app, "say hello");
    // Select "hello": shift+left five times.
    for _ in 0..5 {
        run(
            &mut state,
            &mut app,
            ComposerMessage::TextArea(text_area::Message::Edit(text_editor::Action::Select(
                text_editor::Motion::Left,
            ))),
            Instant::now(),
        );
    }
    let actions = run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(text_area::Message::Key(Key::Wrap(Wrap::Bold))),
        Instant::now(),
    );
    assert_eq!(state.text(), "say **hello**");
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::ComposerEdited { channel_id: GENERAL, text, cursor: 13 }]
                if text == "say **hello**"
        ),
        "{actions:?}"
    );
    assert_eq!(
        flaxative_core::selectors::composer::composer(&app, GENERAL).text,
        "say **hello**"
    );
}

#[test]
fn enter_in_fence_is_newline() {
    assert!(text_area::in_code_fence("```rust\nfn main() {"));
    assert!(!text_area::in_code_fence("```rust\nfn main() {}\n```\n"));
    assert!(!text_area::in_code_fence("a `code` span"));

    let plain = KeyContext::default();
    let fence = KeyContext {
        in_fence: true,
        ..KeyContext::default()
    };
    let none = keyboard::Modifiers::empty();
    let enter = || named(key::Named::Enter);
    assert_eq!(
        custom(text_area::binding(press(enter(), none), &plain)),
        Some(Key::Send)
    );
    assert_eq!(
        text_area::binding(press(enter(), keyboard::Modifiers::SHIFT), &plain),
        Some(Binding::Enter)
    );
    assert_eq!(
        text_area::binding(press(enter(), none), &fence),
        Some(Binding::Enter)
    );
    assert_eq!(
        custom(text_area::binding(
            press(enter(), keyboard::Modifiers::CTRL),
            &fence
        )),
        Some(Key::Send)
    );
}

#[test]
fn up_on_empty_emits_edit_last() {
    let empty = KeyContext {
        empty: true,
        ..KeyContext::default()
    };
    let typed = KeyContext::default();
    let up = || press(named(key::Named::ArrowUp), keyboard::Modifiers::empty());
    assert_eq!(
        custom(text_area::binding(up(), &empty)),
        Some(Key::EditLast)
    );
    assert_eq!(
        text_area::binding(up(), &typed),
        Some(Binding::Move(text_editor::Motion::Up))
    );

    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let actions = run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(text_area::Message::Key(Key::EditLast)),
        Instant::now(),
    );
    assert_actions(&actions, &[UserAction::EditLastMessage(GENERAL)]);
    let editing = composer::model(&app, GENERAL, &ComposerOptions::default()).editing;
    assert_eq!(editing.map(|editing| editing.message_id), Some(MINE));
}

/// Text typed while a message is edited inline (#400 item 2): in the composer's own box it is
/// told to the store as the draft's (`DraftEdited`), so it survives the end of the edit; a key
/// typed while no box is focused goes into the edit box, which takes the keyboard.
#[test]
fn typing_during_an_inline_edit_is_kept() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(text_area::Message::Key(Key::EditLast)),
        Instant::now(),
    );
    assert_eq!(state.editing(), Some(MINE));

    // Typed into the composer's box: the draft's text, not the edit's.
    let actions = type_text(&mut state, &mut app, "later");
    assert!(
        matches!(actions.as_slice(), [UserAction::DraftEdited { channel_id, text, .. }]
            if *channel_id == GENERAL && text == "later"),
        "{actions:?}"
    );
    let draft = &app.chat.composer.by_channel[&GENERAL];
    assert_eq!(draft.text, "later");
    assert_eq!(
        draft.edit.as_ref().map(|edit| edit.text.as_str()),
        Some("first draft")
    );

    // A key typed while no box is focused goes into the edit box.
    assert_eq!(
        state.typing_editor(text_area::EDITOR_ID),
        text_area::EDIT_EDITOR_ID
    );
    let actions = state.type_text("!", GENERAL);
    apply(&mut app, actions);
    state.sync(&app, GENERAL);
    assert_eq!(state.edit_text().as_deref(), Some("first draft!"));
    assert_eq!(state.text(), "later");

    // The edit ends: the draft typed meanwhile is still the composer's, in the store too.
    app.apply(CoreEvent::User(UserAction::CancelEdit(GENERAL)));
    state.sync(&app, GENERAL);
    assert_eq!(state.editing(), None);
    assert_eq!(state.text(), "later");
    assert_eq!(app.chat.composer.by_channel[&GENERAL].text, "later");
    assert_eq!(
        state.typing_editor(text_area::EDITOR_ID),
        text_area::EDITOR_ID
    );
}

#[test]
fn escape_ladder() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let escape = || ComposerMessage::TextArea(text_area::Message::Key(Key::Escape));
    let now = Instant::now();

    // The plus menu closes first, and the store hears nothing of it.
    run(
        &mut state,
        &mut app,
        ComposerMessage::Plus(Rectangle::new(Point::ORIGIN, Size::new(32.0, 32.0))),
        now,
    );
    assert!(state.plus_menu_open());
    assert!(run(&mut state, &mut app, escape(), now + Duration::from_secs(1)).is_empty());
    assert!(!state.plus_menu_open());

    // Then the autocomplete popup.
    type_text(&mut state, &mut app, "@");
    let options = ComposerOptions::default();
    assert!(
        composer::model(&app, GENERAL, &options)
            .autocomplete
            .is_some()
    );
    assert_actions(
        &run(&mut state, &mut app, escape(), now),
        &[UserAction::ComposerAutocomplete(
            AutocompleteAction::Dismiss,
        )],
    );
    assert!(
        composer::model(&app, GENERAL, &options)
            .autocomplete
            .is_none()
    );

    // Then the store's ladder: the reply goes.
    app.apply(CoreEvent::User(UserAction::StartReply {
        channel_id: GENERAL,
        message_id: ADAS,
        mention: true,
    }));
    assert!(composer::model(&app, GENERAL, &options).reply.is_some());
    assert_actions(
        &run(&mut state, &mut app, escape(), now),
        &[UserAction::ComposerEscape(GENERAL)],
    );
    assert!(composer::model(&app, GENERAL, &options).reply.is_none());

    // Escape in the inline edit box cancels the edit.
    app.apply(CoreEvent::User(UserAction::StartEdit {
        channel_id: GENERAL,
        message_id: MINE,
    }));
    state.sync(&app, GENERAL);
    assert_actions(
        &run(
            &mut state,
            &mut app,
            ComposerMessage::EditArea(text_area::Message::Key(Key::Escape)),
            now,
        ),
        &[UserAction::CancelEdit(GENERAL)],
    );
    assert!(composer::model(&app, GENERAL, &options).editing.is_none());
}

#[test]
fn popup_keyboard_navigation() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    type_text(&mut state, &mut app, "@");
    let options = ComposerOptions::default();
    let popup = composer::model(&app, GENERAL, &options)
        .autocomplete
        .expect("the members popup");
    assert_eq!(popup.selected, 0);
    let ctx = composer::key_context(&state, &composer::model(&app, GENERAL, &options));
    assert!(ctx.popup_open);

    let none = keyboard::Modifiers::empty();
    let key = |named_key| custom(text_area::binding(press(named(named_key), none), &ctx));
    assert_eq!(key(key::Named::ArrowDown), Some(Key::PopupDown));
    assert_eq!(key(key::Named::ArrowUp), Some(Key::PopupUp));
    assert_eq!(key(key::Named::Enter), Some(Key::PopupSelect));
    assert_eq!(key(key::Named::Tab), Some(Key::PopupSelect));

    let now = Instant::now();
    let down = run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(text_area::Message::Key(Key::PopupDown)),
        now,
    );
    assert_actions(
        &down,
        &[UserAction::ComposerAutocomplete(AutocompleteAction::Down)],
    );
    let popup = composer::model(&app, GENERAL, &options)
        .autocomplete
        .expect("still open");
    assert_eq!(popup.selected, 1);

    let pick = run(
        &mut state,
        &mut app,
        ComposerMessage::TextArea(text_area::Message::Key(Key::PopupSelect)),
        now,
    );
    assert_actions(
        &pick,
        &[UserAction::ComposerAutocomplete(
            AutocompleteAction::Select(1),
        )],
    );
    // The pick replaced "@" in the store's draft, and the text box follows it.
    let text = flaxative_core::selectors::composer::composer(&app, GENERAL).text;
    assert!(text.starts_with('@') && text.len() > 2, "{text:?}");
    assert_eq!(state.text(), text);
    assert!(
        composer::model(&app, GENERAL, &options)
            .autocomplete
            .is_none()
    );
}

#[test]
fn counter_shown_over_80_percent() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let options = ComposerOptions::default();

    type_text(&mut state, &mut app, &"a".repeat(1600));
    assert!(composer::model(&app, GENERAL, &options).counter.is_none());

    type_text(&mut state, &mut app, "a");
    let counter = composer::model(&app, GENERAL, &options)
        .counter
        .expect("above 80 % of 2000");
    assert_eq!(counter.text, "399");
    assert_eq!(counter.tooltip, "399 characters left");
    assert!(!counter.danger);

    type_text(&mut state, &mut app, &"a".repeat(360));
    let counter = composer::model(&app, GENERAL, &options)
        .counter
        .expect("still shown");
    assert_eq!(counter.text, "39");
    assert!(counter.danger, "under 50 left");

    type_text(&mut state, &mut app, &"a".repeat(41));
    let counter = composer::model(&app, GENERAL, &options)
        .counter
        .expect("over the limit");
    assert_eq!(counter.text, "-2");
    assert_eq!(counter.tooltip, "Message is too long");
    assert!(counter.danger);
}

#[test]
fn send_button_during_slowmode_only_allows_a_plain_correction() {
    let mut app = app();
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .owner_id = Snowflake(ADA);
    app.chat.composer.slowmode.insert(GENERAL, 10);
    app.apply(CoreEvent::User(UserAction::SetChatSetting(
        ChatSettingChange::ShowSendButton(true),
    )));
    for (text, enabled) in [
        ("ordinary", false),
        ("s/a", false),
        ("  s/a/b\r\n", true),
        ("s/missing/value/g", true),
    ] {
        app.apply(CoreEvent::User(UserAction::ComposerEdited {
            channel_id: GENERAL,
            text: text.to_owned(),
            cursor: text.len(),
        }));
        let view = composer::model(&app, GENERAL, &ComposerOptions::default());
        assert!(view.buttons.contains(&InputButton::Send));
        assert!(
            view.slowmode
                .as_ref()
                .is_some_and(|slowmode| slowmode.active)
        );
        assert_eq!(view.send_enabled(&app), enabled, "{text:?}");
    }
}

#[test]
fn buttons_follow_settings() {
    let mut app = app();
    let options = ComposerOptions::default();
    assert_eq!(
        composer::model(&app, GENERAL, &options).buttons,
        vec![
            InputButton::Gifs,
            InputButton::Media,
            InputButton::Stickers,
            InputButton::Emojis
        ]
    );
    for change in [
        ChatSettingChange::ShowGifButton(false),
        ChatSettingChange::ShowSendButton(true),
    ] {
        app.apply(CoreEvent::User(UserAction::SetChatSetting(change)));
    }
    assert_eq!(
        composer::model(&app, GENERAL, &options).buttons,
        vec![
            InputButton::Media,
            InputButton::Stickers,
            InputButton::Emojis,
            InputButton::Send
        ]
    );
    assert_eq!(InputButton::Gifs.label(), "GIFs");
    assert_eq!(InputButton::Send.label(), "Send message");

    // The plus menu's "Customize" submenu toggles them.
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let actions = composer::update(
        &mut state,
        ComposerMessage::ToggleButton(InputButton::Gifs),
        &app,
        GENERAL,
        Instant::now(),
    );
    assert_actions(
        &actions,
        &[UserAction::SetChatSetting(
            ChatSettingChange::ShowGifButton(true),
        )],
    );
}

#[test]
fn plus_double_press_opens_dialog() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let plus = || {
        ComposerMessage::Plus(Rectangle::new(
            Point::new(16.0, 600.0),
            Size::new(32.0, 32.0),
        ))
    };
    let start = Instant::now();

    assert!(run(&mut state, &mut app, plus(), start).is_empty());
    assert!(state.plus_menu_open());
    let twice = run(
        &mut state,
        &mut app,
        plus(),
        start + Duration::from_millis(400),
    );
    assert_actions(
        &twice,
        &[UserAction::OpenFileDialog(FileDialog::Attach {
            channel_id: GENERAL,
        })],
    );
    assert!(!state.plus_menu_open());

    // A press long after the last one opens the menu again.
    assert!(
        run(
            &mut state,
            &mut app,
            plus(),
            start + Duration::from_millis(1500)
        )
        .is_empty()
    );
    assert!(state.plus_menu_open());
    // A third press after 500 ms closes it without the dialog.
    assert!(
        run(
            &mut state,
            &mut app,
            plus(),
            start + Duration::from_millis(2100)
        )
        .is_empty()
    );
    assert!(!state.plus_menu_open());

    // The menu's "Upload file" opens the dialog too.
    run(&mut state, &mut app, plus(), start + Duration::from_secs(5));
    assert_actions(
        &run(
            &mut state,
            &mut app,
            ComposerMessage::PlusItem(composer::PlusItem::UploadFile),
            start + Duration::from_secs(6),
        ),
        &[UserAction::OpenFileDialog(FileDialog::Attach {
            channel_id: GENERAL,
        })],
    );
}

#[test]
fn edit_box_save_and_cancel() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let now = Instant::now();

    app.apply(CoreEvent::User(UserAction::StartEdit {
        channel_id: GENERAL,
        message_id: MINE,
    }));
    state.sync(&app, GENERAL);
    assert_eq!(state.edit_text(), Some("first draft".to_owned()));
    assert_eq!(
        text_area::EDIT_HINT,
        ["Escape to ", "cancel", " • ", "Enter to ", "save"]
    );

    // Typing in the box edits the store's copy of the edit, not the draft.
    let typed = run(
        &mut state,
        &mut app,
        ComposerMessage::EditArea(text_area::Message::Edit(text_editor::Action::Edit(
            text_editor::Edit::Paste(std::sync::Arc::new("!".to_owned())),
        ))),
        now,
    );
    assert!(
        matches!(
            typed.as_slice(),
            [UserAction::ComposerEdited {
                channel_id: GENERAL,
                ..
            }]
        ),
        "{typed:?}"
    );
    let options = ComposerOptions::default();
    let editing = composer::model(&app, GENERAL, &options)
        .editing
        .expect("editing");
    assert_eq!(editing.text, "first draft!");
    assert_eq!(
        flaxative_core::selectors::composer::composer(&app, GENERAL).text,
        ""
    );

    // Enter saves.
    let saved = composer::update(
        &mut state,
        ComposerMessage::EditArea(text_area::Message::Key(Key::Send)),
        &app,
        GENERAL,
        now,
    );
    assert_actions(&saved, &[UserAction::SaveEdit(GENERAL)]);

    // Escape (or the "cancel" link, which sends the same key) cancels.
    let cancelled = composer::update(
        &mut state,
        ComposerMessage::EditArea(text_area::Message::Key(Key::Escape)),
        &app,
        GENERAL,
        now,
    );
    assert_actions(&cancelled, &[UserAction::CancelEdit(GENERAL)]);
}

#[test]
fn printable_key_while_unfocused_types_into_the_composer() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let actions = state.type_text("h", GENERAL);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::ComposerEdited { channel_id: GENERAL, text, cursor: 1 }] if text == "h"
        ),
        "{actions:?}"
    );
    apply(&mut app, actions);
    state.sync(&app, GENERAL);
    assert_eq!(state.text(), "h");

    // While a message is edited inline, the key goes into the edit box, whose text the
    // store hears (#400); the composer's draft stays as it was.
    app.apply(CoreEvent::User(UserAction::StartEdit {
        channel_id: GENERAL,
        message_id: MINE,
    }));
    state.sync(&app, GENERAL);
    let actions = state.type_text("i", GENERAL);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::ComposerEdited { channel_id: GENERAL, text, .. }] if text == "first drafti"
        ),
        "{actions:?}"
    );
    assert_eq!(state.edit_text(), Some("first drafti".to_owned()));
    assert_eq!(state.text(), "h");
}

/// Runs the key `press` (focused) through the text area of `edit` (the inline edit box) or
/// the composer, as the editor widget does with the binding it gets back.
fn key_press(
    state: &mut State,
    app: &mut App,
    edit: bool,
    key: keyboard::Key,
    modifiers: keyboard::Modifiers,
) {
    fn messages(binding: Binding<text_area::Message>, out: &mut Vec<text_area::Message>) {
        let action = match binding {
            Binding::Custom(message) => return out.push(message),
            Binding::Sequence(bindings) => {
                for binding in bindings {
                    messages(binding, out);
                }
                return;
            }
            Binding::Move(motion) => text_editor::Action::Move(motion),
            Binding::Select(motion) => text_editor::Action::Select(motion),
            Binding::Backspace => text_editor::Action::Edit(text_editor::Edit::Backspace),
            Binding::Delete => text_editor::Action::Edit(text_editor::Edit::Delete),
            Binding::Insert(c) => text_editor::Action::Edit(text_editor::Edit::Insert(c)),
            Binding::Enter => text_editor::Action::Edit(text_editor::Edit::Enter),
            other => panic!("not simulated: {other:?}"),
        };
        out.push(text_area::Message::Edit(action));
    }
    let ctx = if edit {
        KeyContext {
            inline_edit: true,
            ..KeyContext::default()
        }
    } else {
        KeyContext::default()
    };
    let mut out = Vec::new();
    if let Some(binding) = text_area::binding(press(key, modifiers), &ctx) {
        messages(binding, &mut out);
    }
    for message in out {
        let message = if edit {
            ComposerMessage::EditArea(message)
        } else {
            ComposerMessage::TextArea(message)
        };
        run(state, app, message, Instant::now());
    }
}

/// The clipboard keys of PC keyboards (`third_party/iced_widget`, `PATCHES.md` a): in the
/// composer Shift+Insert is its Ctrl+V (an image, else the text), in the inline edit box the
/// editor's paste; Ctrl+Insert copies; Shift+Delete copies the selection and deletes (a cut,
/// or Delete without a selection). Ctrl+V, Insert and Delete are unchanged. On every runner;
/// `tests/pc_clipboard_keys.rs` runs them through the widgets with a clipboard.
#[test]
fn pc_clipboard_keys() {
    let shift = keyboard::Modifiers::SHIFT;
    let ctrl = keyboard::Modifiers::CTRL;
    let none = keyboard::Modifiers::empty();
    let insert = || named(key::Named::Insert);
    let delete = || named(key::Named::Delete);
    let composer = KeyContext::default();
    let inline = KeyContext {
        inline_edit: true,
        ..KeyContext::default()
    };
    let popup = KeyContext {
        popup_open: true,
        ..KeyContext::default()
    };
    for ctx in [composer, popup] {
        assert_eq!(
            custom(text_area::binding(press(insert(), shift), &ctx)),
            Some(Key::Paste)
        );
        assert_eq!(
            custom(text_area::binding(press(character("v"), ctrl), &ctx)),
            Some(Key::Paste)
        );
    }
    assert_eq!(
        text_area::binding(press(insert(), shift), &inline),
        Some(Binding::Paste)
    );
    assert_eq!(
        text_area::binding(press(character("v"), ctrl), &inline),
        Some(Binding::Paste)
    );
    for ctx in [composer, inline] {
        assert_eq!(
            text_area::binding(press(insert(), ctrl), &ctx),
            Some(Binding::Copy)
        );
        assert_eq!(
            text_area::binding(press(delete(), shift), &ctx),
            Some(Binding::Sequence(vec![Binding::Copy, Binding::Delete]))
        );
        assert_eq!(text_area::binding(press(insert(), none), &ctx), None);
        assert_eq!(
            text_area::binding(press(delete(), none), &ctx),
            Some(Binding::Delete)
        );
        // Ctrl+Shift+Insert and Alt+Shift+Insert are no paste.
        for modifiers in [shift | ctrl, shift | keyboard::Modifiers::ALT] {
            assert_eq!(
                text_area::binding(press(insert(), modifiers), &ctx),
                None,
                "{modifiers:?}"
            );
        }
        // Ctrl+Delete stays the word deletion (#617).
        assert_eq!(
            custom(text_area::binding(press(delete(), ctrl), &ctx)),
            Some(Key::DeleteWordForward)
        );
    }
    // Unfocused, the composer takes none of them.
    let unfocused = KeyPress {
        status: Status::Active,
        ..press(insert(), shift)
    };
    assert_eq!(text_area::binding(unfocused, &composer), None);
}

/// #617: Ctrl+Backspace and Ctrl+Delete delete a word (the selection, when there is one),
/// up to where Ctrl+Left and Ctrl+Right move, and Ctrl+Shift+Left/Right select by words, as
/// in the original's `<textarea>` on Windows and Linux; in the composer and the inline edit
/// box alike.
#[test]
fn ctrl_backspace_and_delete_by_words() {
    let ctrl = keyboard::Modifiers::CTRL;
    let shift_ctrl = keyboard::Modifiers::CTRL | keyboard::Modifiers::SHIFT;
    let none = keyboard::Modifiers::empty();
    let ctx = KeyContext::default();
    assert_eq!(
        custom(text_area::binding(
            press(named(key::Named::Backspace), ctrl),
            &ctx
        )),
        Some(Key::DeleteWordBackward)
    );
    assert_eq!(
        custom(text_area::binding(
            press(named(key::Named::Delete), ctrl),
            &ctx
        )),
        Some(Key::DeleteWordForward)
    );
    // Plain Backspace and Delete stay the editor's, one character.
    assert_eq!(
        text_area::binding(press(named(key::Named::Backspace), none), &ctx),
        Some(Binding::Backspace)
    );
    assert_eq!(
        text_area::binding(press(named(key::Named::Delete), none), &ctx),
        Some(Binding::Delete)
    );
    for (arrow, motion) in [
        (key::Named::ArrowLeft, text_editor::Motion::WordLeft),
        (key::Named::ArrowRight, text_editor::Motion::WordRight),
    ] {
        assert_eq!(
            text_area::binding(press(named(arrow), ctrl), &ctx),
            Some(Binding::Move(motion))
        );
        assert_eq!(
            text_area::binding(press(named(arrow), shift_ctrl), &ctx),
            Some(Binding::Select(motion))
        );
    }

    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let cursor = |app: &App| app.chat.composer.by_channel[&GENERAL].cursor;
    let key = |state: &mut State, app: &mut App, named_key, modifiers| {
        key_press(state, app, false, named(named_key), modifiers);
    };
    type_text(&mut state, &mut app, "say hello, world");
    key(&mut state, &mut app, key::Named::Backspace, ctrl);
    assert_eq!(state.text(), "say hello, ");
    // Over the punctuation and the space to the start of the word before them.
    key(&mut state, &mut app, key::Named::Backspace, ctrl);
    assert_eq!(state.text(), "say ");
    assert_eq!(app.chat.composer.by_channel[&GENERAL].text, "say ");

    // Ctrl+Left/Right move by words.
    type_text(&mut state, &mut app, "one two three");
    key(&mut state, &mut app, key::Named::ArrowLeft, ctrl);
    assert_eq!(cursor(&app), "say one two ".len());
    key(&mut state, &mut app, key::Named::ArrowLeft, ctrl);
    assert_eq!(cursor(&app), "say one ".len());
    key(&mut state, &mut app, key::Named::ArrowRight, ctrl);
    assert_eq!(cursor(&app), "say one two".len());
    // Ctrl+Delete: to the end of the next word.
    key(&mut state, &mut app, key::Named::Delete, ctrl);
    assert_eq!(state.text(), "say one two");
    assert_eq!(cursor(&app), "say one two".len());
    // Ctrl+Backspace in the middle of a word: its start.
    key(&mut state, &mut app, key::Named::ArrowLeft, none);
    key(&mut state, &mut app, key::Named::Backspace, ctrl);
    assert_eq!(state.text(), "say one o");
    assert_eq!(cursor(&app), "say one ".len());

    // A selection is deleted alone: Ctrl+Shift+Left twice selects "one o", Ctrl+Backspace
    // takes just that.
    key(&mut state, &mut app, key::Named::End, none);
    key(&mut state, &mut app, key::Named::ArrowLeft, shift_ctrl);
    key(&mut state, &mut app, key::Named::ArrowLeft, shift_ctrl);
    key(&mut state, &mut app, key::Named::Backspace, ctrl);
    assert_eq!(state.text(), "say ");
    // ... and with Ctrl+Delete.
    type_text(&mut state, &mut app, "alpha beta");
    key(&mut state, &mut app, key::Named::ArrowLeft, shift_ctrl);
    key(&mut state, &mut app, key::Named::Delete, ctrl);
    assert_eq!(state.text(), "say alpha ");

    // At the start of a line, Ctrl+Backspace joins it to the line above, as Ctrl+Left
    // moves there.
    type_text(&mut state, &mut app, "\nnext");
    key(&mut state, &mut app, key::Named::Backspace, ctrl);
    assert_eq!(state.text(), "say alpha \n");
    key(&mut state, &mut app, key::Named::Backspace, ctrl);
    assert_eq!(state.text(), "say alpha ");
    // At the very start and end nothing goes.
    key(&mut state, &mut app, key::Named::Delete, ctrl);
    assert_eq!(state.text(), "say alpha ");
    key(&mut state, &mut app, key::Named::Home, ctrl);
    key(&mut state, &mut app, key::Named::Backspace, ctrl);
    assert_eq!(state.text(), "say alpha ");

    // The inline edit box: the same keys.
    app.apply(CoreEvent::User(UserAction::StartEdit {
        channel_id: GENERAL,
        message_id: MINE,
    }));
    state.sync(&app, GENERAL);
    assert_eq!(state.edit_text().as_deref(), Some("first draft"));
    key_press(
        &mut state,
        &mut app,
        true,
        named(key::Named::Backspace),
        ctrl,
    );
    assert_eq!(state.edit_text().as_deref(), Some("first "));
    assert_eq!(
        flaxative_core::selectors::composer::composer(&app, GENERAL)
            .editing
            .map(|editing| editing.text),
        Some("first ".to_owned())
    );
}
