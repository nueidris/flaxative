//! The screen-share source picker (Screen share plan, Task 26): the "Applications" and
//! "Entire screen" tabs, the cards that start the share at once (or change the running
//! share's source in switch mode), the footer's summary, the gear's stream settings menu,
//! the Wayland state with "Open system picker", and Escape. The store is driven through
//! `App::apply` with the fixtures; the widgets run through iced's widget protocol with the
//! software renderer.

use flaxative_core::voice::LocalPublication;
use flaxative_core::voice::camera::{CameraAction, CameraDeviceInfo, CameraEvent};
use flaxative_core::voice::stream::GoLive;
use flaxative_core::voice::stream::device::{HDCP_HINT, IN_USE_AS_CAMERA, NO_PICTURE};
use flaxative_core::voice::{
    AudioDevice, AudioDevices, AudioEvent, CaptureCapabilities, CaptureCommand, CaptureEvent,
    CaptureSourceInfo, CaptureSources, DeviceId, SourceChoice, SourceKind, StreamingMode,
    TrackSource, VoiceEvent, VoiceSettingChange,
};
use flaxative_core::{App, CoreEvent, Effect, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::screenshare::picker::{
    self, APPLICATIONS, Content, DEVICES, DeviceCard, ENTIRE_SCREEN, OPEN_SYSTEM_PICKER,
    PREVIEWS_DISABLED, PREVIEWS_ENABLED, SELECT, STREAM, Tab,
};
use flaxative_ui::screens::main::screenshare::{self, MenuOrigin, SHARE_CAPTURE_DEVICE};
use flaxative_ui::screens::main::{self, Message};
use flaxative_video::VideoKey;
use fluxer_proto::GatewayEvent;
use iced::keyboard::{self, key};
use iced::{Event, Point, mouse};
use serde_json::Value;

mod common;
mod headless;
use common::{CHARLIE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};
use headless::{Harness, SIZE};

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";

fn capture(app: &mut App, event: CaptureEvent) {
    app.apply(CoreEvent::Capture(event));
}

/// In #Hangout and looking at it; charlie owns "Forked", so he may stream.
fn in_call() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
        .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

fn source(id: &str, kind: SourceKind, title: &str) -> CaptureSourceInfo {
    CaptureSourceInfo {
        id: id.to_owned(),
        kind,
        title: title.to_owned(),
        app_name: None,
        pid: None,
        hints: Default::default(),
    }
}

/// Two screens and two windows, as a backend with an in-app picker lists them.
fn sources() -> CaptureSources {
    CaptureSources {
        sources: vec![
            source("screen-1", SourceKind::Screen, "Screen 1"),
            source("window-7", SourceKind::Window, "Terminal"),
            source("screen-2", SourceKind::Screen, "Screen 2"),
            source("window-9", SourceKind::Window, ""),
        ],
        capabilities: CaptureCapabilities {
            in_app_picker: true,
            window_audio: true,
        },
    }
}

/// In the call with the in-app picker open and the sources listed.
fn picking() -> App {
    let mut app = in_call();
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    capture(&mut app, CaptureEvent::Sources(sources()));
    assert_eq!(
        app.voice.streams.outgoing,
        GoLive::Picking { switch: false }
    );
    app
}

/// Shares the first screen, through to the published video.
fn go_live(app: &mut App) {
    user(app, UserAction::OpenScreenSharePicker { switch: false });
    capture(app, CaptureEvent::Sources(sources()));
    user(
        app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    capture(
        app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
        sid: "TR_my_video".to_owned(),
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(share),
    }));
    assert!(app.voice.streams.outgoing.is_published());
}

/// What the store is told for `message`, through the main screen's update.
fn told(local: &mut Local, app: &App, message: picker::Message) -> Vec<String> {
    main::update(
        local,
        Message::ScreenShare(screenshare::Message::Picker(message)),
        app,
    )
    .into_iter()
    .map(|action| format!("{action:?}"))
    .collect()
}

fn cards(app: &App, local: &Local) -> Vec<(String, String)> {
    let model = picker::model(app, &local.screenshare.picker).expect("the picker is open");
    match model.content {
        Content::Grid(cards) => cards
            .into_iter()
            .map(|card| (card.id, card.title))
            .collect(),
        other => panic!("no cards: {other:?}"),
    }
}

/// Every distinct picker message a left click anywhere over the main screen publishes.
fn picker_clicks(app: &App, local: &Local) -> Vec<screenshare::Message> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut hits: Vec<screenshare::Message> = Vec::new();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the window size is a small positive integer"
    )]
    let (width, height) = (SIZE.width as u16, SIZE.height as u16);
    let clicks = harness.click_each(
        || main::view(&model, &main::RailModel::solo(app), local, app),
        headless::grid((0..width).step_by(10), (0..height).step_by(10)),
        mouse::Button::Left,
    );
    for (_, published) in clicks {
        for message in published {
            let message = match message {
                Message::ScreenShare(screenshare::Message::OpenMenu { origin, .. }) => {
                    screenshare::Message::OpenMenu {
                        origin,
                        anchor: Point::ORIGIN,
                    }
                }
                Message::ScreenShare(message) => message,
                _ => continue,
            };
            if !hits.contains(&message) {
                hits.push(message);
            }
        }
    }
    hits
}

fn select(id: &str) -> screenshare::Message {
    screenshare::Message::Picker(picker::Message::Select(id.to_owned()))
}

#[test]
fn tabs_split_screens_and_windows() {
    let app = picking();
    let mut local = Local::default();

    // "Applications" first: the windows, in the backend's order; a window without a title
    // is an "App window".
    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert_eq!(model.tab, Tab::Applications);
    assert!(!model.switch);
    assert_eq!(
        cards(&app, &local),
        [
            ("window-7".to_owned(), "Terminal".to_owned()),
            ("window-9".to_owned(), "App window".to_owned()),
        ]
    );
    assert_eq!(
        (APPLICATIONS, ENTIRE_SCREEN),
        ("Applications", "Entire screen")
    );

    // "Entire screen": the screens.
    assert!(told(&mut local, &app, picker::Message::Tab(Tab::EntireScreen)).is_empty());
    assert_eq!(
        cards(&app, &local),
        [
            ("screen-1".to_owned(), "Screen 1".to_owned()),
            ("screen-2".to_owned(), "Screen 2".to_owned()),
        ]
    );

    // A backend that lists no window: the original's empty state.
    let mut lonely = app.clone();
    lonely.voice.streams.capture_sources = Some(CaptureSources {
        sources: vec![source("screen-1", SourceKind::Screen, "Screen 1")],
        capabilities: sources().capabilities,
    });
    told(&mut local, &app, picker::Message::Tab(Tab::Applications));
    let model = picker::model(&lonely, &local.screenshare.picker).expect("open");
    assert_eq!(
        model.content,
        Content::Empty {
            title: "No application windows found",
            description: "Open an application window, then try again.",
        }
    );

    // Before the backend answered: nothing to pick yet.
    let mut waiting = in_call();
    user(
        &mut waiting,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let model = picker::model(&waiting, &local.screenshare.picker).expect("open");
    assert_eq!(model.content, Content::Loading);

    // Closed: no picker.
    assert!(picker::model(&in_call(), &local.screenshare.picker).is_none());

    // The tabs are clickable on the main screen.
    let hits = picker_clicks(&app, &local);
    for tab in [Tab::Applications, Tab::EntireScreen] {
        assert!(
            hits.contains(&screenshare::Message::Picker(picker::Message::Tab(tab))),
            "{hits:?}"
        );
    }
}

#[test]
fn card_click_starts_share() {
    let app = picking();
    let mut local = Local::default();

    // Each card of the shown tab is a button that starts sharing its source.
    let hits = picker_clicks(&app, &local);
    assert!(hits.contains(&select("window-7")), "{hits:?}");
    assert!(hits.contains(&select("window-9")), "{hits:?}");
    assert!(!hits.contains(&select("screen-1")), "{hits:?}");
    assert_eq!(
        told(
            &mut local,
            &app,
            picker::Message::Select("window-7".to_owned())
        ),
        [r#"StartScreenShare(Source("window-7"))"#]
    );

    // A click outside the modal, and Escape, close the picker without choosing.
    assert!(
        hits.contains(&screenshare::Message::Picker(picker::Message::Close)),
        "{hits:?}"
    );
    assert_eq!(
        told(&mut local, &app, picker::Message::Close),
        ["CloseScreenSharePicker"]
    );
    let model = main::model(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let escape = Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(key::Named::Escape),
        modified_key: keyboard::Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    });
    let published = harness.event(&mut frame, Point::new(5.0, 5.0), &escape);
    assert_eq!(
        published,
        [Message::ScreenShare(screenshare::Message::Picker(
            picker::Message::Close
        ))]
    );

    // The store takes the choice: the capture starts.
    let mut started = app.clone();
    user(
        &mut started,
        UserAction::StartScreenShare(SourceChoice::Source("window-7".to_owned())),
    );
    assert!(matches!(
        started.voice.streams.outgoing,
        GoLive::Starting { .. }
    ));
    assert!(picker::model(&started, &local.screenshare.picker).is_none());
}

#[test]
fn switch_mode_changes_source() {
    let mut app = in_call();
    go_live(&mut app);
    user(&mut app, UserAction::OpenScreenSharePicker { switch: true });
    capture(&mut app, CaptureEvent::Sources(sources()));
    let mut local = Local::default();

    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert!(model.switch);
    told(&mut local, &app, picker::Message::Tab(Tab::EntireScreen));
    assert_eq!(
        told(
            &mut local,
            &app,
            picker::Message::Select("screen-2".to_owned())
        ),
        [r#"ChangeScreenShareSource(Source("screen-2"))"#]
    );
    // The next opening starts on "Applications" again.
    assert_eq!(local.screenshare.picker.tab, Tab::Applications);

    // The store switches the capture and the share runs on.
    user(
        &mut app,
        UserAction::ChangeScreenShareSource(SourceChoice::Source("screen-2".to_owned())),
    );
    match &app.voice.streams.outgoing {
        GoLive::Live { source, .. } => {
            assert_eq!(*source, SourceChoice::Source("screen-2".to_owned()));
        }
        other => panic!("not live: {other:?}"),
    }
    assert!(picker::model(&app, &local.screenshare.picker).is_none());
}

#[test]
fn wayland_shows_system_picker_state() {
    let mut app = picking();
    // A backend without an in-app picker (Wayland: the ScreenCast portal chooses).
    app.voice.streams.capture_sources = Some(CaptureSources {
        sources: Vec::new(),
        capabilities: CaptureCapabilities {
            in_app_picker: false,
            window_audio: false,
        },
    });
    let mut local = Local::default();

    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert_eq!(
        model.content,
        Content::SystemPicker {
            title: "Choose a window in your system picker",
            description: "Wayland's xdg-desktop-portal owns the picker and shows every window and \
                display together. There is no flag that filters it to windows only. Press \"Open \
                system picker\", then choose a window there to get per-app audio.",
        }
    );
    told(&mut local, &app, picker::Message::Tab(Tab::EntireScreen));
    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert!(matches!(
        model.content,
        Content::SystemPicker {
            title: "Choose a display in your system picker",
            ..
        }
    ));

    // "Open system picker" hands the choice to the portal.
    assert_eq!(OPEN_SYSTEM_PICKER, "Open system picker");
    let hits = picker_clicks(&app, &local);
    assert!(
        hits.contains(&screenshare::Message::Picker(
            picker::Message::OpenSystemPicker
        )),
        "{hits:?}"
    );
    assert_eq!(
        told(&mut local, &app, picker::Message::OpenSystemPicker),
        ["StartScreenShare(SystemPicker)"]
    );
}

#[test]
fn footer_summary_text() {
    let mut app = picking();
    let mut local = Local::default();

    // The defaults: the screen share mode, 720p at 30 FPS for the free tier, the sound of
    // the shared window.
    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert_eq!(
        model.summary.text(),
        "Screen share • Clearer text • 720p • 30 FPS • Shared window"
    );
    // On "Entire screen", the desktop's sound.
    told(&mut local, &app, picker::Message::Tab(Tab::EntireScreen));
    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert_eq!(model.summary.title, "Screen share");
    assert_eq!(
        model.summary.details,
        ["Clearer text", "720p", "30 FPS", "Entire system"]
    );

    // Gaming, without the desktop's sound.
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::StreamingMode(StreamingMode::Gaming)),
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShareDesktopAudio(false)),
    );
    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert_eq!(
        model.summary.text(),
        "Gaming • Smoother video • 720p • 30 FPS"
    );

    // The previews notice.
    assert!(model.previews_enabled);
    assert_eq!(PREVIEWS_ENABLED, "Screen share previews are enabled.");

    // The gear opens the stream settings menu for the shown tab, without "Screen share
    // settings"; its sound checkbox is the desktop's on "Entire screen".
    let hits = picker_clicks(&app, &local);
    assert!(
        hits.contains(&screenshare::Message::OpenMenu {
            origin: MenuOrigin::Picker,
            anchor: Point::ORIGIN,
        }),
        "{hits:?}"
    );
    main::update(
        &mut local,
        Message::ScreenShare(screenshare::Message::OpenMenu {
            origin: MenuOrigin::Picker,
            anchor: Point::new(800.0, 560.0),
        }),
        &app,
    );
    let menu = screenshare::menu(&app, &local.screenshare).expect("the menu");
    assert_eq!(
        menu.labels(),
        [
            "Streaming mode",
            "Gaming",
            "Screen share",
            "Custom",
            "Capture desktop audio",
            "Hide preview thumbnail",
        ]
    );
    let actions: Vec<String> = main::update(
        &mut local,
        Message::ScreenShare(screenshare::Message::CaptureAudio(true)),
        &app,
    )
    .into_iter()
    .map(|action| format!("{action:?}"))
    .collect();
    assert_eq!(
        actions,
        [
            "SetVoiceSetting(ShareDesktopAudio(true))",
            "SetMuteStreamAudio(false)"
        ]
    );
    // On "Applications", the window's sound.
    told(&mut local, &app, picker::Message::Tab(Tab::Applications));
    let menu = screenshare::menu(&app, &local.screenshare).expect("the menu");
    assert!(menu.labels().contains(&"Capture app audio".to_owned()));
}

// ---------------------------------------------------------------------------------------
// Capture card plan, Task 6: the "Devices" tab, the Wayland rows, the "Audio device" submenu.

const CARD: &str = "/dev/v4l/by-id/usb-Acme_Game_Capture_SN42-video-index0";
const WEBCAM: &str = "/dev/v4l/by-id/usb-Acme_Webcam_SN0123456789-video-index0";
const CARD_INPUT: &str = "pipewire:alsa_input.usb-Acme_Game_Capture_SN42-02.analog-stereo";
const MIC_INPUT: &str = "pipewire:alsa_input.usb-Acme_Microphone-00.mono-fallback";

fn device(id: &str) -> DeviceId {
    DeviceId(id.to_owned())
}

/// The cameras as the camera back end lists them (the system default first), the
/// microphone and the card's own input, and the card paired with its input.
fn with_devices(app: &mut App) {
    app.apply(CoreEvent::Camera(CameraEvent::Devices(vec![
        CameraDeviceInfo {
            id: DeviceId::system_default(),
            name: "Default".to_owned(),
        },
        CameraDeviceInfo {
            id: device(CARD),
            name: "Game Capture".to_owned(),
        },
        CameraDeviceInfo {
            id: device(WEBCAM),
            name: "Webcam".to_owned(),
        },
    ])));
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![
            AudioDevice {
                id: DeviceId::system_default(),
                name: "Default".to_owned(),
                is_default: true,
            },
            AudioDevice {
                id: device(MIC_INPUT),
                name: "Microphone".to_owned(),
                is_default: false,
            },
            AudioDevice {
                id: device(CARD_INPUT),
                name: "Game Capture Audio".to_owned(),
                is_default: false,
            },
        ],
        outputs: Vec::new(),
    })));
    capture(
        app,
        CaptureEvent::DevicePairs(vec![(device(CARD), CARD_INPUT.to_owned())]),
    );
}

/// [`picking`] with the cameras and inputs listed.
fn picking_devices() -> App {
    let mut app = picking();
    with_devices(&mut app);
    app
}

fn device_cards(app: &App, local: &Local) -> Vec<DeviceCard> {
    let model = picker::model(app, &local.screenshare.picker).expect("the picker is open");
    match model.content {
        Content::Devices(cards) => cards,
        other => panic!("no device cards: {other:?}"),
    }
}

fn shown(local: &mut Local, app: &App, message: screenshare::Message) -> Vec<String> {
    main::update(local, Message::ScreenShare(message), app)
        .into_iter()
        .map(|action| format!("{action:?}"))
        .collect()
}

#[test]
fn devices_tab_lists_cameras_without_default() {
    let app = picking_devices();
    let mut local = Local::default();

    // A third tab, "Devices"; switching to it lists the cameras again (opening none).
    assert_eq!(DEVICES, "Devices");
    let hits = picker_clicks(&app, &local);
    assert!(
        hits.contains(&screenshare::Message::Picker(picker::Message::Tab(
            Tab::Devices
        ))),
        "{hits:?}"
    );
    assert_eq!(
        told(&mut local, &app, picker::Message::Tab(Tab::Devices)),
        ["Camera(ListDevices)"]
    );
    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert_eq!(model.tab, Tab::Devices);
    assert!(!model.only_devices);
    // The camera's list without "Default", by name, nothing selected.
    let cards = device_cards(&app, &local);
    assert_eq!(
        cards
            .iter()
            .map(|card| (card.name.as_str(), card.selected, card.in_use_as_camera))
            .collect::<Vec<_>>(),
        [("Game Capture", false, false), ("Webcam", false, false)]
    );
    // The standing HDCP hint.
    assert_eq!(model.hint, Some(HDCP_HINT));
    // "Select" on a card, and "Stream" only once one is selected.
    assert_eq!(SELECT, "Select");
    assert_eq!(STREAM, "Stream");
    assert!(!model.can_stream);
    let hits = picker_clicks(&app, &local);
    assert!(
        hits.contains(&screenshare::Message::Picker(
            picker::Message::SelectDevice(device(CARD))
        )),
        "{hits:?}"
    );
    assert!(
        !hits.contains(&screenshare::Message::Picker(picker::Message::StreamDevice)),
        "{hits:?}"
    );

    // No cameras at all: the original's empty state for a desktop.
    let mut empty = picking();
    empty.apply(CoreEvent::Camera(CameraEvent::Devices(Vec::new())));
    let model = picker::model(&empty, &local.screenshare.picker).expect("open");
    assert_eq!(
        model.content,
        Content::Empty {
            title: "No capture devices found",
            description: "Connect a camera or virtual capture device, then try again.",
        }
    );
}

#[test]
fn select_emits_preview_then_stream_emits_start() {
    let mut app = picking_devices();
    let mut local = Local::default();
    told(&mut local, &app, picker::Message::Tab(Tab::Devices));

    // "Select" previews the device; nothing is streamed yet.
    assert_eq!(
        told(
            &mut local,
            &app,
            picker::Message::SelectDevice(device(CARD))
        ),
        [format!("PreviewShareDevice(Some({:?}))", device(CARD))]
    );
    user(&mut app, UserAction::PreviewShareDevice(Some(device(CARD))));
    let cards = device_cards(&app, &local);
    assert!(cards[0].selected && !cards[1].selected);
    assert_eq!(cards[0].key(), VideoKey::DevicePreview);
    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert!(model.can_stream);
    // The preview's "no picture" notice.
    assert!(!model.no_picture);
    capture(&mut app, CaptureEvent::Stalled);
    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert!(model.no_picture);
    assert_eq!(
        NO_PICTURE,
        "No picture from this device. Check that the source is on and that HDCP is off."
    );
    capture(&mut app, CaptureEvent::Resumed);

    // "Stream" is a button of the footer now, and starts the share of the selected device.
    let hits = picker_clicks(&app, &local);
    assert!(
        hits.contains(&screenshare::Message::Picker(picker::Message::StreamDevice)),
        "{hits:?}"
    );
    assert_eq!(
        told(&mut local, &app, picker::Message::StreamDevice),
        [format!(
            "{:?}",
            UserAction::StartScreenShare(SourceChoice::Device(device(CARD)))
        )]
    );
    assert_eq!(local.screenshare.picker.tab, Tab::Applications);

    // In the switch picker, "Stream" changes the running share's source.
    let mut live = in_call();
    go_live(&mut live);
    with_devices(&mut live);
    user(
        &mut live,
        UserAction::OpenScreenSharePicker { switch: true },
    );
    capture(&mut live, CaptureEvent::Sources(sources()));
    told(&mut local, &live, picker::Message::Tab(Tab::Devices));
    user(
        &mut live,
        UserAction::PreviewShareDevice(Some(device(CARD))),
    );
    assert_eq!(
        told(&mut local, &live, picker::Message::StreamDevice),
        [format!(
            "{:?}",
            UserAction::ChangeScreenShareSource(SourceChoice::Device(device(CARD)))
        )]
    );
}

#[test]
fn leaving_the_tab_emits_preview_none() {
    let mut app = picking_devices();
    let mut local = Local::default();
    told(&mut local, &app, picker::Message::Tab(Tab::Devices));
    user(&mut app, UserAction::PreviewShareDevice(Some(device(CARD))));

    // Another tab closes the device before anything else.
    assert_eq!(
        told(&mut local, &app, picker::Message::Tab(Tab::EntireScreen)),
        ["PreviewShareDevice(None)"]
    );
    // A tab that is not the Devices tab tells nothing.
    assert!(told(&mut local, &app, picker::Message::Tab(Tab::Applications)).is_empty());
    // Closing the picker: the store closes the preview with it.
    told(&mut local, &app, picker::Message::Tab(Tab::Devices));
    assert_eq!(
        told(&mut local, &app, picker::Message::Close),
        ["CloseScreenSharePicker"]
    );
    let effects = app.apply(CoreEvent::User(UserAction::CloseScreenSharePicker));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Capture(CaptureCommand::PreviewDevice(None)))),
        "{effects:?}"
    );
}

#[test]
fn device_in_use_card_is_disabled() {
    let mut app = picking_devices();
    let mut local = Local::default();
    // The webcam is the camera.
    user(
        &mut app,
        UserAction::Camera(CameraAction::SelectDevice(device(WEBCAM))),
    );
    user(&mut app, UserAction::Camera(CameraAction::Toggle));
    told(&mut local, &app, picker::Message::Tab(Tab::Devices));

    let cards = device_cards(&app, &local);
    assert_eq!(
        cards
            .iter()
            .map(|card| (card.name.as_str(), card.in_use_as_camera))
            .collect::<Vec<_>>(),
        [("Game Capture", false), ("Webcam", true)]
    );
    assert_eq!(IN_USE_AS_CAMERA, "In use as your camera");
    // Its card is not a button; selecting it anyway tells the store nothing.
    let hits = picker_clicks(&app, &local);
    assert!(
        !hits.contains(&screenshare::Message::Picker(
            picker::Message::SelectDevice(device(WEBCAM))
        )),
        "{hits:?}"
    );
    assert!(
        hits.contains(&screenshare::Message::Picker(
            picker::Message::SelectDevice(device(CARD))
        )),
        "{hits:?}"
    );
    assert!(
        told(
            &mut local,
            &app,
            picker::Message::SelectDevice(device(WEBCAM))
        )
        .is_empty()
    );
}

/// [`in_call`] on a desktop without the in-app picker (Wayland: the portal chooses), once
/// the backend said so.
fn wayland_call() -> App {
    let mut app = in_call();
    capture(
        &mut app,
        CaptureEvent::Sources(CaptureSources {
            sources: Vec::new(),
            capabilities: CaptureCapabilities {
                in_app_picker: false,
                window_audio: false,
            },
        }),
    );
    with_devices(&mut app);
    app
}

#[test]
fn wayland_rows_open_devices_only_modal() {
    let mut app = wayland_call();
    let mut local = Local::default();
    assert_eq!(SHARE_CAPTURE_DEVICE, "Share a capture device…");

    // Not sharing: the control bar's menu has the row.
    shown(
        &mut local,
        &app,
        screenshare::Message::OpenMenu {
            origin: MenuOrigin::ControlBar,
            anchor: Point::new(600.0, 400.0),
        },
    );
    let menu = screenshare::menu(&app, &local.screenshare).expect("the menu");
    assert_eq!(menu.labels()[0], SHARE_CAPTURE_DEVICE);
    assert_eq!(
        shown(&mut local, &app, screenshare::Message::OpenDevicePicker),
        ["OpenDevicePicker { switch: false }"]
    );
    assert!(local.screenshare.menu.is_none());

    // The store opens the picker with only the Devices: no tabs, the Wayland copy when empty.
    user(&mut app, UserAction::OpenDevicePicker { switch: false });
    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert!(model.only_devices);
    assert_eq!(model.tab, Tab::Devices);
    assert_eq!(device_cards(&app, &local).len(), 2);
    let hits = picker_clicks(&app, &local);
    assert!(
        !hits
            .iter()
            .any(|hit| matches!(hit, screenshare::Message::Picker(picker::Message::Tab(_)))),
        "{hits:?}"
    );
    let mut empty = app.clone();
    empty.apply(CoreEvent::Camera(CameraEvent::Devices(Vec::new())));
    let model = picker::model(&empty, &local.screenshare.picker).expect("open");
    assert!(matches!(
        model.content,
        Content::Empty {
            title: "No cameras or virtual devices found",
            ..
        }
    ));

    // Sharing: the active-share menu has the row after "Change stream", and it switches.
    let mut live = wayland_call();
    user(
        &mut live,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    capture(
        &mut live,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    let share = live.voice.streams.own_share().expect("publishing");
    live.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
        sid: "TR_my_video".to_owned(),
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(share),
    }));
    assert!(live.voice.streams.outgoing.is_published());
    shown(
        &mut local,
        &live,
        screenshare::Message::OpenMenu {
            origin: MenuOrigin::ControlBar,
            anchor: Point::new(600.0, 400.0),
        },
    );
    let labels = screenshare::menu(&live, &local.screenshare)
        .expect("the menu")
        .labels();
    assert_eq!(
        labels[..3],
        ["Stop streaming", "Change stream", SHARE_CAPTURE_DEVICE]
    );
    assert_eq!(
        shown(&mut local, &live, screenshare::Message::OpenDevicePicker),
        ["OpenDevicePicker { switch: true }"]
    );

    // With the in-app picker, no row: the Devices are a tab.
    let app = picking_devices();
    shown(
        &mut local,
        &app,
        screenshare::Message::OpenMenu {
            origin: MenuOrigin::ControlBar,
            anchor: Point::new(600.0, 400.0),
        },
    );
    let menu = screenshare::menu(&app, &local.screenshare);
    assert!(menu.is_none_or(|menu| !menu.labels().contains(&SHARE_CAPTURE_DEVICE.to_owned())));
}

#[test]
fn device_routes_require_backend_support_and_allow_return_to_pairing() {
    let mut app = picking_devices();
    let mut local = Local::default();
    told(&mut local, &app, picker::Message::Tab(Tab::Devices));
    shown(
        &mut local,
        &app,
        screenshare::Message::OpenMenu {
            origin: MenuOrigin::Picker,
            anchor: Point::new(800.0, 560.0),
        },
    );
    let labels = |app: &App, local: &Local| {
        screenshare::menu(app, &local.screenshare)
            .expect("menu")
            .labels()
    };
    capture(&mut app, CaptureEvent::AudioTargets(None));
    assert!(!labels(&app, &local).contains(&"Entire system audio".to_owned()));
    capture(&mut app, CaptureEvent::AudioTargets(Some(Vec::new())));
    assert!(labels(&app, &local).contains(&"Entire system audio".to_owned()));
    assert_eq!(
        shown(
            &mut local,
            &app,
            screenshare::Message::PickDeviceSystemAudio
        ),
        ["SetVoiceSetting(DeviceAudioMode(System))"]
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::DeviceAudioMode(
            flaxative_core::voice::DeviceShareAudioMode::System,
        )),
    );
    assert_eq!(
        shown(
            &mut local,
            &app,
            screenshare::Message::DeviceAudioInput(None)
        ),
        ["SetVoiceSetting(DeviceAudioInput(None))"]
    );
}

#[test]
fn audio_device_submenu_emits_setting_changes() {
    let mut app = picking_devices();
    let mut local = Local::default();
    told(&mut local, &app, picker::Message::Tab(Tab::Devices));
    shown(
        &mut local,
        &app,
        screenshare::Message::OpenMenu {
            origin: MenuOrigin::Picker,
            anchor: Point::new(800.0, 560.0),
        },
    );
    // The device context: no "Screen share" mode, "Capture device audio", then "Audio
    // device" with "Device audio only", every input but the default, and "Listen to this
    // device".
    let labels = screenshare::menu(&app, &local.screenshare)
        .expect("the menu")
        .labels();
    assert_eq!(
        labels,
        [
            "Streaming mode",
            "Gaming",
            "Custom",
            "Capture device audio",
            "Audio device",
            "Device audio only",
            "Microphone",
            "Game Capture Audio",
            "Listen to this device",
            "Hide preview thumbnail",
        ]
    );
    let menu = screenshare::menu(&app, &local.screenshare).expect("the menu");
    let submenu = menu
        .entries
        .iter()
        .find_map(|entry| match entry {
            screenshare::Entry::Submenu { label, entries } if label == "Audio device" => {
                Some(entries.clone())
            }
            _ => None,
        })
        .expect("the submenu");
    // "Device audio only" is chosen by default, with its subtext; the monitor is off.
    assert!(submenu.iter().any(|entry| matches!(
        entry,
        screenshare::Entry::HintedRadio {
            label: "Device audio only",
            hint: "Silent when the capture device has no audio input of its own",
            selected: true,
            ..
        }
    )));
    assert!(submenu.iter().any(|entry| matches!(
        entry,
        screenshare::Entry::HintedToggle {
            label: "Listen to this device",
            hint: "Use headphones, or your microphone will pick it up.",
            checked: false,
            ..
        }
    )));

    // Picking an input, "Device audio only", the monitor and the switch.
    assert_eq!(
        shown(
            &mut local,
            &app,
            screenshare::Message::DeviceAudioInput(Some(MIC_INPUT.to_owned()))
        ),
        [format!(
            "SetVoiceSetting(DeviceAudioInput(Some({MIC_INPUT:?})))"
        )]
    );
    // "Device audio only" while it is chosen already: nothing.
    assert!(
        shown(
            &mut local,
            &app,
            screenshare::Message::DeviceAudioInput(None)
        )
        .is_empty()
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::DeviceAudioInput(Some(
            MIC_INPUT.to_owned(),
        ))),
    );
    assert_eq!(
        shown(
            &mut local,
            &app,
            screenshare::Message::DeviceAudioInput(None)
        ),
        ["SetVoiceSetting(DeviceAudioInput(None))"]
    );
    assert_eq!(
        shown(
            &mut local,
            &app,
            screenshare::Message::DeviceAudioMonitor(true)
        ),
        ["SetVoiceSetting(DeviceAudioMonitor(true))"]
    );
    assert_eq!(
        shown(&mut local, &app, screenshare::Message::CaptureAudio(false)),
        [
            "SetVoiceSetting(ShareDeviceAudio(false))",
            "SetMuteStreamAudio(true)"
        ]
    );
    // Without the device's sound, no "Audio device".
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShareDeviceAudio(false)),
    );
    let labels = screenshare::menu(&app, &local.screenshare)
        .expect("the menu")
        .labels();
    assert!(!labels.contains(&"Audio device".to_owned()), "{labels:?}");
}

#[test]
fn summary_strings_per_audio_state() {
    let mut app = picking_devices();
    let mut local = Local::default();
    told(&mut local, &app, picker::Message::Tab(Tab::Devices));
    let summary = |app: &App, local: &Local| {
        picker::model(app, &local.screenshare.picker)
            .expect("open")
            .summary
            .text()
    };

    // The device context: "Screen share" counts as "Gaming"; nothing selected yet.
    assert_eq!(
        summary(&app, &local),
        "Gaming • Smoother video • 720p • 30 FPS • Device audio only"
    );
    // The card, paired with its input.
    user(&mut app, UserAction::PreviewShareDevice(Some(device(CARD))));
    assert_eq!(
        summary(&app, &local),
        "Gaming • Smoother video • 720p • 30 FPS • Device audio (Game Capture Audio)"
    );
    // The device delivers fewer frames than asked: its rate.
    capture(
        &mut app,
        CaptureEvent::DeviceMode {
            width: 1280,
            height: 720,
            fps: 25,
        },
    );
    assert_eq!(
        summary(&app, &local),
        "Gaming • Smoother video • 720p • 25 FPS • Device audio (Game Capture Audio)"
    );
    // The webcam has no input of its own.
    user(
        &mut app,
        UserAction::PreviewShareDevice(Some(device(WEBCAM))),
    );
    assert_eq!(
        summary(&app, &local),
        "Gaming • Smoother video • 720p • 30 FPS • No audio from this device"
    );
    // An input chosen in "Audio device".
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::DeviceAudioInput(Some(
            MIC_INPUT.to_owned(),
        ))),
    );
    assert_eq!(
        summary(&app, &local),
        "Gaming • Smoother video • 720p • 30 FPS • Microphone (Microphone)"
    );
    // "Capture device audio" off.
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShareDeviceAudio(false)),
    );
    assert_eq!(
        summary(&app, &local),
        "Gaming • Smoother video • 720p • 30 FPS • Audio muted"
    );
}

/// #238: the previews notice reads the privacy switch that stops preview uploads, and its
/// "Disable" turns that switch on; the notice then says previews are disabled, without the
/// button.
#[test]
fn previews_notice_follows_the_privacy_switch() {
    let mut app = picking();
    let mut local = Local::default();
    let model = picker::model(&app, &local.screenshare.picker).expect("open");
    assert!(model.previews_enabled);
    assert!(
        picker_clicks(&app, &local).contains(&screenshare::Message::Picker(
            picker::Message::DisablePreviews
        ))
    );

    let told = told(&mut local, &app, picker::Message::DisablePreviews);
    assert_eq!(
        told,
        ["SetVoiceSetting(DisableStreamPreviews(true))"],
        "the store is told to turn previews off"
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::DisableStreamPreviews(true)),
    );
    assert!(app.machine.voice.settings.disable_stream_previews);
    let model = picker::model(&app, &local.screenshare.picker).expect("still open");
    assert!(!model.previews_enabled);
    assert_eq!(PREVIEWS_DISABLED, "Screen share previews are disabled.");
    assert!(
        !picker_clicks(&app, &local).contains(&screenshare::Message::Picker(
            picker::Message::DisablePreviews
        )),
        "no \"Disable\" once previews are off"
    );
}
