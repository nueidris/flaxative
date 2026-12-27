//! The keybind table (Daily use 35, spec §3.7): which chord does what, where it works, and
//! the window's own keys (Escape, Tab, the page keys). The widgets run through iced's widget
//! protocol with the software renderer: no window, no GPU.

use flaxative_core::{CoreEvent, Dir, NavAction, SwitcherAction, UserAction, has_unread_messages};
use flaxative_ui::keybinds::{
    self, ALLOW, Chord, Command, Context, Focus, Key, Route, Tab, Zoom, chord, escape_last,
    focused, lookup, resolve, route, scroll_page, table,
};
use flaxative_ui::screens::main;
use flaxative_ui::widgets::composer::{self, EDITOR_ID, KeyContext};
use flaxative_ui::{Local, UiMessage, WindowEvent, app::window_event};
use iced::advanced::widget::Operation;
use iced::advanced::widget::operation::{Outcome, Scrollable};
use iced::keyboard::{self, Modifiers, key};
use iced::widget::text_editor;
use iced::{Event, Rectangle, Vector, event, window};

mod common;
use common::{ADA, GENERAL, GUILD, app_with_history, message, user};

mod headless;
use headless::Harness;

fn ctrl() -> Modifiers {
    Modifiers::CTRL
}

/// A press of `key` (with its physical key `code`) holding `modifiers`.
fn press(key: keyboard::Key, code: key::Code, modifiers: Modifiers) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: key.clone(),
        key,
        physical_key: key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    })
}

fn letter(c: &str, code: key::Code, modifiers: Modifiers) -> Event {
    press(keyboard::Key::Character(c.into()), code, modifiers)
}

fn named(named: key::Named, code: key::Code, modifiers: Modifiers) -> Event {
    press(keyboard::Key::Named(named), code, modifiers)
}

fn window(event: Event, status: event::Status) -> Option<WindowEvent> {
    match window_event(event, status, window::Id::unique()) {
        Some(UiMessage::Window(event)) => Some(event),
        _ => None,
    }
}

/// On the main screen, nothing over it, nothing typed, no widget took the key.
fn main_screen() -> Context {
    Context {
        main: true,
        composer_empty: true,
        ..Context::default()
    }
}

fn ch(c: char) -> Chord {
    Chord::new(Key::Char(c))
}

/// Every row of the spec's table marked built, with the original's label
/// (`InputKeybind.ts:268-920`).
#[test]
fn chord_table_matches_spec() {
    let up = Chord::new(Key::Up);
    let down = Chord::new(Key::Down);
    let nav = Command::Navigate;
    let expected: Vec<(Chord, Command, &str)> = vec![
        (
            ch('k').ctrl(),
            Command::Switcher(SwitcherAction::Toggle),
            "Toggle quick switcher",
        ),
        (
            up.ctrl().alt(),
            nav(NavAction::Guild(Dir::Previous)),
            "Switch between communities",
        ),
        (
            down.ctrl().alt(),
            nav(NavAction::Guild(Dir::Next)),
            "Switch between communities",
        ),
        (
            up.alt(),
            nav(NavAction::Channel(Dir::Previous)),
            "Switch between channels",
        ),
        (
            down.alt(),
            nav(NavAction::Channel(Dir::Next)),
            "Switch between channels",
        ),
        (
            up.alt().shift(),
            nav(NavAction::Unread(Dir::Previous)),
            "Jump between unread channels",
        ),
        (
            down.alt().shift(),
            nav(NavAction::Unread(Dir::Next)),
            "Jump between unread channels",
        ),
        (
            up.ctrl().alt().shift(),
            nav(NavAction::Mention(Dir::Previous)),
            "Jump between unread channels with mentions",
        ),
        (
            down.ctrl().alt().shift(),
            nav(NavAction::Mention(Dir::Next)),
            "Jump between unread channels with mentions",
        ),
        (
            Chord::new(Key::Left).alt(),
            nav(NavAction::History(Dir::Previous)),
            "Move back through viewed channel history",
        ),
        (
            Chord::new(Key::Right).alt(),
            nav(NavAction::History(Dir::Next)),
            "Move forward through viewed channel history",
        ),
        (
            Chord::new(Key::Right).ctrl().alt(),
            nav(NavAction::ToggleGuildDms),
            "Toggle between last community and DMs",
        ),
        (
            Chord::new(Key::Tab).ctrl(),
            nav(NavAction::Guild(Dir::Next)),
            "Switch to next community or DMs",
        ),
        (
            Chord::new(Key::Tab).ctrl().shift(),
            nav(NavAction::Guild(Dir::Previous)),
            "Switch to previous community or DMs",
        ),
        (
            ch('1').ctrl(),
            nav(NavAction::GuildSlot(1)),
            "Go to direct messages",
        ),
        (
            ch('2').ctrl(),
            nav(NavAction::GuildSlot(2)),
            "Go to first community",
        ),
        (
            ch('9').ctrl(),
            nav(NavAction::GuildSlot(9)),
            "Go to eighth community",
        ),
        (
            ch('n').ctrl().shift(),
            nav(NavAction::AddGuild),
            "Create or join a community",
        ),
        (
            Chord::new(Key::Escape),
            nav(NavAction::MarkChannelRead),
            "Mark channel as read",
        ),
        (
            Chord::new(Key::Escape).shift(),
            nav(NavAction::MarkGuildRead),
            "Mark community as read",
        ),
        (
            ch('p').ctrl(),
            Command::TogglePins,
            "Toggle pinned messages",
        ),
        (ch('i').ctrl(), Command::ToggleInbox, "Toggle the inbox"),
        (
            ch('u').ctrl(),
            Command::ToggleMembers,
            "Toggle the member list or voice chat",
        ),
        (
            ch('t').ctrl().shift(),
            nav(NavAction::StartGroupDm),
            "Start a group DM",
        ),
        (
            ch('l').ctrl().shift(),
            nav(NavAction::CopyChannelLink),
            "Copy channel link",
        ),
        (
            ch(',').ctrl(),
            Command::ToggleSettings,
            "Open your settings",
        ),
        (ch('f').ctrl(), Command::FocusSearch, "Search messages"),
        (
            ch('v').ctrl().alt().shift(),
            nav(NavAction::CurrentCall),
            "Jump to the current call",
        ),
        (
            ch('e').ctrl().shift(),
            nav(NavAction::MarkTopInboxRead),
            "Mark top inbox channel as read",
        ),
        (
            Chord::new(Key::PageUp),
            Command::ScrollPage(Dir::Previous),
            "Scroll chat up",
        ),
        (
            Chord::new(Key::PageDown),
            Command::ScrollPage(Dir::Next),
            "Scroll chat down",
        ),
        (
            Chord::new(Key::PageUp).shift(),
            nav(NavAction::JumpOldestUnread),
            "Jump to the oldest unread message",
        ),
        (
            Chord::new(Key::Tab),
            Command::FocusComposer,
            "Focus the text area",
        ),
        (ch('u').ctrl().shift(), Command::Upload, "Upload a file"),
        // Voice messages (sub-project 15): `chat_send_voice_message`.
        (
            ch('v').ctrl().alt(),
            Command::SendVoiceMessage,
            "Send voice message",
        ),
        (ch('m').ctrl(), Command::SavedMedia, "Toggle saved media"),
        // Desktop shell 36: both open Settings → Keybinds.
        (
            ch('/').ctrl(),
            Command::OpenKeybinds,
            "Show keyboard shortcuts list",
        ),
        (ch('h').ctrl().shift(), Command::OpenKeybinds, "Open help"),
        // Settings 11: the zoom keys (`InputKeybind.ts:840-860`).
        (ch('=').ctrl(), Command::Zoom(Zoom::In), "Zoom in"),
        (ch('+').ctrl().shift(), Command::Zoom(Zoom::In), "Zoom in"),
        (ch('+').ctrl(), Command::Zoom(Zoom::In), "Zoom in"),
        (ch('-').ctrl(), Command::Zoom(Zoom::Out), "Zoom out"),
        (ch('0').ctrl(), Command::Zoom(Zoom::Reset), "Reset zoom"),
    ];
    for (chord, command, label) in &expected {
        let keybind = lookup(*chord).unwrap_or_else(|| panic!("{chord:?} is in the table"));
        assert_eq!(&keybind.command, command, "{chord:?}");
        assert_eq!(keybind.label, *label, "{chord:?}");
    }
    // Ctrl+3 … Ctrl+8 are the slots between; nothing else is in the table.
    assert_eq!(table().len(), expected.len() + 6);
    for slot in 3u8..=8 {
        assert_eq!(
            lookup(ch(char::from(b'0' + slot)).ctrl()).map(|keybind| keybind.command),
            Some(nav(NavAction::GuildSlot(slot)))
        );
    }
    // Every chord is in the table once.
    let chords: std::collections::HashSet<Chord> =
        table().iter().map(|keybind| keybind.chord).collect();
    assert_eq!(chords.len(), table().len());
    // Not built here (spec §17 Q13): message keyboard mode, the voice keys, Shift+F10.
    for chord in [
        ch('m').ctrl().shift(),
        ch('d').ctrl().shift(),
        ch('b').ctrl().shift(),
        ch('v').ctrl().shift(),
    ] {
        assert_eq!(lookup(chord), None, "{chord:?}");
    }
}

/// Ctrl+K toggles the switcher, whether or not a text input has the keyboard (the composer
/// does not type it).
#[test]
fn ctrl_k_toggles() {
    for status in [event::Status::Ignored, event::Status::Captured] {
        let event = window(letter("k", key::Code::KeyK, ctrl()), status);
        assert_eq!(
            event,
            Some(WindowEvent::Chord {
                chord: ch('k').ctrl(),
                captured: status == event::Status::Captured,
                code: Some(key::Code::KeyK),
                text: None,
            })
        );
    }
    for focus in [Focus::Nothing, Focus::Composer, Focus::Input] {
        let context = Context {
            focus,
            ..main_screen()
        };
        assert_eq!(
            resolve(ch('k').ctrl(), &context),
            Some(Command::Switcher(SwitcherAction::Toggle)),
            "{focus:?}"
        );
        let open = Context {
            switcher_open: true,
            ..context
        };
        assert_eq!(
            resolve(ch('k').ctrl(), &open),
            Some(Command::Switcher(SwitcherAction::Toggle))
        );
    }

    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::Switcher(SwitcherAction::Toggle));
    assert!(app.switcher.open);
    user(&mut app, UserAction::Switcher(SwitcherAction::Toggle));
    assert!(!app.switcher.open);
}

/// Escape keeps the shell's ladder: a free Escape is the window's ladder; Shift+Escape is a
/// chord that, where the original allows it (nothing focused, or the composer: `allow`;
/// not from another input), runs the same ladder and marks the guild read last. With
/// nothing else open the last rung marks the channel read (the store only does when it is
/// unread), after the soundboard.
#[test]
fn escape_ladder_then_mark_read() {
    assert_eq!(
        window(
            named(key::Named::Escape, key::Code::Escape, Modifiers::empty()),
            event::Status::Ignored
        ),
        Some(WindowEvent::Escape)
    );
    for status in [event::Status::Ignored, event::Status::Captured] {
        let shift_escape = window(
            named(key::Named::Escape, key::Code::Escape, Modifiers::SHIFT),
            status,
        );
        assert!(
            matches!(shift_escape, Some(WindowEvent::Chord { chord, .. }) if chord == Chord::new(Key::Escape).shift()),
            "{shift_escape:?}"
        );
    }
    let guild = Command::Navigate(NavAction::MarkGuildRead);
    let shift_escape = Chord::new(Key::Escape).shift();
    assert_eq!(resolve(shift_escape, &main_screen()), Some(guild.clone()));
    let composer = Context {
        focus: Focus::Composer,
        captured: true,
        composer_empty: false,
        ..main_screen()
    };
    assert_eq!(resolve(shift_escape, &composer), Some(guild));
    let search = Context {
        focus: Focus::Input,
        ..main_screen()
    };
    assert_eq!(resolve(shift_escape, &search), None);
    assert_eq!(
        lookup(shift_escape).map(|keybind| keybind.typing),
        Some(ALLOW)
    );
    // Over a modal, nothing.
    let modal = Context {
        modal: Some(main::Modal::Report),
        ..main_screen()
    };
    assert_eq!(resolve(shift_escape, &modal), None);
    // A text input that took Escape keeps it, unless the switcher is open.
    assert_eq!(resolve(Chord::new(Key::Escape), &composer), None);
    assert_eq!(
        resolve(
            Chord::new(Key::Escape),
            &Context {
                switcher_open: true,
                ..composer
            }
        ),
        Some(Command::Switcher(SwitcherAction::Close))
    );

    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    assert!(has_unread_messages(&app, GENERAL));
    let mut local = Local::default();
    // The soundboard closes first.
    local.soundboard.open = true;
    let _ = escape_last(&mut local, &app, true);
    assert!(!local.soundboard.open);
    assert!(matches!(
        escape_last(&mut local, &app, true).as_slice(),
        [UserAction::Navigate(NavAction::MarkGuildRead)]
    ));
    let actions = escape_last(&mut local, &app, false);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::Navigate(NavAction::MarkChannelRead)]
        ),
        "{actions:?}"
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    assert!(!has_unread_messages(&app, GENERAL));
}

/// A chord follows the input that has the focus: the composer lets Ctrl+U (the member
/// list, `allow`) through as the original (#642), and Ctrl+I (the inbox) and the page keys
/// only when empty (#641); another input (the search bar) takes no page keys
/// whatever the composer holds, and lets Ctrl+U through as the original; Alt+←/→ (`ignoreWhileTyping`, `allow`) work from the
/// composer only. With no input focused, a key another widget took is that widget's. Over a
/// modal nothing works; in the settings only Ctrl+,.
#[test]
fn chords_ignored_while_text_input_owns_key() {
    let free = main_screen();
    let composer = |empty: bool| Context {
        focus: Focus::Composer,
        captured: true,
        composer_empty: empty,
        ..main_screen()
    };
    let search = Context {
        focus: Focus::Input,
        composer_empty: true,
        ..main_screen()
    };
    assert_eq!(resolve(ch('u').ctrl(), &free), Some(Command::ToggleMembers));
    // #642: from the composer, empty or not, Ctrl+U toggles the member list.
    assert_eq!(
        resolve(ch('u').ctrl(), &composer(true)),
        Some(Command::ToggleMembers)
    );
    assert_eq!(
        resolve(ch('u').ctrl(), &composer(false)),
        Some(Command::ToggleMembers)
    );
    // #641: from an empty composer Ctrl+I toggles the inbox; with text it is the italic.
    assert_eq!(
        resolve(ch('i').ctrl(), &composer(true)),
        Some(Command::ToggleInbox)
    );
    assert_eq!(resolve(ch('i').ctrl(), &composer(false)), None);
    assert_eq!(
        resolve(ch('u').ctrl(), &search),
        Some(Command::ToggleMembers)
    );
    // The inbox is `ignoreWhileTyping`.
    assert_eq!(resolve(ch('i').ctrl(), &search), None);
    let page_up = Chord::new(Key::PageUp);
    assert_eq!(resolve(page_up, &composer(false)), None);
    assert_eq!(
        resolve(page_up, &composer(true)),
        Some(Command::ScrollPage(Dir::Previous))
    );
    assert_eq!(resolve(page_up, &search), None);
    let back = Chord::new(Key::Left).alt();
    assert!(resolve(back, &composer(false)).is_some());
    assert_eq!(resolve(back, &search), None);
    for chord in [
        Chord::new(Key::Up).alt(),
        ch('2').ctrl(),
        Chord::new(Key::PageUp).shift(),
        ch('u').ctrl().shift(),
        ch('v').ctrl().alt(),
    ] {
        assert!(resolve(chord, &composer(false)).is_some(), "{chord:?}");
    }
    for chord in [Chord::new(Key::Up).alt(), ch('2').ctrl(), ch('f').ctrl()] {
        assert!(resolve(chord, &search).is_some(), "{chord:?}");
    }
    // A widget that is not an input took it (a list, the player): its key.
    assert_eq!(
        resolve(
            page_up,
            &Context {
                captured: true,
                ..main_screen()
            }
        ),
        None
    );

    let settings = Context {
        settings_open: true,
        ..main_screen()
    };
    assert_eq!(resolve(ch('k').ctrl(), &settings), None);
    assert_eq!(
        resolve(ch(',').ctrl(), &settings),
        Some(Command::ToggleSettings)
    );
    // Logged out, nothing.
    assert_eq!(resolve(ch('k').ctrl(), &Context::default()), None);

    // The composer does not type Ctrl+1 (the window's "Go to direct messages").
    let press = |c: &str| text_editor::KeyPress {
        key: keyboard::Key::Character(c.into()),
        modified_key: keyboard::Key::Character(c.into()),
        physical_key: key::Physical::Code(key::Code::Digit1),
        modifiers: ctrl(),
        text: Some(c.into()),
        status: text_editor::Status::Focused { is_hovered: false },
    };
    assert_eq!(composer::binding(press("1"), &KeyContext::default()), None);
    // Without Ctrl it types.
    let mut plain = press("1");
    plain.modifiers = Modifiers::empty();
    assert!(matches!(
        composer::binding(plain, &KeyContext::default()),
        Some(text_editor::Binding::Insert('1'))
    ));
    // The chord of the window's event names the key by its latin letter.
    assert_eq!(
        chord(
            &keyboard::Key::Character("1".into()),
            key::Physical::Code(key::Code::Digit1),
            ctrl()
        ),
        Some(ch('1').ctrl())
    );
}

/// Every modal layer the main screen draws stops every binding of the table while it is
/// open; a few are opened for real and found by [`main::open_modals`].
#[test]
fn no_binding_over_a_modal() {
    for modal in main::Modal::ALL {
        for focus in [Focus::Nothing, Focus::Composer, Focus::Input] {
            let context = Context {
                modal: Some(modal),
                focus,
                ..main_screen()
            };
            for keybind in table() {
                assert_eq!(
                    resolve(keybind.chord, &context),
                    None,
                    "{:?} over {modal:?}",
                    keybind.chord
                );
            }
        }
    }

    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let local = Local::default();
    assert_eq!(main::open_modals(&local, &app), vec![]);
    let context = |local: &Local, app: &flaxative_core::App| {
        keybinds::context(app, local, Focus::Nothing, false)
    };
    assert_eq!(context(&local, &app).modal, None);
    assert!(resolve(ch('k').ctrl(), &context(&local, &app)).is_some());

    let mut picker = app.clone();
    user(&mut picker, UserAction::OpenFriendPicker(None));
    assert_eq!(
        main::open_modals(&local, &picker),
        vec![main::Modal::FriendPicker]
    );
    assert_eq!(resolve(ch('k').ctrl(), &context(&local, &picker)), None);

    let mut add_guild = app.clone();
    user(&mut add_guild, UserAction::Navigate(NavAction::AddGuild));
    assert_eq!(
        main::open_modals(&local, &add_guild),
        vec![main::Modal::AddGuild]
    );

    // "Create category" (#663).
    let mut create = app.clone();
    common::dailyuse::grant_manage_channels(&mut create);
    user(
        &mut create,
        UserAction::ChannelCreate(flaxative_core::ChannelCreateAction::OpenCategory {
            guild_id: GUILD,
        }),
    );
    assert_eq!(
        main::open_modals(&local, &create),
        vec![main::Modal::ChannelCreate]
    );
    assert_eq!(resolve(ch('k').ctrl(), &context(&local, &create)), None);

    // "Duplicate channel" (Server administration 29).
    let mut duplicate = app.clone();
    common::dailyuse::grant_manage_channels(&mut duplicate);
    user(
        &mut duplicate,
        UserAction::Admin(flaxative_core::AdminAction::Channel(
            flaxative_core::admin::ChannelAdminAction::OpenDuplicate {
                channel_id: GENERAL,
            },
        )),
    );
    assert_eq!(
        main::open_modals(&local, &duplicate),
        vec![main::Modal::DuplicateChannel]
    );
    assert_eq!(resolve(ch('k').ctrl(), &context(&local, &duplicate)), None);

    user(
        &mut app,
        UserAction::Invite(flaxative_core::InviteAction::Create {
            channel_id: GENERAL,
        }),
    );
    assert_eq!(main::open_modals(&local, &app), vec![main::Modal::Invite]);
    assert_eq!(
        resolve(Chord::new(Key::Up).alt(), &context(&local, &app)),
        None
    );
}

/// The shell's routing: a key of the table that no keybind wants where it was pressed and
/// that no widget took (plain ↑/↓/Enter with the switcher closed) goes on to the old `Key`
/// path; one a widget took goes nowhere.
#[test]
fn unused_bound_keys_reach_the_key_path() {
    for (named_key, code) in [
        (key::Named::ArrowUp, key::Code::ArrowUp),
        (key::Named::ArrowDown, key::Code::ArrowDown),
        (key::Named::Enter, key::Code::Enter),
    ] {
        let event = window(
            named(named_key, code, Modifiers::empty()),
            event::Status::Ignored,
        );
        let Some(WindowEvent::Chord {
            chord,
            captured,
            code: chord_code,
            text,
        }) = event
        else {
            panic!("{named_key:?} is routed: {event:?}");
        };
        let context = Context {
            captured,
            ..main_screen()
        };
        assert_eq!(
            route(chord, &context, chord_code, text.clone()),
            Route::Key { code, text },
            "{named_key:?}"
        );
        let taken = Context {
            captured: true,
            focus: Focus::Input,
            ..main_screen()
        };
        assert_eq!(route(chord, &taken, chord_code, None), Route::Drop);
    }
    // A bound one runs its keybind.
    assert_eq!(
        route(ch('k').ctrl(), &main_screen(), Some(key::Code::KeyK), None),
        Route::Command(Command::Switcher(SwitcherAction::Toggle))
    );
}

/// Tab focuses the composer when no widget has the keyboard focus; with one, the focus
/// moves on. Ctrl+Tab is the guild cycle.
#[test]
fn tab_focuses_composer() {
    assert_eq!(
        window(
            named(key::Named::Tab, key::Code::Tab, Modifiers::empty()),
            event::Status::Ignored
        ),
        Some(WindowEvent::FocusNext)
    );
    let ctrl_tab = window(
        named(key::Named::Tab, key::Code::Tab, ctrl()),
        event::Status::Ignored,
    );
    let Some(WindowEvent::Chord { chord, .. }) = ctrl_tab else {
        panic!("Ctrl+Tab is a chord: {ctrl_tab:?}");
    };
    assert_eq!(
        resolve(chord, &main_screen()),
        Some(Command::Navigate(NavAction::Guild(Dir::Next)))
    );

    let mut app = app_with_history(Vec::new());
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.account.messages.sync(&app);
    let model = main::model(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    // Nothing focused: the composer.
    let focus = harness.run(&mut frame, focused()).expect("a focus");
    assert_eq!(focus, Focus::Nothing);
    let context = keybinds::context(&app, &local, focus, false);
    assert_eq!(keybinds::tab(&context, true), Tab::Composer);
    // No channel open: the next widget.
    assert_eq!(keybinds::tab(&context, false), Tab::Next);
    // The composer focused: the next widget.
    let _ = harness.run::<_, ()>(
        &mut frame,
        iced::advanced::widget::operation::focusable::focus(iced::widget::Id::new(EDITOR_ID)),
    );
    let focus = harness.run(&mut frame, focused()).expect("a focus");
    assert_eq!(focus, Focus::Composer);
    assert_eq!(
        keybinds::tab(&keybinds::context(&app, &local, focus, false), true),
        Tab::Next
    );
    // The search bar focused: an input.
    let _ = harness.run::<_, ()>(
        &mut frame,
        iced::advanced::widget::operation::focusable::focus(iced::widget::Id::new(
            main::search::bar::INPUT_ID,
        )),
    );
    assert_eq!(harness.run(&mut frame, focused()), Some(Focus::Input));
}

/// What the message list reports to widget operations: its scroll offset and viewport.
#[derive(Default)]
struct ListProbe(Option<(f32, Rectangle)>);

impl Operation<(f32, Rectangle)> for ListProbe {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<(f32, Rectangle)>)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id
            == Some(&iced::widget::Id::new(
                flaxative_ui::widgets::message_list::ID,
            ))
        {
            self.0 = Some((translation.y, bounds));
        }
    }

    fn finish(&self) -> Outcome<(f32, Rectangle)> {
        self.0.map_or(Outcome::None, Outcome::Some)
    }
}

/// PageUp and PageDown scroll the message list one page (its viewport's height) through its
/// widget id.
#[test]
fn page_keys_scroll() {
    let history: Vec<_> = (0..80u64)
        .map(|n| {
            message(
                1_554_250_000_000_000_000 + n * 1_000_000,
                ADA,
                &format!("2026-09-28T20:{:02}:{:02}.000Z", n / 60, n % 60),
                &format!("message number {n}"),
            )
        })
        .collect();
    let mut app = app_with_history(history);
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.account.messages.sync(&app);
    let model = main::model(&app);
    let mut harness = Harness::new();
    // Twice: the rows are laid out at their real heights the second time.
    let frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let mut frame = harness.frame_after(
        main::view(&model, &main::RailModel::solo(&app), &local, &app),
        frame.into_tree(),
    );
    let (bottom, viewport) = harness
        .run(&mut frame, ListProbe::default())
        .expect("the message list is a scrollable");
    assert!(bottom > viewport.height, "the list is longer than a page");

    let _ = harness.run::<_, ()>(&mut frame, scroll_page(Dir::Previous));
    let mut frame = harness.frame_after(
        main::view(&model, &main::RailModel::solo(&app), &local, &app),
        frame.into_tree(),
    );
    let (up, _) = harness.run(&mut frame, ListProbe::default()).expect("list");
    assert!(
        (bottom - up - viewport.height).abs() < 1.0,
        "one page up: {bottom} -> {up} (page {})",
        viewport.height
    );

    let _ = harness.run::<_, ()>(&mut frame, scroll_page(Dir::Next));
    let mut frame = harness.frame_after(
        main::view(&model, &main::RailModel::solo(&app), &local, &app),
        frame.into_tree(),
    );
    let (down, _) = harness.run(&mut frame, ListProbe::default()).expect("list");
    assert!(
        (down - bottom).abs() < 1.0,
        "back at the end: {down} vs {bottom}"
    );

    // The keys themselves.
    let page_up = window(
        named(key::Named::PageUp, key::Code::PageUp, Modifiers::empty()),
        event::Status::Ignored,
    );
    let Some(WindowEvent::Chord { chord, .. }) = page_up else {
        panic!("PageUp is a chord: {page_up:?}");
    };
    assert_eq!(
        resolve(chord, &main_screen()),
        Some(Command::ScrollPage(Dir::Previous))
    );
    let _ = keybinds::is_routed(chord);
}

/// Daily use 37b × 35: a composer that a barrier stands in place of is no text box. Timed
/// out in Forked, #general shows the timeout bar: no text box has the keyboard focus (the
/// composer's is not there to take it), the keybinds work as with nothing focused, Tab moves
/// the focus on, Ctrl+Shift+U opens no file dialog and a key typed has no composer to go to.
/// When the timeout ends, the composer takes all of them again.
#[test]
fn barrier_is_not_a_text_input() {
    use flaxative_core::notif_settings::Clock;
    use fluxer_proto::{Snowflake, Timestamp};

    let at = |text: &str| -> Timestamp { text.parse().expect("timestamp") };
    let mut app = common::dailyuse_app();
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T18:00:00.000Z")));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.account.messages.sync(&app);
    assert_eq!(
        main::typing_target(&app, &local),
        Some(main::ComposerAt::Channel)
    );
    assert_eq!(keybinds::composer_editor(&app, &local), Some(EDITOR_ID));
    assert!(
        matches!(
            keybinds::upload(&app, &local),
            Some(UserAction::OpenFileDialog(flaxative_core::chat::FileDialog::Attach { channel_id }))
                if channel_id == GENERAL
        ),
        "Ctrl+Shift+U opens #general's file dialog"
    );

    let until = at("2026-11-14T18:02:05.000Z");
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("Forked")
        .members
        .get_mut(&Snowflake(common::CHARLIE))
        .expect("my member")
        .communication_disabled_until = Some(until);
    assert!(main::composer::barrier::model(&app, GENERAL).is_some());
    assert_eq!(main::typing_target(&app, &local), None);
    assert_eq!(keybinds::composer_editor(&app, &local), None);
    assert!(keybinds::upload(&app, &local).is_none());

    let model = main::model(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    assert!(
        !harness.has_focusable(&mut frame, EDITOR_ID),
        "the bar is no text box"
    );
    let _ = harness.run::<_, ()>(
        &mut frame,
        iced::advanced::widget::operation::focusable::focus(iced::widget::Id::new(EDITOR_ID)),
    );
    let focus = harness.run(&mut frame, focused()).expect("a focus");
    assert_eq!(focus, Focus::Nothing);
    let context = keybinds::context(&app, &local, focus, false);
    assert_eq!(
        resolve(ch('k').ctrl(), &context),
        Some(Command::Switcher(SwitcherAction::Toggle))
    );
    assert_eq!(
        keybinds::tab(&context, keybinds::composer_editor(&app, &local).is_some()),
        Tab::Next
    );

    drop(frame);

    // Over: the composer is back.
    app.notif_settings.set_clock(Clock::Fixed(until));
    assert_eq!(keybinds::composer_editor(&app, &local), Some(EDITOR_ID));
    assert!(keybinds::upload(&app, &local).is_some());
    let mut frame = harness.frame(main::view(
        &main::model(&app),
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    assert!(harness.has_focusable(&mut frame, EDITOR_ID));
}

/// Daily use 38 × 35: the full profile modal is a modal layer, so no keybind acts behind it;
/// Escape closes it, unless a profile popout opened from it is over it: then Escape is left
/// to the window's ladder, which closes that popout first.
#[test]
fn profile_modal_is_a_modal_and_leaves_escape_to_its_popout() {
    use fluxer_proto::Snowflake;

    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let local = Local::default();
    assert_eq!(main::open_modals(&local, &app), vec![]);
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(GUILD),
            tab: flaxative_core::ProfileTab::Overview,
        },
    );
    assert_eq!(
        main::open_modals(&local, &app),
        vec![main::Modal::ProfileModal]
    );
    let context = keybinds::context(&app, &local, Focus::Nothing, false);
    assert_eq!(context.modal, Some(main::Modal::ProfileModal));
    assert_eq!(resolve(ch('k').ctrl(), &context), None);
    assert_eq!(resolve(Chord::new(Key::Up).alt(), &context), None);

    let escape = named(key::Named::Escape, key::Code::Escape, Modifiers::empty());
    let closes = |published: &[main::Message]| {
        published.iter().any(|message| {
            matches!(
                message,
                main::Message::ProfileModal(main::profile_modal::Message::Close)
            )
        })
    };
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &main::model(&app),
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let published = harness.event(&mut frame, iced::Point::new(5.0, 5.0), &escape);
    assert!(closes(&published), "Escape closes the modal: {published:?}");
    drop(frame);

    // A popout over the modal: Escape is not the modal's.
    user(
        &mut app,
        UserAction::OpenProfile {
            user_id: Snowflake(ADA),
            guild_id: Some(GUILD),
            anchor: flaxative_core::ProfileAnchor {
                x: 600.0,
                y: 300.0,
                width: 40.0,
                height: 20.0,
            },
        },
    );
    assert!(app.profiles.modal.is_some() && app.profiles.open.is_some());
    let mut frame = harness.frame(main::view(
        &main::model(&app),
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let published = harness.event(&mut frame, iced::Point::new(5.0, 5.0), &escape);
    assert!(!closes(&published), "{published:?}");
}

/// Camera plan, Task 14: "Camera preview" and the camera's notice modal are modal layers, so
/// no keybind acts behind them.
#[test]
fn camera_preview_and_notice_are_modals() {
    use flaxative_core::voice::camera::{CameraAction, CameraEvent, CameraFailure};

    let mut app = app_with_history(Vec::new());
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let local = Local::default();
    user(&mut app, UserAction::Camera(CameraAction::OpenPreview));
    assert_eq!(
        main::open_modals(&local, &app),
        vec![main::Modal::CameraPreview]
    );
    let context = keybinds::context(&app, &local, Focus::Nothing, false);
    assert_eq!(context.modal, Some(main::Modal::CameraPreview));
    assert_eq!(resolve(ch('k').ctrl(), &context), None);

    // The system refuses the camera: the preview closes and "Camera permission required"
    // shows in its place.
    app.apply(CoreEvent::Camera(CameraEvent::Failed(
        CameraFailure::NotAllowed,
    )));
    assert_eq!(
        main::open_modals(&local, &app),
        vec![main::Modal::CameraNotice]
    );
    let context = keybinds::context(&app, &local, Focus::Nothing, false);
    assert_eq!(resolve(ch('k').ctrl(), &context), None);
    user(&mut app, UserAction::DismissVoiceError);
    assert_eq!(main::open_modals(&local, &app), vec![]);
}

/// Settings plan Tasks 19 and 20: "Start voice call?" and "Join voice channel" are modal
/// layers, so no keybind acts behind them.
#[test]
fn call_and_voice_join_confirms_are_modals() {
    let mut app = app_with_history(Vec::new());
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.account.voice_join_confirm = Some((Some(GUILD), common::HANGOUT));
    assert_eq!(
        main::open_modals(&local, &app),
        vec![main::Modal::JoinVoiceConfirm]
    );
    let context = keybinds::context(&app, &local, Focus::Nothing, false);
    assert_eq!(context.modal, Some(main::Modal::JoinVoiceConfirm));
    assert_eq!(resolve(ch('k').ctrl(), &context), None);
    local.account.voice_join_confirm = None;
    local.account.call_confirm = Some(common::DM_ADA);
    assert_eq!(
        main::open_modals(&local, &app),
        vec![main::Modal::CallConfirm]
    );
    local.account.call_confirm = None;
    assert_eq!(main::open_modals(&local, &app), vec![]);
}

/// "Voice connection confirmation" (#1539) is a modal layer: no keybind acts behind it.
#[test]
fn voice_connection_confirm_is_a_modal() {
    let mut app = app_with_history(Vec::new());
    let mut state = common::voice_state(common::CHARLIE, "quiet-otter");
    state["session_id"] = serde_json::json!("phone-session");
    common::voice_update(&mut app, state);
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: common::HANGOUT,
        },
    );
    let local = Local::default();
    assert_eq!(
        main::open_modals(&local, &app),
        vec![main::Modal::VoiceConnectionConfirm]
    );
    let context = keybinds::context(&app, &local, Focus::Nothing, false);
    assert_eq!(context.modal, Some(main::Modal::VoiceConnectionConfirm));
    assert_eq!(resolve(ch('k').ctrl(), &context), None);
    user(
        &mut app,
        UserAction::ConfirmVoiceConnection(flaxative_core::voice::VoiceConnectionChoice::Cancel),
    );
    assert_eq!(main::open_modals(&local, &app), vec![]);
}

/// Voice messages (plan Task 11): Ctrl+Alt+V works while typing; Ctrl+Alt+Shift+V is still
/// "Jump to the current call"; Settings → Keybinds lists "Send voice message".
#[test]
fn ctrl_alt_v_is_bound_and_listed() {
    let composer = Context {
        focus: Focus::Composer,
        captured: true,
        composer_empty: false,
        ..main_screen()
    };
    assert_eq!(
        resolve(ch('v').ctrl().alt(), &composer),
        Some(Command::SendVoiceMessage)
    );
    assert_eq!(
        resolve(ch('v').ctrl().alt().shift(), &main_screen()),
        Some(Command::Navigate(NavAction::CurrentCall))
    );
    let defaults = flaxative_ui::screens::settings::keybinds::defaults_model();
    assert!(
        format!("{defaults:?}").contains("Send voice message"),
        "Settings → Keybinds lists it"
    );
}

/// Ctrl+Alt+V opens the modal only where a voice message may be recorded.
#[test]
fn keybind_gating() {
    use flaxative_core::chat::voice_note::VoiceNoteAction;
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.account.messages.sync(&app);
    assert!(matches!(
        flaxative_ui::keybinds::send_voice_message(&app, &local),
        Some(UserAction::VoiceNote(VoiceNoteAction::OpenModal { channel })) if channel == GENERAL
    ));
    // Another recording runs: nothing.
    std::sync::Arc::make_mut(&mut app.machine)
        .voice
        .voice_note_busy = true;
    assert!(flaxative_ui::keybinds::send_voice_message(&app, &local).is_none());
}

/// "Disable built-ins" turns the table off wherever the focus is; the open switcher's keys and
/// the settings' Ctrl+F are no keybinds and stay.
#[test]
fn disabled_builtins_turn_the_table_off() {
    let off = Context {
        builtins_disabled: true,
        ..main_screen()
    };
    for focus in [
        Focus::Nothing,
        Focus::Composer,
        Focus::PanelComposer,
        Focus::Input,
    ] {
        let context = Context { focus, ..off };
        for keybind in table() {
            assert_eq!(
                resolve(keybind.chord, &context),
                None,
                "{} from {focus:?}",
                keybind.label
            );
        }
    }
    let code = key::Code::KeyK;
    assert_eq!(
        route(ch('k').ctrl(), &off, Some(code), None),
        Route::Key { code, text: None }
    );
    let captured = Context {
        captured: true,
        ..off
    };
    assert_eq!(
        route(ch('k').ctrl(), &captured, Some(code), None),
        Route::Drop
    );
    assert_eq!(keybinds::tab(&off, true), Tab::Next);

    let switcher = Context {
        switcher_open: true,
        ..off
    };
    assert_eq!(
        resolve(ch('k').ctrl(), &switcher),
        Some(Command::Switcher(SwitcherAction::Toggle))
    );
    assert_eq!(
        resolve(Chord::new(Key::Escape), &switcher),
        Some(Command::Switcher(SwitcherAction::Close))
    );
    let settings = Context {
        settings_open: true,
        ..off
    };
    assert_eq!(
        resolve(ch('f').ctrl(), &settings),
        Some(Command::FocusSearch)
    );
    for chord in [ch(',').ctrl(), ch('/').ctrl(), ch('h').ctrl().shift()] {
        assert_eq!(resolve(chord, &settings), None);
    }
}

#[test]
fn disabled_builtins_follow_the_store() {
    use flaxative_core::shell::{ShellAction, ShellSettingChange};
    use main::expressions;
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.account.messages.sync(&app);
    let emojis =
        || main::Message::Expressions(expressions::Message::Shortcut(expressions::Tab::Emojis));
    main::update(&mut local, emojis(), &app);
    assert!(local.expressions.is_open());
    main::update(&mut local, emojis(), &app);
    assert!(!local.expressions.is_open());

    user(
        &mut app,
        UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::DisableBuiltinKeybinds(true),
        )),
    );
    assert!(keybinds::context(&app, &local, Focus::Nothing, false).builtins_disabled);
    main::update(&mut local, emojis(), &app);
    assert!(!local.expressions.is_open());

    local.soundboard.open = true;
    let _ = escape_last(&mut local, &app, false);
    assert!(!local.soundboard.open, "Escape still closes what is open");
    for guild in [false, true] {
        assert!(escape_last(&mut local, &app, guild).is_empty());
    }
}
