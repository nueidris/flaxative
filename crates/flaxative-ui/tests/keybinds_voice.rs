//! The window's voice keys (Desktop shell plan, Task 35; spec §8.4): key and mouse-button
//! events go through the core matcher with the bindings of `app.machine.shell.keybinds`, for the ten
//! actions of spec §8.1, while the window has the focus and no back end delivers the
//! binding. Driven through the shell without a display ([`TestDaemon`]): real iced events
//! in, the store's events out.

use std::sync::Arc;

use flaxative_core::shell::system_shortcuts::PortalTriggers;
use flaxative_core::shell::{
    BackendFailure, BackendKind, BackendStatus, KeyCombo, PortalShortcut, PortalState,
    ShortcutAction,
};
use flaxative_core::voice::{SoundBytes, TransmitMode, VoiceSettingChange};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::app::{Services, TestDaemon, window_input};
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::keybinds;
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::{UiMessage, WindowEvent};
use flaxative_video::FrameBus;
use iced::futures::future::BoxFuture;
use iced::keyboard::{self, Modifiers, key};
use iced::{Event, event, mouse, window};
use tokio::sync::{mpsc, watch};

mod common;
use common::{ADA, CHARLIE, DM_ADA, GUILD, HANGOUT, app_with_history, call_create, user};

struct NoFiles;

impl SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

struct Booted {
    daemon: TestDaemon,
    events: mpsc::Receiver<flaxative_core::ClientEvent>,
    _snapshots: watch::Sender<Arc<flaxative_core::ClientSnapshot>>,
}

impl Booted {
    /// The shell showing `app`.
    fn new(app: App) -> Self {
        let (snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app));
        let (events_tx, events) = mpsc::channel(256);
        let services = Services::new(Arc::new(NoFiles), FrameBus::new());
        let daemon = TestDaemon::boot(snapshots, events_tx, services, WindowSystem::X11);
        let mut booted = Self {
            daemon,
            events,
            _snapshots: snapshots_tx,
        };
        booted.drain();
        booted
    }

    /// An iced event, as the window's event listener hands it to the shell.
    fn send(&mut self, event: Event, status: event::Status) {
        if let Some(message) = window_input(event, status, window::Id::unique()) {
            self.daemon.update(message);
        }
    }

    /// A key no widget took.
    fn free(&mut self, event: Event) {
        self.send(event, event::Status::Ignored);
    }

    /// The store's events since the last call.
    fn drain(&mut self) -> Vec<CoreEvent> {
        let mut events = Vec::new();
        while let Some(event) = self
            .events
            .try_recv()
            .ok()
            .and_then(flaxative_ui::testing::account_event)
        {
            events.push(event);
        }
        events
    }

    /// The user actions since the last call.
    fn actions(&mut self) -> Vec<UserAction> {
        self.drain()
            .into_iter()
            .filter_map(|event| match event {
                CoreEvent::User(action) => Some(action),
                _ => None,
            })
            .collect()
    }
}

fn ctrl_shift() -> Modifiers {
    Modifiers::CTRL | Modifiers::SHIFT
}

fn key_event(key: keyboard::Key, code: key::Code, modifiers: Modifiers, pressed: bool) -> Event {
    let physical_key = key::Physical::Code(code);
    Event::Keyboard(if pressed {
        keyboard::Event::KeyPressed {
            modified_key: key.clone(),
            key,
            physical_key,
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }
    } else {
        keyboard::Event::KeyReleased {
            modified_key: key.clone(),
            key,
            physical_key,
            location: keyboard::Location::Standard,
            modifiers,
        }
    })
}

fn letter(c: &str, code: key::Code, modifiers: Modifiers, pressed: bool) -> Event {
    key_event(keyboard::Key::Character(c.into()), code, modifiers, pressed)
}

fn named(named: key::Named, code: key::Code, modifiers: Modifiers, pressed: bool) -> Event {
    key_event(keyboard::Key::Named(named), code, modifiers, pressed)
}

/// Ctrl+Shift+`c` pressed and let go, no widget taking it.
fn ctrl_shift_tap(booted: &mut Booted, c: &str, code: key::Code) {
    booted.free(letter(c, code, ctrl_shift(), true));
    booted.free(letter(c, code, ctrl_shift(), false));
}

fn has(actions: &[UserAction], wanted: impl Fn(&UserAction) -> bool) -> bool {
    actions.iter().any(wanted)
}

/// Logged in, #general open.
fn logged_in() -> App {
    app_with_history(Vec::new())
}

/// Logged in and on the way into #Hangout.
fn in_voice() -> App {
    let mut app = logged_in();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    app
}

/// Push-to-talk on `KeyV`.
fn with_ptt_v(mut app: App) -> App {
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk)),
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::PttKey(Some("KeyV".to_owned()))),
    );
    assert!(app.machine.voice.ptt_active(), "push-to-talk is on");
    app
}

fn ptt(down: bool) -> impl Fn(&UserAction) -> bool {
    move |action| matches!(action, UserAction::PttKey { down: d } if *d == down)
}

#[test]
fn ctrl_shift_m_and_d_toggle() {
    let mut booted = Booted::new(logged_in());
    ctrl_shift_tap(&mut booted, "m", key::Code::KeyM);
    let actions = booted.actions();
    assert_eq!(
        actions
            .iter()
            .filter(|action| matches!(action, UserAction::ToggleSelfMute))
            .count(),
        1,
        "{actions:?}"
    );
    ctrl_shift_tap(&mut booted, "d", key::Code::KeyD);
    let actions = booted.actions();
    assert!(
        has(&actions, |action| matches!(
            action,
            UserAction::ToggleSelfDeaf
        )),
        "{actions:?}"
    );
    assert!(!has(&actions, |action| matches!(
        action,
        UserAction::ToggleSelfMute
    )));
    // The layout's key: an AZERTY "m" on the physical semicolon key is still Ctrl+Shift+M.
    ctrl_shift_tap(&mut booted, "m", key::Code::Semicolon);
    assert!(has(&booted.actions(), |action| matches!(
        action,
        UserAction::ToggleSelfMute
    )));
    // Without Shift it is not the combo.
    booted.free(letter("m", key::Code::KeyM, Modifiers::CTRL, true));
    assert!(!has(&booted.actions(), |action| matches!(
        action,
        UserAction::ToggleSelfMute
    )));
}

#[test]
fn ctrl_enter_answers_and_escape_declines_only_while_ringing() {
    // Nothing rings: Ctrl+Enter does nothing, Escape keeps its ladder (the channel is
    // marked read last).
    let mut booted = Booted::new(logged_in());
    booted.free(named(
        key::Named::Enter,
        key::Code::Enter,
        Modifiers::CTRL,
        true,
    ));
    booted.free(named(
        key::Named::Escape,
        key::Code::Escape,
        Modifiers::empty(),
        true,
    ));
    let actions = booted.actions();
    assert!(
        !has(&actions, |action| matches!(
            action,
            UserAction::AcceptCall(_) | UserAction::DeclineCall(_)
        )),
        "{actions:?}"
    );
    assert!(
        has(&actions, |action| matches!(
            action,
            UserAction::Navigate(flaxative_core::NavAction::MarkChannelRead)
        )),
        "the ladder ran: {actions:?}"
    );

    // A call rings for the user.
    let mut app = logged_in();
    call_create(&mut app, &[ADA], &[CHARLIE]);
    assert_eq!(app.voice.calls.incoming, Some(DM_ADA));
    let mut booted = Booted::new(app.clone());
    booted.free(named(
        key::Named::Enter,
        key::Code::Enter,
        Modifiers::CTRL,
        true,
    ));
    let actions = booted.actions();
    assert!(
        has(
            &actions,
            |action| matches!(action, UserAction::AcceptCall(id) if *id == DM_ADA)
        ),
        "{actions:?}"
    );
    let mut booted = Booted::new(app);
    booted.free(named(
        key::Named::Escape,
        key::Code::Escape,
        Modifiers::empty(),
        true,
    ));
    let actions = booted.actions();
    assert!(
        has(
            &actions,
            |action| matches!(action, UserAction::DeclineCall(id) if *id == DM_ADA)
        ),
        "{actions:?}"
    );
    assert!(
        !has(&actions, |action| matches!(action, UserAction::Navigate(_))),
        "Escape declined instead of running the ladder: {actions:?}"
    );
}

#[test]
fn soundboard_and_server_chat_only_in_voice() {
    let mut booted = Booted::new(logged_in());
    let chat_open = booted.daemon.local().call.server_voice_chat_open;
    ctrl_shift_tap(&mut booted, "b", key::Code::KeyB);
    ctrl_shift_tap(&mut booted, "v", key::Code::KeyV);
    assert!(!booted.daemon.local().soundboard.open);
    assert_eq!(booted.daemon.local().call.server_voice_chat_open, chat_open);
    assert!(!has(&booted.actions(), |action| matches!(
        action,
        UserAction::OpenSoundboard
    )));

    let mut booted = Booted::new(in_voice());
    ctrl_shift_tap(&mut booted, "b", key::Code::KeyB);
    assert!(booted.daemon.local().soundboard.open);
    assert!(has(&booted.actions(), |action| matches!(
        action,
        UserAction::OpenSoundboard
    )));
    ctrl_shift_tap(&mut booted, "b", key::Code::KeyB);
    assert!(
        !booted.daemon.local().soundboard.open,
        "a second press closes it"
    );
    // In voice but another channel open: the compact call view's toggle is the open
    // voice channel's (`GuildChannelView.tsx:263-271`), so nothing changes.
    ctrl_shift_tap(&mut booted, "v", key::Code::KeyV);
    assert_eq!(booted.daemon.local().call.server_voice_chat_open, chat_open);

    // The voice channel open: its chat toggles.
    let mut app = in_voice();
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    let mut booted = Booted::new(app);
    ctrl_shift_tap(&mut booted, "v", key::Code::KeyV);
    assert_eq!(booted.daemon.local().call.server_voice_chat_open, !chat_open);
    ctrl_shift_tap(&mut booted, "v", key::Code::KeyV);
    assert_eq!(booted.daemon.local().call.server_voice_chat_open, chat_open);
}

#[test]
fn custom_binding_replaces_default() {
    let mut app = logged_in();
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .keybinds
        .custom
        .insert(
            ShortcutAction::ToggleMute,
            vec![KeyCombo {
                key: "k".to_owned(),
                ctrl: true,
                alt: true,
                global: true,
                ..KeyCombo::default()
            }],
        );
    let mut booted = Booted::new(app);
    ctrl_shift_tap(&mut booted, "m", key::Code::KeyM);
    assert!(!has(&booted.actions(), |action| matches!(
        action,
        UserAction::ToggleSelfMute
    )));
    let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
    booted.free(letter("k", key::Code::KeyK, ctrl_alt, true));
    booted.free(letter("k", key::Code::KeyK, ctrl_alt, false));
    assert!(has(&booted.actions(), |action| matches!(
        action,
        UserAction::ToggleSelfMute
    )));

    // An unbound action does nothing.
    let mut app = logged_in();
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .keybinds
        .custom
        .insert(ShortcutAction::ToggleDeafen, Vec::new());
    let mut booted = Booted::new(app);
    ctrl_shift_tap(&mut booted, "d", key::Code::KeyD);
    assert!(!has(&booted.actions(), |action| matches!(
        action,
        UserAction::ToggleSelfDeaf
    )));
}

#[test]
fn ptt_hold_and_focus_loss_release() {
    let mut booted = Booted::new(with_ptt_v(logged_in()));
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), true));
    let actions = booted.actions();
    assert!(has(&actions, ptt(true)), "{actions:?}");
    // Key repeat does not press again.
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), true));
    assert!(!has(&booted.actions(), ptt(true)));
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), false));
    let actions = booted.actions();
    assert!(has(&actions, ptt(false)), "{actions:?}");

    // Held while the window loses the focus: released, and the key going up later (which
    // the window would not see) does nothing more.
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), true));
    assert!(has(&booted.actions(), ptt(true)));
    booted
        .daemon
        .update(UiMessage::Window(WindowEvent::Unfocused));
    let actions = booted.actions();
    assert!(has(&actions, ptt(false)), "{actions:?}");
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), false));
    assert!(booted.actions().is_empty());

    // Push-to-talk is not armed in voice activity mode.
    let mut app = with_ptt_v(logged_in());
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(
            TransmitMode::VoiceActivity,
        )),
    );
    let mut booted = Booted::new(app);
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), true));
    assert!(!has(&booted.actions(), ptt(true)));
}

/// A printable key press as the window gets it: with its text, a key repeat or not.
fn typed(c: &str, code: key::Code, repeat: bool) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: keyboard::Key::Character(c.into()),
        key: keyboard::Key::Character(c.into()),
        physical_key: key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers: Modifiers::empty(),
        text: Some(c.into()),
        repeat,
    })
}

fn composer_edit(action: &UserAction) -> bool {
    matches!(action, UserAction::ComposerEdited { .. })
}

#[test]
fn held_ptt_key_repeats_do_not_type() {
    let mut booted = Booted::new(with_ptt_v(logged_in()));
    booted.free(typed("v", key::Code::KeyV, false));
    let actions = booted.actions();
    assert!(has(&actions, ptt(true)), "{actions:?}");
    assert!(!has(&actions, composer_edit), "{actions:?}");
    // The key held: its repeats are the voice keys' too, not the composer's.
    for _ in 0..3 {
        booted.free(typed("v", key::Code::KeyV, true));
        let actions = booted.actions();
        assert!(!has(&actions, composer_edit), "{actions:?}");
        assert!(!has(&actions, ptt(true)), "{actions:?}");
    }
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), false));
    assert!(has(&booted.actions(), ptt(false)));

    // Let go: another key types as before, and so does the same key once push-to-talk is
    // not armed.
    booted.free(typed("x", key::Code::KeyX, false));
    assert!(has(&booted.actions(), composer_edit));

    // Held while the window lost the focus: the next press is a fresh one.
    booted.free(typed("v", key::Code::KeyV, false));
    assert!(has(&booted.actions(), ptt(true)));
    booted
        .daemon
        .update(UiMessage::Window(WindowEvent::Unfocused));
    booted.drain();
    booted
        .daemon
        .update(UiMessage::Window(WindowEvent::Focused));
    booted.drain();
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), false));
    booted.drain();

    // Push-to-talk not armed: the held key's repeats type.
    let mut app = with_ptt_v(logged_in());
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(
            TransmitMode::VoiceActivity,
        )),
    );
    let mut booted = Booted::new(app);
    booted.free(typed("v", key::Code::KeyV, false));
    booted.free(typed("v", key::Code::KeyV, true));
    let actions = booted.actions();
    assert!(
        actions
            .iter()
            .filter(|action| composer_edit(action))
            .count()
            >= 2,
        "{actions:?}"
    );
}

#[test]
fn voice_keys_work_while_typing() {
    // The original lets every `voice_and_video` keybind through from a text input (#907):
    // a text input took the key, and a bare push-to-talk "v" still talks (the input has
    // typed the character).
    let mut booted = Booted::new(with_ptt_v(logged_in()));
    booted.send(
        letter("v", key::Code::KeyV, Modifiers::empty(), true),
        event::Status::Captured,
    );
    assert!(has(&booted.actions(), ptt(true)));
    booted.send(
        letter("v", key::Code::KeyV, Modifiers::empty(), false),
        event::Status::Captured,
    );
    assert!(has(&booted.actions(), ptt(false)));
    // A chord with Ctrl works from a text input too.
    booted.send(
        letter("m", key::Code::KeyM, ctrl_shift(), true),
        event::Status::Captured,
    );
    assert!(has(&booted.actions(), |action| matches!(
        action,
        UserAction::ToggleSelfMute
    )));

    // Escape in the focused composer declines a ringing call.
    let mut app = logged_in();
    call_create(&mut app, &[ADA], &[CHARLIE]);
    let mut booted = Booted::new(app);
    booted.send(
        named(
            key::Named::Escape,
            key::Code::Escape,
            Modifiers::empty(),
            true,
        ),
        event::Status::Captured,
    );
    let actions = booted.actions();
    assert!(
        has(
            &actions,
            |action| matches!(action, UserAction::DeclineCall(id) if *id == DM_ADA)
        ),
        "{actions:?}"
    );

    // The section is the original's: this client's own overlay and quick-share keys are
    // not in it.
    for action in ShortcutAction::ALL {
        assert_eq!(
            keybinds::voice_from_text_input(action),
            !matches!(
                action,
                ShortcutAction::ToggleOverlay | ShortcutAction::QuickShareGame
            ),
            "{action:?}"
        );
    }
}

#[test]
fn mouse_side_button_binding() {
    let mut app = logged_in();
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .keybinds
        .custom
        .insert(
            ShortcutAction::ToggleDeafen,
            vec![KeyCombo {
                mouse_button: Some(4),
                global: true,
                ..KeyCombo::default()
            }],
        );
    let mut booted = Booted::new(with_ptt_v(app));
    booted.free(Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Forward,
    )));
    booted.free(Event::Mouse(mouse::Event::ButtonReleased(
        mouse::Button::Forward,
    )));
    assert!(has(&booted.actions(), |action| matches!(
        action,
        UserAction::ToggleSelfDeaf
    )));
    // The back button is not bound; a left click never is.
    booted.free(Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Back,
    )));
    booted.free(Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Left,
    )));
    assert!(booted.actions().is_empty());

    // Push-to-talk on the back button, held through the mouse.
    let mut app = logged_in();
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .keybinds
        .custom
        .insert(
            ShortcutAction::PushToTalk,
            vec![KeyCombo {
                mouse_button: Some(3),
                global: true,
                ..KeyCombo::default()
            }],
        );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk)),
    );
    let mut booted = Booted::new(app);
    booted.free(Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Back,
    )));
    assert!(has(&booted.actions(), ptt(true)));
    booted.free(Event::Mouse(mouse::Event::ButtonReleased(
        mouse::Button::Back,
    )));
    assert!(has(&booted.actions(), ptt(false)));
}

#[test]
fn not_double_fired_when_backend_active() {
    // A hook back end delivers the global combos: the window leaves Ctrl+Shift+M to it, and
    // keeps the in-window actions.
    let mut app = in_voice();
    std::sync::Arc::make_mut(&mut app.machine).shell.backend =
        Some(BackendStatus::Started(BackendKind::XRecord));
    let mut booted = Booted::new(app);
    ctrl_shift_tap(&mut booted, "m", key::Code::KeyM);
    let events = booted.drain();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, CoreEvent::User(UserAction::ToggleSelfMute))),
        "{events:?}"
    );
    ctrl_shift_tap(&mut booted, "b", key::Code::KeyB);
    assert!(booted.daemon.local().soundboard.open);

    // A combo whose "Global shortcut" switch is off stays the window's.
    let mut app = logged_in();
    std::sync::Arc::make_mut(&mut app.machine).shell.backend =
        Some(BackendStatus::Started(BackendKind::Evdev));
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .keybinds
        .custom
        .insert(
            ShortcutAction::ToggleMute,
            vec![KeyCombo {
                key: "m".to_owned(),
                ctrl: true,
                shift: true,
                global: false,
                ..KeyCombo::default()
            }],
        );
    let mut booted = Booted::new(app);
    ctrl_shift_tap(&mut booted, "m", key::Code::KeyM);
    assert!(has(&booted.actions(), |action| matches!(
        action,
        UserAction::ToggleSelfMute
    )));

    // A back end that failed delivers nothing: the window does.
    let mut app = logged_in();
    std::sync::Arc::make_mut(&mut app.machine).shell.backend = Some(BackendStatus::Failed {
        kind: BackendKind::XRecord,
        failure: BackendFailure::StartFailed,
    });
    let mut booted = Booted::new(app);
    ctrl_shift_tap(&mut booted, "m", key::Code::KeyM);
    assert!(has(&booted.actions(), |action| matches!(
        action,
        UserAction::ToggleSelfMute
    )));

    // On the bound portal, a press action with a trigger is the portal's; a hold whose
    // trigger (the desktop's, not the combo) has modifiers is still the window's, every
    // combo of it (spec §8.4, `triggerHasModifiers`).
    let mut app = logged_in();
    std::sync::Arc::make_mut(&mut app.machine).shell.backend =
        Some(BackendStatus::Started(BackendKind::Portal));
    bind_portal(
        &mut app,
        &[ShortcutAction::ToggleMute, ShortcutAction::PushToTalk],
        "CTRL+SHIFT+F12",
    );
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .keybinds
        .custom
        .insert(
            ShortcutAction::PushToTalk,
            vec![
                KeyCombo {
                    key: "v".to_owned(),
                    code: Some("KeyV".to_owned()),
                    ctrl: true,
                    global: true,
                    ..KeyCombo::default()
                },
                KeyCombo {
                    key: "F8".to_owned(),
                    code: Some("F8".to_owned()),
                    global: true,
                    ..KeyCombo::default()
                },
            ],
        );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk)),
    );
    let portal_app = app.clone();
    let mut booted = Booted::new(app);
    ctrl_shift_tap(&mut booted, "m", key::Code::KeyM);
    let actions = booted.actions();
    assert!(
        !has(&actions, |action| matches!(
            action,
            UserAction::ToggleSelfMute
        )),
        "{actions:?}"
    );
    booted.free(named(
        key::Named::F8,
        key::Code::F8,
        Modifiers::empty(),
        true,
    ));
    assert!(has(&booted.actions(), ptt(true)));
    booted.free(named(
        key::Named::F8,
        key::Code::F8,
        Modifiers::empty(),
        false,
    ));
    assert!(has(&booted.actions(), ptt(false)));
    booted.free(letter("v", key::Code::KeyV, Modifiers::CTRL, true));
    assert!(has(&booted.actions(), ptt(true)));

    // A hold whose trigger is a bare key is the portal's, whatever the combos' modifiers.
    let mut app = portal_app;
    bind_portal(&mut app, &[ShortcutAction::PushToTalk], "F9");
    let mut booted = Booted::new(app);
    booted.free(named(
        key::Named::F8,
        key::Code::F8,
        Modifiers::empty(),
        true,
    ));
    booted.free(letter("v", key::Code::KeyV, Modifiers::CTRL, true));
    let actions = booted.actions();
    assert!(
        !has(&actions, |action| matches!(
            action,
            UserAction::PttKey { .. }
        )),
        "{actions:?}"
    );
}

/// The portal bound, with `trigger` for each of `actions`.
fn bind_portal(app: &mut App, actions: &[ShortcutAction], trigger: &str) {
    let listed: Vec<PortalShortcut> = actions
        .iter()
        .map(|action| PortalShortcut {
            action: *action,
            trigger: Some(trigger.to_owned()),
        })
        .collect();
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .system_shortcuts
        .portal
        .state = PortalState::Bound {
        triggers: PortalTriggers::from_listed(&listed),
    };
}

/// A bare push-to-talk key, global, in push-to-talk mode.
fn with_global_ptt_f8(mut app: App) -> App {
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .keybinds
        .custom
        .insert(
            ShortcutAction::PushToTalk,
            vec![KeyCombo {
                key: "F8".to_owned(),
                code: Some("F8".to_owned()),
                global: true,
                ..KeyCombo::default()
            }],
        );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk)),
    );
    app
}

#[test]
fn portal_not_bound_leaves_keys_to_the_window() {
    // The portal runs but delivers nothing until it is bound: the global defaults and a
    // global push-to-talk key still work in the window.
    for state in [
        PortalState::NotSetUp,
        PortalState::Binding,
        PortalState::Declined,
        PortalState::Reconnecting,
        PortalState::Unsupported,
    ] {
        let mut app = with_global_ptt_f8(logged_in());
        std::sync::Arc::make_mut(&mut app.machine).shell.backend =
            Some(BackendStatus::Started(BackendKind::Portal));
        std::sync::Arc::make_mut(&mut app.machine)
            .shell
            .system_shortcuts
            .portal
            .state = state.clone();
        let mut booted = Booted::new(app);
        ctrl_shift_tap(&mut booted, "m", key::Code::KeyM);
        booted.free(named(
            key::Named::F8,
            key::Code::F8,
            Modifiers::empty(),
            true,
        ));
        let actions = booted.actions();
        assert!(
            has(&actions, |action| matches!(
                action,
                UserAction::ToggleSelfMute
            )),
            "{state:?}: {actions:?}"
        );
        assert!(has(&actions, ptt(true)), "{state:?}: {actions:?}");
    }

    // Bound, an action the desktop gave no trigger is still the window's; one it did (a
    // bare key, for a hold) is the portal's.
    let mut app = with_global_ptt_f8(logged_in());
    std::sync::Arc::make_mut(&mut app.machine).shell.backend =
        Some(BackendStatus::Started(BackendKind::Portal));
    bind_portal(&mut app, &[ShortcutAction::PushToTalk], "F8");
    let mut booted = Booted::new(app);
    ctrl_shift_tap(&mut booted, "m", key::Code::KeyM);
    booted.free(named(
        key::Named::F8,
        key::Code::F8,
        Modifiers::empty(),
        true,
    ));
    let actions = booted.actions();
    assert!(
        has(&actions, |action| matches!(
            action,
            UserAction::ToggleSelfMute
        )),
        "{actions:?}"
    );
    assert!(
        !has(&actions, |action| matches!(
            action,
            UserAction::PttKey { .. }
        )),
        "{actions:?}"
    );
}

#[test]
fn voice_page_records_keys_as_the_window_matches_them() {
    use flaxative_ui::screens::settings::voice_video::processing::key_name;
    // One table: the logo key is stored as the DOM's "MetaLeft", as the window matches it.
    assert_eq!(
        key_name(key::Physical::Code(key::Code::SuperLeft)).as_deref(),
        Some("MetaLeft")
    );
    assert_eq!(
        key_name(key::Physical::Code(key::Code::KeyF)).as_deref(),
        Some("KeyF")
    );
}

#[test]
fn only_the_dom_mouse_buttons_bind() {
    use flaxative_ui::keybinds::mouse_button_number;
    assert_eq!(mouse_button_number(mouse::Button::Middle), Some(1));
    assert_eq!(mouse_button_number(mouse::Button::Back), Some(3));
    assert_eq!(mouse_button_number(mouse::Button::Forward), Some(4));
    // winit's own indices are not DOM numbers: a platform's button 3 is not "back".
    for button in [
        mouse::Button::Left,
        mouse::Button::Right,
        mouse::Button::Other(3),
    ] {
        assert_eq!(mouse_button_number(button), None);
    }
}

/// The matcher's key for a DOM code, as `keybinds::raw_code` hashes it (FNV-1a).
fn raw_code(code: &str) -> u32 {
    code.bytes().fold(0x811c_9dc5, |hash: u32, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

/// Spec §12: no key code, name or text in `Debug` output, also while the voice keys hold
/// a key and a mouse button (round 3, finding 1).
#[test]
fn debug_prints_no_held_key() {
    let mut app = logged_in();
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .keybinds
        .custom
        .insert(
            ShortcutAction::ToggleDeafen,
            vec![KeyCombo {
                mouse_button: Some(3),
                global: true,
                ..KeyCombo::default()
            }],
        );
    let mut booted = Booted::new(with_ptt_v(app));
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), true));
    booted.free(Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Back,
    )));
    let actions = booted.actions();
    assert!(has(&actions, ptt(true)), "{actions:?}");
    assert!(
        has(&actions, |action| matches!(
            action,
            UserAction::ToggleSelfDeaf
        )),
        "{actions:?}"
    );
    let raw = raw_code("KeyV");
    let voice_keys = format!("{:?}", booted.daemon.local().voice_keys);
    let local = format!("{:?}", booted.daemon.local());
    for (what, text) in [("VoiceKeys", &voice_keys), ("Local", &local)] {
        for secret in [
            raw.to_string(),
            format!("{raw:x}"),
            format!("{raw:X}"),
            "Some(3)".to_owned(),
            "KeyV".to_owned(),
        ] {
            assert!(!text.contains(&secret), "{what} prints {secret}: {text}");
        }
    }
    assert!(voice_keys.contains("taken: 2"), "{voice_keys}");

    // The window's input message neither: its `then` is a key with its code and text.
    let message = window_input(
        typed("v", key::Code::KeyV, false),
        event::Status::Ignored,
        window::Id::unique(),
    )
    .expect("a key is an input");
    let printed = format!("{message:?}");
    assert!(!printed.contains("KeyV"), "{printed}");
    assert!(!printed.contains("\"v\""), "{printed}");
}

/// The armed set changes while a hold is down: released at once, not on the next input
/// (round 3, finding 3).
#[test]
fn hold_released_when_no_longer_armed() {
    // Push-to-talk held while the transmit mode switches to voice activity.
    let app = with_ptt_v(logged_in());
    let mut booted = Booted::new(app.clone());
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), true));
    assert!(has(&booted.actions(), ptt(true)));
    let mut switched = app;
    user(
        &mut switched,
        UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(
            TransmitMode::VoiceActivity,
        )),
    );
    booted
        .daemon
        .update(UiMessage::Snapshot(flaxative_ui::testing::solo(switched)));
    let actions = booted.actions();
    assert!(has(&actions, ptt(false)), "{actions:?}");
    assert!(
        !booted
            .daemon
            .local()
            .voice_keys
            .is_held(ShortcutAction::PushToTalk)
    );
    // The key going up later does nothing more.
    booted.free(letter("v", key::Code::KeyV, Modifiers::empty(), false));
    assert!(!has(&booted.actions(), ptt(false)));

    // The answer chord held while the ringing call ends.
    let mut app = logged_in();
    call_create(&mut app, &[ADA], &[CHARLIE]);
    let mut booted = Booted::new(app.clone());
    booted.free(named(
        key::Named::Enter,
        key::Code::Enter,
        Modifiers::CTRL,
        true,
    ));
    assert!(has(&booted.actions(), |action| matches!(
        action,
        UserAction::AcceptCall(_)
    )));
    assert!(
        booted
            .daemon
            .local()
            .voice_keys
            .is_held(ShortcutAction::AnswerCall)
    );
    let mut ended = app;
    ended.voice.calls.incoming = None;
    booted
        .daemon
        .update(UiMessage::Snapshot(flaxative_ui::testing::solo(ended)));
    assert!(
        !booted
            .daemon
            .local()
            .voice_keys
            .is_held(ShortcutAction::AnswerCall)
    );
}

/// #919: the window's key events and the keybind table's chords print no key code, key name
/// or typed text, nor do the messages carrying them.
#[test]
fn window_key_events_print_no_key() {
    use flaxative_ui::WindowEvent;
    use flaxative_ui::keybinds::{Chord, Focus, Key};
    let chord = Chord::new(Key::Char('q')).ctrl();
    let events = [
        WindowEvent::Key {
            code: key::Code::KeyQ,
            pressed: true,
            text: Some("secret-typed".to_owned()),
        },
        WindowEvent::Chord {
            chord,
            captured: false,
            code: Some(key::Code::KeyQ),
            text: Some("secret-typed".to_owned()),
        },
        WindowEvent::ChordIn {
            chord,
            captured: true,
            code: Some(key::Code::KeyQ),
            text: Some("secret-typed".to_owned()),
            focus: Focus::Composer,
        },
    ];
    let mut printed: Vec<String> = events
        .iter()
        .flat_map(|event| {
            [
                format!("{event:?}"),
                format!("{:?}", UiMessage::Window(event.clone())),
            ]
        })
        .collect();
    printed.push(format!("{chord:?}"));
    printed.push(format!("{:?}", flaxative_ui::keybinds::table()));
    for text in &printed {
        assert!(!text.contains("KeyQ"), "{text}");
        assert!(!text.contains("secret-typed"), "{text}");
        assert!(!text.contains("'q'"), "{text}");
        assert!(!text.contains("Char"), "{text}");
    }
    // What is not key material still shows.
    assert!(printed[0].contains("pressed: true"), "{}", printed[0]);
    assert!(printed[4].contains("Composer"), "{}", printed[4]);
    assert!(format!("{chord:?}").contains("ctrl: true"));
}
