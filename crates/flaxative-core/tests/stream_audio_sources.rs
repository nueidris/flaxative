//! Linux stream audio sources (Text chat plan, Task 50; audio spec §1, §3.3, §4): the node →
//! menu item mapping (`LinuxAudioSourceRules.ts`), the summary
//! (`ScreenShareAudioSummary.ts`), the picks of `AudioSourcePickerLinux.tsx`, the seven
//! "Audio settings" flags, the listing round trip and the stream audio rule of a screen
//! share, driven through `App::apply` where the store is involved.

use flaxative_core::voice::LocalPublication;
use std::collections::BTreeMap;

use flaxative_core::voice::stream::audio_sources::{
    AudioReason, AudioSourceFilter, AudioSourceItem, AudioSummary, AudioTarget, audio_summary,
    device_audio, device_include_sources, display_name, items_for_node, menu_items,
    pick_device_system, pick_none, pick_system, routable_patterns, toggle_device_exclude,
    toggle_device_include, toggle_exclude, toggle_include,
};
use flaxative_core::voice::stream::{AudioTargets, GoLive};
use flaxative_core::voice::{
    AppMatch, AudioMode, AudioNode, AudioRule, AudioSourceMatch, CaptureCapabilities,
    CaptureCommand, CaptureEvent, CaptureSourceInfo, CaptureSources, DeviceShareAudioMode,
    LinuxAudioCapture, LinuxAudioCaptureChange, ScreenShareAudioSourceMode, SourceChoice,
    SourceKind, StoredValue, TrackSource, VideoSettings, VoiceCommand, VoiceConnection, VoiceEvent,
    VoiceSettingChange, VoiceSettings, WindowShareAudioMode,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

// ---------------------------------------------------------------------------------------
// Helpers

fn props(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

fn node(pairs: &[(&str, &str)]) -> AudioNode {
    AudioNode(props(pairs))
}

fn pattern(pairs: &[(&str, &str)]) -> AudioSourceMatch {
    AudioSourceMatch(props(pairs))
}

fn item(name: &str, pairs: &[(&str, &str)]) -> AudioSourceItem {
    AudioSourceItem {
        name: name.to_owned(),
        pattern: pattern(pairs),
    }
}

const PLAIN: AudioSourceFilter = AudioSourceFilter {
    granular: false,
    device_select: false,
    ignore_virtual: false,
};
const GRANULAR: AudioSourceFilter = AudioSourceFilter {
    granular: true,
    device_select: false,
    ignore_virtual: false,
};
const DEVICES: AudioSourceFilter = AudioSourceFilter {
    granular: false,
    device_select: true,
    ignore_virtual: false,
};

fn firefox() -> AudioNode {
    node(&[
        ("media.class", "Stream/Output/Audio"),
        ("application.name", "Firefox"),
        ("application.process.binary", "firefox"),
        ("application.process.id", "4242"),
        ("media.name", "YouTube"),
        ("node.name", "Firefox"),
        ("object.serial", "88"),
    ])
}

fn speakers() -> AudioNode {
    node(&[
        ("media.class", "Audio/Sink"),
        ("node.name", "alsa_output.pci-0000_00_1f.3.analog-stereo"),
        ("node.description", "Speakers"),
        ("object.serial", "41"),
        ("device.id", "52"),
    ])
}

const SPEAKERS_TARGET: &str = "41\nalsa_output.pci-0000_00_1f.3.analog-stereo";

fn video_with(changes: &[VoiceSettingChange]) -> VideoSettings {
    let mut app = new_app();
    for change in changes {
        app.apply(CoreEvent::User(UserAction::SetVoiceSetting(change.clone())));
    }
    app.machine.voice.settings.video.clone()
}

// Store helpers (as `stream_golive.rs`).

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const MINE: &str = "amber-kestrel";

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn capture(app: &mut App, event: CaptureEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Capture(event))
}

fn setting(app: &mut App, change: VoiceSettingChange) -> Vec<Effect> {
    user(app, UserAction::SetVoiceSetting(change))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn logged_in_app() -> App {
    let mut app = new_app();
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// Logged in and connected to "Hangout" (Charlie owns "Forked", so it may stream).
fn connected_app() -> App {
    let mut app = logged_in_app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
            "mute": false, "deaf": false, "self_mute": false, "self_deaf": false,
            "self_video": false, "self_stream": false,
        }),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    app
}

fn sources() -> CaptureSources {
    CaptureSources {
        sources: vec![
            CaptureSourceInfo {
                id: "screen-1".to_owned(),
                kind: SourceKind::Screen,
                title: "Screen 1".to_owned(),
                app_name: None,
                pid: None,
                hints: Default::default(),
            },
            CaptureSourceInfo {
                id: "window-2".to_owned(),
                kind: SourceKind::Window,
                title: "Editor".to_owned(),
                app_name: Some("editor".to_owned()),
                pid: Some(4242),
                hints: Default::default(),
            },
        ],
        capabilities: CaptureCapabilities {
            in_app_picker: true,
            window_audio: true,
        },
    }
}

fn captures(effects: &[Effect]) -> Vec<CaptureCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Capture(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

/// The audio rule of the `Start` the effects carry.
fn started_rule(effects: &[Effect]) -> Option<AudioRule> {
    match captures(effects).as_slice() {
        [CaptureCommand::Start { audio, .. }] => audio.clone(),
        other => panic!("expected one capture start, got {other:#?}"),
    }
}

/// Starts sharing `source`; returns the start's effects.
fn start(app: &mut App, source: &str) -> Vec<Effect> {
    capture(app, CaptureEvent::Sources(sources()));
    user(app, UserAction::OpenScreenSharePicker { switch: false });
    user(
        app,
        UserAction::StartScreenShare(SourceChoice::Source(source.to_owned())),
    )
}

/// The screen is shared and published.
fn live_app() -> App {
    let mut app = connected_app();
    start(&mut app, "screen-1");
    capture(
        &mut app,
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
    assert!(matches!(app.voice.streams.outgoing, GoLive::Live { .. }));
    app
}

fn system_rule(capture: &LinuxAudioCapture, exclude: Vec<BTreeMap<String, String>>) -> AudioRule {
    AudioRule {
        mode: AudioMode::System,
        only_speakers: capture.only_speakers,
        only_default_speakers: capture.only_default_speakers,
        ignore_devices: capture.ignore_devices,
        ignore_input_media: capture.ignore_input_media,
        ignore_virtual: capture.ignore_virtual,
        exclude,
    }
}

// ---------------------------------------------------------------------------------------
// Node → menu items (`mapLinuxAudioNodeToItems`)

#[test]
fn playback_stream_maps_to_application_name_item() {
    assert_eq!(
        items_for_node(&firefox(), PLAIN),
        vec![item("Firefox", &[("application.name", "Firefox")])]
    );
    // No class at all is taken as a playback stream too.
    assert_eq!(
        items_for_node(&node(&[("application.name", "mpv")]), PLAIN),
        vec![item("mpv", &[("application.name", "mpv")])]
    );
    // A stream without an application name offers nothing without granular selection.
    assert!(
        items_for_node(
            &node(&[
                ("media.class", "Stream/Output/Audio"),
                ("node.name", "speech-dispatcher"),
            ]),
            PLAIN,
        )
        .is_empty()
    );
    // A capture stream is not a source.
    assert!(
        items_for_node(
            &node(&[
                ("media.class", "Stream/Input/Audio"),
                ("application.name", "OBS"),
            ]),
            PLAIN,
        )
        .is_empty()
    );
    // A playback stream belonging to a device (`device.id`) only with device selection.
    let device_stream = node(&[
        ("media.class", "Stream/Output/Audio"),
        ("application.name", "Loopback"),
        ("device.id", "7"),
    ]);
    assert!(items_for_node(&device_stream, PLAIN).is_empty());
    assert_eq!(
        items_for_node(&device_stream, DEVICES),
        vec![item("Loopback", &[("application.name", "Loopback")])]
    );
}

#[test]
fn granular_adds_pid_media_name_and_class_items() {
    assert_eq!(
        items_for_node(&firefox(), GRANULAR),
        vec![
            item("Firefox", &[("application.name", "Firefox")]),
            item(
                "Firefox (4242)",
                &[
                    ("application.name", "Firefox"),
                    ("application.process.id", "4242"),
                    ("fluxer.display.preserveVolatileIdentity", "true"),
                ],
            ),
            item(
                "Firefox [YouTube]",
                &[("application.name", "Firefox"), ("media.name", "YouTube")],
            ),
            item(
                "Firefox [Stream/Output/Audio]",
                &[
                    ("application.name", "Firefox"),
                    ("media.class", "Stream/Output/Audio"),
                ],
            ),
        ]
    );
    // `pipewire.sec.pid` stands in for a missing process id.
    let items = items_for_node(
        &node(&[("application.name", "mpv"), ("pipewire.sec.pid", "99")]),
        GRANULAR,
    );
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].name, "mpv (99)");
    assert_eq!(
        items[1].pattern.0.get("application.process.id"),
        Some(&"99".to_owned())
    );
}

#[test]
fn granular_without_app_name_uses_node_name_and_binary() {
    let items = items_for_node(
        &node(&[
            ("media.class", "Stream/Output/Audio"),
            ("node.name", "speech-dispatcher-espeak"),
            ("node.description", "Speech"),
            ("application.process.binary", "sd_espeak"),
        ]),
        GRANULAR,
    );
    assert_eq!(
        items,
        vec![
            item("Speech", &[("node.name", "speech-dispatcher-espeak")]),
            item("Speech", &[("application.process.binary", "sd_espeak")]),
            item(
                "Speech [Stream/Output/Audio]",
                &[
                    ("node.name", "speech-dispatcher-espeak"),
                    ("media.class", "Stream/Output/Audio"),
                ],
            ),
        ]
    );
}

#[test]
fn device_select_offers_sinks_as_target_patterns() {
    assert_eq!(
        items_for_node(&speakers(), DEVICES),
        vec![item(
            "Speakers",
            &[
                ("fluxer.target.objects", SPEAKERS_TARGET),
                ("fluxer.display.name", "Speakers"),
            ],
        )]
    );
    // Without a description, the nick, then the node name; serial and name not repeated.
    let items = items_for_node(
        &node(&[
            ("media.class", "Audio/Sink"),
            ("node.name", "bluez"),
            ("object.serial", "bluez"),
        ]),
        DEVICES,
    );
    assert_eq!(
        items,
        vec![item(
            "bluez",
            &[
                ("fluxer.target.objects", "bluez"),
                ("fluxer.display.name", "bluez"),
            ],
        )]
    );
}

#[test]
fn sinks_hidden_without_device_select() {
    assert!(items_for_node(&speakers(), PLAIN).is_empty());
    assert!(items_for_node(&speakers(), GRANULAR).is_empty());
    // Sources and other device classes are never offered.
    assert!(
        items_for_node(
            &node(&[("media.class", "Audio/Source"), ("node.name", "mic")]),
            DEVICES,
        )
        .is_empty()
    );
}

#[test]
fn ignore_virtual_hides_virtual_nodes() {
    let virtual_stream = node(&[
        ("media.class", "Stream/Output/Audio"),
        ("application.name", "Loopback"),
        ("node.virtual", "true"),
    ]);
    assert_eq!(items_for_node(&virtual_stream, PLAIN).len(), 1);
    let filter = AudioSourceFilter {
        ignore_virtual: true,
        ..PLAIN
    };
    assert!(items_for_node(&virtual_stream, filter).is_empty());
    assert_eq!(items_for_node(&firefox(), filter).len(), 1);
}

#[test]
fn video_and_midi_nodes_are_skipped() {
    for class in ["Video/Source", "Stream/Output/Video", "Midi/Bridge"] {
        let n = node(&[("media.class", class), ("application.name", "x")]);
        for filter in [PLAIN, GRANULAR, DEVICES] {
            assert!(items_for_node(&n, filter).is_empty(), "{class}");
        }
    }
}

#[test]
fn selected_patterns_not_listed_stay_in_the_menu() {
    let gone_app = pattern(&[("application.name", "Spotify")]);
    let gone_sink = pattern(&[
        ("fluxer.target.objects", "9\nhdmi"),
        ("fluxer.display.name", "HDMI"),
    ]);
    let nameless = pattern(&[("application.process.binary", "sd_espeak")]);
    let listed = pattern(&[("application.name", "Firefox")]);
    let items = menu_items(
        &[firefox()],
        PLAIN,
        &[
            listed.clone(),
            gone_app.clone(),
            gone_sink.clone(),
            nameless.clone(),
        ],
    );
    assert_eq!(
        items,
        vec![
            AudioSourceItem {
                name: "Firefox".to_owned(),
                pattern: listed,
            },
            AudioSourceItem {
                name: "Spotify".to_owned(),
                pattern: gone_app,
            },
            AudioSourceItem {
                name: "HDMI".to_owned(),
                pattern: gone_sink,
            },
            AudioSourceItem {
                name: r#"{"application.process.binary":"sd_espeak"}"#.to_owned(),
                pattern: nameless,
            },
        ]
    );
    assert_eq!(
        display_name(&pattern(&[("node.name", "n")])).as_deref(),
        Some("n")
    );
    assert_eq!(
        display_name(&pattern(&[
            ("application.name", "a"),
            ("fluxer.display.name", "d"),
        ]))
        .as_deref(),
        Some("a")
    );
    assert_eq!(display_name(&pattern(&[("media.name", "m")])), None);
}

#[test]
fn menu_items_are_unique() {
    // Two Firefox streams give one item.
    let second = node(&[
        ("media.class", "Stream/Output/Audio"),
        ("application.name", "Firefox"),
        ("object.serial", "89"),
    ]);
    let items = menu_items(&[firefox(), second, speakers()], DEVICES, &[]);
    assert_eq!(
        items,
        vec![
            item("Firefox", &[("application.name", "Firefox")]),
            item(
                "Speakers",
                &[
                    ("fluxer.target.objects", SPEAKERS_TARGET),
                    ("fluxer.display.name", "Speakers"),
                ],
            ),
        ]
    );
    // A second stream of the same application under the same name is one item.
    let renamed = node(&[
        ("media.class", "Stream/Output/Audio"),
        ("application.name", "Firefox"),
    ]);
    assert_eq!(menu_items(&[firefox(), renamed], PLAIN, &[]).len(), 1);
}

// ---------------------------------------------------------------------------------------
// Patterns for the routing rule (`toNativeLinuxAudioPatterns`)

#[test]
fn routable_patterns_drop_display_and_volatile_keys() {
    let patterns = routable_patterns(&[
        pattern(&[
            ("application.name", "Firefox"),
            ("application.process.id", "4242"),
            ("pipewire.sec.pid", "4242"),
            ("client.id", "77"),
            ("object.serial", "88"),
            ("media.name", "YouTube"),
        ]),
        pattern(&[
            ("fluxer.target.objects", SPEAKERS_TARGET),
            ("fluxer.display.name", "Speakers"),
            ("object.serial", "41"),
        ]),
        // Only display keys: nothing to route.
        pattern(&[("fluxer.display.name", "Ghost")]),
        // No application name: the volatile keys stay.
        pattern(&[("node.name", "n"), ("object.serial", "3")]),
    ]);
    assert_eq!(
        patterns,
        vec![
            props(&[("application.name", "Firefox"), ("media.name", "YouTube")]),
            props(&[
                ("fluxer.target.objects", SPEAKERS_TARGET),
                ("object.serial", "41"),
            ]),
            props(&[("node.name", "n"), ("object.serial", "3")]),
        ]
    );
}

#[test]
fn preserve_flag_keeps_the_pid() {
    let granular = items_for_node(&firefox(), GRANULAR);
    let with_pid = &granular[1].pattern;
    assert_eq!(
        routable_patterns(std::slice::from_ref(with_pid)),
        vec![props(&[
            ("application.name", "Firefox"),
            ("application.process.id", "4242"),
        ])]
    );
}

// ---------------------------------------------------------------------------------------
// Summary (`ScreenShareAudioSummary.ts`) and picks (`AudioSourcePickerLinux.tsx`)

#[test]
fn summary_labels_match_the_original() {
    use ScreenShareAudioSourceMode as Mode;
    let firefox = pattern(&[("application.name", "Firefox")]);
    let mpv = pattern(&[("application.name", "mpv")]);
    let nameless = pattern(&[("media.class", "Stream/Output/Audio")]);
    let ghost = pattern(&[("fluxer.display.name", "Ghost")]);

    let cases: Vec<(Mode, Vec<AudioSourceMatch>, AudioSummary, &str)> = vec![
        (
            Mode::None,
            vec![firefox.clone()],
            AudioSummary::NoAudio,
            "No audio",
        ),
        (
            Mode::System,
            vec![],
            AudioSummary::EntireSystem,
            "Entire system",
        ),
        (
            Mode::System,
            vec![firefox.clone()],
            AudioSummary::EntireSystem,
            "Entire system",
        ),
        (
            Mode::Specific,
            vec![],
            AudioSummary::EntireSystem,
            "Entire system",
        ),
        (
            Mode::Specific,
            vec![ghost.clone()],
            AudioSummary::EntireSystem,
            "Entire system",
        ),
        (
            Mode::Specific,
            vec![firefox.clone(), ghost],
            AudioSummary::Source("Firefox".to_owned()),
            "Firefox",
        ),
        (
            Mode::Specific,
            vec![nameless],
            AudioSummary::Custom,
            "Custom",
        ),
        (
            Mode::Specific,
            vec![firefox, mpv],
            AudioSummary::Apps(2),
            "2 apps",
        ),
    ];
    for (mode, include, summary, label) in cases {
        let video = video_with(&[
            VoiceSettingChange::AudioIncludeSources(include.clone()),
            VoiceSettingChange::AudioSourceMode(mode),
        ]);
        assert_eq!(audio_summary(&video), summary, "{mode:?} {include:?}");
        assert_eq!(summary.label(), label);
    }
    assert_eq!(AudioSummary::Apps(1).label(), "1 app");
}

#[test]
fn toggle_include_switches_mode_specific_then_system() {
    let firefox = pattern(&[("application.name", "Firefox")]);
    let mpv = pattern(&[("application.name", "mpv")]);
    let video = VideoSettings::default();

    let changes = toggle_include(&video, &firefox);
    assert_eq!(
        changes,
        vec![
            VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::Specific),
            VoiceSettingChange::AudioIncludeSources(vec![firefox.clone()]),
        ]
    );
    let video = video_with(&changes);
    let video = video_with(&[changes.clone(), toggle_include(&video, &mpv)].concat());
    assert_eq!(
        video.audio_include_sources,
        vec![firefox.clone(), mpv.clone()]
    );
    assert_eq!(
        video.audio_source_mode,
        ScreenShareAudioSourceMode::Specific
    );

    // Unchecking keeps "specific" while one is left, "system" after the last.
    let changes = toggle_include(&video, &firefox);
    assert_eq!(
        changes,
        vec![
            VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::Specific),
            VoiceSettingChange::AudioIncludeSources(vec![mpv.clone()]),
        ]
    );
    let video = video_with(&[
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::Specific),
        VoiceSettingChange::AudioIncludeSources(vec![mpv.clone()]),
    ]);
    assert_eq!(
        toggle_include(&video, &mpv),
        vec![
            VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::System),
            VoiceSettingChange::AudioIncludeSources(vec![]),
        ]
    );

    assert_eq!(
        pick_system(),
        vec![
            VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::System),
            VoiceSettingChange::AudioIncludeSources(vec![]),
        ]
    );
    assert_eq!(
        pick_none(),
        vec![
            VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::None),
            VoiceSettingChange::AudioIncludeSources(vec![]),
        ]
    );
}

#[test]
fn toggle_exclude_only_changes_the_exclude_list() {
    let firefox = pattern(&[("application.name", "Firefox")]);
    let video = VideoSettings::default();
    let changes = toggle_exclude(&video, &firefox);
    assert_eq!(
        changes,
        vec![VoiceSettingChange::AudioExcludeSources(vec![
            firefox.clone()
        ])]
    );
    let video = video_with(&changes);
    assert_eq!(video.audio_source_mode, ScreenShareAudioSourceMode::System);
    assert_eq!(
        toggle_exclude(&video, &firefox),
        vec![VoiceSettingChange::AudioExcludeSources(vec![])]
    );
}

// ---------------------------------------------------------------------------------------
// The seven "Audio settings" flags

#[test]
fn linux_capture_defaults_match_the_original() {
    // `VoiceSettings.ts:491-497`.
    assert_eq!(
        LinuxAudioCapture::default(),
        LinuxAudioCapture {
            only_speakers: true,
            only_default_speakers: true,
            ignore_input_media: true,
            ignore_virtual: false,
            ignore_devices: true,
            granular_select: false,
            device_select: false,
        }
    );
    assert_eq!(
        VideoSettings::default().linux_capture,
        LinuxAudioCapture::default()
    );
    assert_eq!(
        AudioSourceFilter::from(&LinuxAudioCapture::default()),
        PLAIN
    );
}

#[test]
fn ignore_devices_and_device_select_exclude_each_other() {
    use LinuxAudioCaptureChange as C;
    let mut app = new_app();
    setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(C::DeviceSelect(true)),
    );
    let capture = app.machine.voice.settings.video.linux_capture;
    assert!(capture.device_select && !capture.ignore_devices);

    setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(C::IgnoreDevices(true)),
    );
    let capture = app.machine.voice.settings.video.linux_capture;
    assert!(capture.ignore_devices && !capture.device_select);

    // Turning one off leaves the other alone.
    setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(C::IgnoreDevices(false)),
    );
    let capture = app.machine.voice.settings.video.linux_capture;
    assert!(!capture.ignore_devices && !capture.device_select);
    setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(C::DeviceSelect(true)),
    );
    setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(C::DeviceSelect(false)),
    );
    let capture = app.machine.voice.settings.video.linux_capture;
    assert!(!capture.ignore_devices && !capture.device_select);

    // The others are plain switches.
    for (change, read) in [
        (
            C::OnlySpeakers(false),
            (|c: &LinuxAudioCapture| c.only_speakers) as fn(&LinuxAudioCapture) -> bool,
        ),
        (C::OnlyDefaultSpeakers(false), |c| c.only_default_speakers),
        (C::IgnoreInputMedia(false), |c| c.ignore_input_media),
    ] {
        setting(&mut app, VoiceSettingChange::LinuxAudioCapture(change));
        assert!(!read(&app.machine.voice.settings.video.linux_capture));
    }
    setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(C::IgnoreVirtual(true)),
    );
    setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(C::GranularSelect(true)),
    );
    let capture = app.machine.voice.settings.video.linux_capture;
    assert!(capture.ignore_virtual && capture.granular_select);
}

#[test]
fn linux_capture_round_trips_and_old_files_load() {
    let mut settings = VoiceSettings::default();
    settings.video.linux_capture = LinuxAudioCapture {
        only_speakers: false,
        only_default_speakers: false,
        ignore_input_media: false,
        ignore_virtual: true,
        ignore_devices: false,
        granular_select: true,
        device_select: true,
    };
    let stored = settings.stored();
    for name in [
        "linux_audio_capture_only_speakers",
        "linux_audio_capture_only_default_speakers",
        "linux_audio_capture_ignore_input_media",
        "linux_audio_capture_ignore_virtual",
        "linux_audio_capture_ignore_devices",
        "linux_audio_capture_granular_select",
        "linux_audio_capture_device_select",
    ] {
        assert!(
            stored
                .iter()
                .any(|(stored_name, value)| *stored_name == name
                    && matches!(value, StoredValue::Bool(_))),
            "{name} missing"
        );
    }
    assert_eq!(
        VoiceSettings::from_stored(stored.iter().map(|(name, value)| (*name, value.clone()))),
        settings
    );
    // A file from before these settings: the defaults.
    let old: Vec<_> = VoiceSettings::default()
        .stored()
        .into_iter()
        .filter(|(name, _)| !name.starts_with("linux_audio_capture_"))
        .collect();
    assert_eq!(
        VoiceSettings::from_stored(old.iter().map(|(name, value)| (*name, value.clone())))
            .video
            .linux_capture,
        LinuxAudioCapture::default()
    );
    // A value of the wrong type keeps the default.
    let odd = VoiceSettings::from_stored([(
        "linux_audio_capture_ignore_devices",
        StoredValue::Text("yes".to_owned()),
    )]);
    assert_eq!(odd.video.linux_capture, LinuxAudioCapture::default());
}

#[test]
fn target_objects_pattern_round_trips() {
    let target = items_for_node(&speakers(), DEVICES).remove(0).pattern;
    assert!(target.0["fluxer.target.objects"].contains('\n'));
    let mut settings = VoiceSettings::default();
    settings.video.audio_include_sources = vec![target.clone()];
    settings.video.audio_exclude_sources = vec![target.clone()];
    let back = VoiceSettings::from_stored(
        settings
            .stored()
            .iter()
            .map(|(name, value)| (*name, value.clone())),
    );
    assert_eq!(back.video.audio_include_sources, vec![target.clone()]);
    assert_eq!(back.video.audio_exclude_sources, vec![target]);
}

// ---------------------------------------------------------------------------------------
// Listing through the capture port

#[test]
fn refresh_lists_once_and_records_the_answer() {
    let mut app = logged_in_app();
    assert_eq!(app.voice.streams.audio_targets, AudioTargets::NotAsked);

    let effects = user(&mut app, UserAction::RefreshAudioSources);
    assert_eq!(captures(&effects), vec![CaptureCommand::ListAudioTargets]);
    assert_eq!(app.voice.streams.audio_targets, AudioTargets::Loading);

    // Not again while the answer is outstanding.
    let effects = user(&mut app, UserAction::RefreshAudioSources);
    assert!(captures(&effects).is_empty());

    let nodes = vec![firefox(), speakers()];
    capture(&mut app, CaptureEvent::AudioTargets(Some(nodes.clone())));
    assert_eq!(
        app.voice.streams.audio_targets,
        AudioTargets::Listed(nodes.clone())
    );

    // Listed: a refresh asks again, the old list stays until the answer.
    let effects = user(&mut app, UserAction::RefreshAudioSources);
    assert_eq!(captures(&effects), vec![CaptureCommand::ListAudioTargets]);
    assert_eq!(app.voice.streams.audio_targets, AudioTargets::Loading);
    capture(&mut app, CaptureEvent::AudioTargets(Some(vec![firefox()])));
    assert_eq!(
        app.voice.streams.audio_targets,
        AudioTargets::Listed(vec![firefox()])
    );
}

/// A listing the capture backend never answers (it crashed, or dropped the request) does not
/// keep the submenu loading for good: after `AUDIO_TARGETS_TIMEOUT` a refresh asks again
/// (#357). A late answer is still taken; an answer in time ends the wait.
#[test]
fn unanswered_listing_stops_loading() {
    use flaxative_core::voice::stream::golive::AUDIO_TARGETS_TIMEOUT;
    let timeout = |effects: &[Effect]| {
        effects.iter().find_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == AUDIO_TARGETS_TIMEOUT => Some(*id),
            _ => None,
        })
    };
    assert_eq!(AUDIO_TARGETS_TIMEOUT, std::time::Duration::from_secs(5));
    let mut app = logged_in_app();

    let effects = user(&mut app, UserAction::RefreshAudioSources);
    assert_eq!(captures(&effects), vec![CaptureCommand::ListAudioTargets]);
    let timer = timeout(&effects).expect("a timeout");
    assert!(captures(&user(&mut app, UserAction::RefreshAudioSources)).is_empty());

    // No answer in time: no longer loading, and the next refresh asks again.
    app.apply(CoreEvent::Timer(timer));
    assert_eq!(app.voice.streams.audio_targets, AudioTargets::NotAsked);
    let effects = user(&mut app, UserAction::RefreshAudioSources);
    assert_eq!(captures(&effects), vec![CaptureCommand::ListAudioTargets]);
    let second = timeout(&effects).expect("a timeout");
    // The answer comes: listed, and its timer firing later changes nothing.
    capture(&mut app, CaptureEvent::AudioTargets(Some(vec![firefox()])));
    app.apply(CoreEvent::Timer(second));
    assert_eq!(
        app.voice.streams.audio_targets,
        AudioTargets::Listed(vec![firefox()])
    );
    // The first wait's timer again: nothing.
    app.apply(CoreEvent::Timer(timer));
    assert_eq!(
        app.voice.streams.audio_targets,
        AudioTargets::Listed(vec![firefox()])
    );
}

#[test]
fn no_pipewire_answer_hides_sources() {
    let mut app = logged_in_app();
    user(&mut app, UserAction::RefreshAudioSources);
    capture(&mut app, CaptureEvent::AudioTargets(None));
    assert_eq!(app.voice.streams.audio_targets, AudioTargets::Unavailable);
    // Asking again is allowed (the daemon may have started).
    let effects = user(&mut app, UserAction::RefreshAudioSources);
    assert_eq!(captures(&effects), vec![CaptureCommand::ListAudioTargets]);
}

// ---------------------------------------------------------------------------------------
// The stream audio rule (audio spec §3.3)

#[test]
fn screen_share_rule_follows_mode_lists_and_flags() {
    use LinuxAudioCaptureChange as C;
    let firefox_pid = items_for_node(&firefox(), GRANULAR)[1].pattern.clone();
    let target = items_for_node(&speakers(), DEVICES)[0].pattern.clone();
    let excluded = pattern(&[
        ("application.name", "Discord"),
        ("object.serial", "12"),
        ("fluxer.display.name", "Discord"),
    ]);

    // System, with the exclude list and the flags.
    let mut app = connected_app();
    setting(
        &mut app,
        VoiceSettingChange::AudioExcludeSources(vec![excluded.clone()]),
    );
    setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(C::OnlyDefaultSpeakers(false)),
    );
    setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(C::IgnoreVirtual(true)),
    );
    let rule = started_rule(&start(&mut app, "screen-1")).expect("stream audio");
    let capture_flags = app.machine.voice.settings.video.linux_capture;
    assert_eq!(
        rule,
        system_rule(
            &capture_flags,
            vec![props(&[("application.name", "Discord")])]
        )
    );

    // Specific: the routable patterns as `Props`, no excludes; a device target lifts
    // "ignore hardware devices".
    let mut app = connected_app();
    setting(
        &mut app,
        VoiceSettingChange::AudioIncludeSources(vec![firefox_pid.clone(), target.clone()]),
    );
    setting(
        &mut app,
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::Specific),
    );
    setting(
        &mut app,
        VoiceSettingChange::AudioExcludeSources(vec![excluded]),
    );
    let rule = started_rule(&start(&mut app, "screen-1")).expect("stream audio");
    let defaults = LinuxAudioCapture::default();
    assert_eq!(
        rule,
        AudioRule {
            mode: AudioMode::Applications(vec![
                AppMatch::Props(props(&[
                    ("application.name", "Firefox"),
                    ("application.process.id", "4242"),
                ])),
                AppMatch::Props(props(&[("fluxer.target.objects", SPEAKERS_TARGET)])),
            ]),
            ignore_devices: false,
            ..system_rule(&defaults, vec![])
        }
    );

    // Specific with apps only keeps "ignore hardware devices".
    let mut app = connected_app();
    setting(
        &mut app,
        VoiceSettingChange::AudioIncludeSources(vec![pattern(&[("application.name", "mpv")])]),
    );
    setting(
        &mut app,
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::Specific),
    );
    let rule = started_rule(&start(&mut app, "screen-1")).expect("stream audio");
    assert_eq!(
        rule.mode,
        AudioMode::Applications(vec![AppMatch::Props(props(&[("application.name", "mpv")]))])
    );
    assert!(rule.ignore_devices);

    // The system picker is a screen share too.
    let mut app = connected_app();
    setting(
        &mut app,
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::None),
    );
    capture(
        &mut app,
        CaptureEvent::Sources(CaptureSources {
            sources: vec![],
            capabilities: CaptureCapabilities::default(),
        }),
    );
    let effects = user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert_eq!(started_rule(&effects), None);
}

#[test]
fn specific_with_nothing_routable_falls_back_to_system() {
    let mut app = connected_app();
    setting(
        &mut app,
        VoiceSettingChange::AudioIncludeSources(vec![pattern(&[("fluxer.display.name", "Ghost")])]),
    );
    setting(
        &mut app,
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::Specific),
    );
    let excluded = pattern(&[("application.name", "Discord")]);
    setting(
        &mut app,
        VoiceSettingChange::AudioExcludeSources(vec![excluded]),
    );
    let rule = started_rule(&start(&mut app, "screen-1")).expect("stream audio");
    assert_eq!(
        rule,
        system_rule(
            &LinuxAudioCapture::default(),
            vec![props(&[("application.name", "Discord")])]
        )
    );
}

#[test]
fn mode_none_sends_no_stream_audio() {
    let mut app = connected_app();
    setting(
        &mut app,
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::None),
    );
    assert_eq!(started_rule(&start(&mut app, "screen-1")), None);
    let effects = capture(
        &mut app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Voice(VoiceCommand::PublishScreenShare {
            with_audio: false,
            ..
        })
    )));
    // The desktop audio switch still turns it off in the other modes.
    let mut app = connected_app();
    setting(&mut app, VoiceSettingChange::ShareDesktopAudio(false));
    assert_eq!(started_rule(&start(&mut app, "screen-1")), None);
}

#[test]
fn window_share_sends_its_application_by_default() {
    // The screen settings do not reach a window share: its window's process tree.
    let mut app = connected_app();
    setting(
        &mut app,
        VoiceSettingChange::AudioIncludeSources(vec![pattern(&[("application.name", "mpv")])]),
    );
    setting(
        &mut app,
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::Specific),
    );
    setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(LinuxAudioCaptureChange::IgnoreVirtual(true)),
    );
    let flags = app.machine.voice.settings.video.linux_capture;
    assert_eq!(
        started_rule(&start(&mut app, "window-2")),
        Some(AudioRule {
            mode: AudioMode::Applications(vec![AppMatch::Pid(4242)]),
            ..system_rule(&flags, vec![])
        })
    );
    assert_eq!(
        app.voice.streams.own_share_audio(),
        Some(flaxative_core::voice::stream::audio_sources::AudioTarget::SharedApplication)
    );
    let mut app = connected_app();
    setting(
        &mut app,
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::None),
    );
    assert_eq!(
        started_rule(&start(&mut app, "window-2")).map(|rule| rule.mode),
        Some(AudioMode::Applications(vec![AppMatch::Pid(4242)]))
    );
    // "Entire system audio" for window shares.
    let mut app = connected_app();
    setting(
        &mut app,
        VoiceSettingChange::WindowAudioMode(WindowShareAudioMode::System),
    );
    assert_eq!(
        started_rule(&start(&mut app, "window-2")),
        Some(AudioRule::default())
    );
    let mut app = connected_app();
    setting(&mut app, VoiceSettingChange::ShareAppAudio(false));
    assert_eq!(started_rule(&start(&mut app, "window-2")), None);
}

#[test]
fn a_window_share_whose_sound_fails_goes_on_with_the_system() {
    let mut app = connected_app();
    start(&mut app, "window-2");
    capture(
        &mut app,
        CaptureEvent::Started {
            width: 1280,
            height: 720,
        },
    );
    let effects = capture(
        &mut app,
        CaptureEvent::AudioFailed("process loopback refused".to_owned()),
    );
    let commands = captures(&effects);
    assert!(!commands.contains(&CaptureCommand::Stop), "{commands:#?}");
    let fallback = commands
        .iter()
        .find_map(|command| match command {
            CaptureCommand::Update { audio, .. } => Some(audio.clone()),
            _ => None,
        })
        .expect("the system's sound instead");
    assert_eq!(fallback.map(|rule| rule.mode), Some(AudioMode::System));
    assert_eq!(
        app.voice.streams.own_share_audio(),
        Some(flaxative_core::voice::stream::audio_sources::AudioTarget::EntireSystem)
    );
    // A second failure ends the share, as before.
    let effects = capture(&mut app, CaptureEvent::AudioFailed("again".to_owned()));
    assert!(captures(&effects).contains(&CaptureCommand::Stop));
}

#[test]
fn live_setting_change_updates_the_capture_rule() {
    let mut app = live_app();
    let updates = |effects: &[Effect]| -> Vec<Option<AudioRule>> {
        captures(effects)
            .into_iter()
            .filter_map(|command| match command {
                CaptureCommand::Update { audio, .. } => Some(audio),
                _ => None,
            })
            .collect()
    };

    // A change that does not touch the rule sends nothing.
    let effects = setting(&mut app, VoiceSettingChange::HideStreamPreview(true));
    assert!(updates(&effects).is_empty(), "{effects:#?}");

    // The flags.
    let effects = setting(
        &mut app,
        VoiceSettingChange::LinuxAudioCapture(LinuxAudioCaptureChange::IgnoreVirtual(true)),
    );
    let flags = app.machine.voice.settings.video.linux_capture;
    assert_eq!(updates(&effects), vec![Some(system_rule(&flags, vec![]))]);

    // The exclude list.
    let excluded = pattern(&[("application.name", "Discord")]);
    let effects = setting(
        &mut app,
        VoiceSettingChange::AudioExcludeSources(vec![excluded.clone()]),
    );
    assert_eq!(
        updates(&effects),
        vec![Some(system_rule(
            &flags,
            vec![props(&[("application.name", "Discord")])]
        ))]
    );

    // A pick from the menu: include list and mode.
    let mpv = pattern(&[("application.name", "mpv")]);
    let mut sent = Vec::new();
    for change in toggle_include(&app.machine.voice.settings.video, &mpv) {
        sent.extend(updates(&setting(&mut app, change)));
    }
    let last = sent.last().cloned().flatten().expect("a rule");
    assert_eq!(
        last.mode,
        AudioMode::Applications(vec![AppMatch::Props(props(&[("application.name", "mpv")]))])
    );
    assert!(last.exclude.is_empty());

    // "None" stops the stream audio; "Entire system" brings it back.
    let mut sent = Vec::new();
    for change in pick_none() {
        sent.extend(updates(&setting(&mut app, change)));
    }
    assert_eq!(sent.last(), Some(&None));
    let mut sent = Vec::new();
    for change in pick_system() {
        sent.extend(updates(&setting(&mut app, change)));
    }
    assert_eq!(
        sent.last(),
        Some(&Some(system_rule(
            &flags,
            vec![props(&[("application.name", "Discord")])]
        )))
    );

    // The same value again sends nothing.
    let effects = setting(
        &mut app,
        VoiceSettingChange::AudioExcludeSources(vec![excluded]),
    );
    assert!(updates(&effects).is_empty());
}

// ---------------------------------------------------------------------------------------
// A capture device share's rule and picks

#[test]
fn device_rule_comes_from_the_device_lists_only() {
    use DeviceShareAudioMode as Mode;
    let app = |name: &str| vec![pattern(&[("application.name", name)])];
    // The screen and window shares send other applications.
    let others = [
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::Specific),
        VoiceSettingChange::AudioIncludeSources(app("Screen")),
        VoiceSettingChange::AudioExcludeSources(app("Not screen")),
        VoiceSettingChange::WindowAudioMode(WindowShareAudioMode::Specific),
        VoiceSettingChange::WindowAudioIncludeSources(app("Window")),
    ];
    let with = |changes: &[VoiceSettingChange]| video_with(&[&others[..], changes].concat());

    // An input is the line input's part, never a rule.
    assert_eq!(device_audio(&with(&[])), None);
    let input = VoiceSettingChange::DeviceAudioInput(Some("mic".to_owned()));
    let video = with(&[input]);
    assert_eq!(video.device_audio_mode, Mode::Microphone);
    assert_eq!(device_audio(&video), None);

    // The system without the device share's own exclude list.
    let system = [
        VoiceSettingChange::DeviceAudioMode(Mode::System),
        VoiceSettingChange::DeviceAudioExcludeSources(app("Discord")),
    ];
    let audio = device_audio(&with(&system)).expect("routed sound");
    assert_eq!(audio.target, AudioTarget::EntireSystem);
    assert_eq!(audio.reason, AudioReason::DeviceSetting);
    assert_eq!(
        audio.rule,
        Some(system_rule(
            &LinuxAudioCapture::default(),
            vec![props(&[("application.name", "Discord")])]
        ))
    );

    // The picked applications; a sink target lifts "ignore hardware devices".
    let target = items_for_node(&speakers(), DEVICES)[0].pattern.clone();
    let picked = [
        VoiceSettingChange::DeviceAudioMode(Mode::Apps),
        VoiceSettingChange::DeviceAudioIncludeSources([app("mpv"), vec![target]].concat()),
        VoiceSettingChange::DeviceAudioExcludeSources(app("Discord")),
    ];
    let audio = device_audio(&with(&picked)).expect("routed sound");
    assert_eq!(audio.target, AudioTarget::ChosenApplications);
    assert_eq!(
        audio.rule,
        Some(AudioRule {
            mode: AudioMode::Applications(vec![
                AppMatch::Props(props(&[("application.name", "mpv")])),
                AppMatch::Props(props(&[("fluxer.target.objects", SPEAKERS_TARGET)])),
            ]),
            ignore_devices: false,
            ..system_rule(&LinuxAudioCapture::default(), vec![])
        })
    );

    // The sound switch turns any of it off.
    let mut off = system.to_vec();
    off.push(VoiceSettingChange::ShareDeviceAudio(false));
    assert_eq!(device_audio(&with(&off)), None);
}

/// Unlike a screen share, a device share never becomes the whole system by itself.
#[test]
fn device_apps_with_nothing_routable_are_silent() {
    let ghost = pattern(&[("fluxer.display.name", "Ghost")]);
    for include in [vec![], vec![ghost]] {
        let video = video_with(&[
            VoiceSettingChange::DeviceAudioMode(DeviceShareAudioMode::Apps),
            VoiceSettingChange::DeviceAudioIncludeSources(include.clone()),
        ]);
        assert_eq!(device_audio(&video), None, "{include:?}");
    }
}

#[test]
fn device_picks_change_only_the_device_settings() {
    use DeviceShareAudioMode as Mode;
    let firefox = pattern(&[("application.name", "Firefox")]);
    let mpv = pattern(&[("application.name", "mpv")]);
    let mut changes = vec![
        VoiceSettingChange::AudioIncludeSources(vec![mpv.clone()]),
        VoiceSettingChange::WindowAudioIncludeSources(vec![mpv.clone()]),
    ];
    let before = video_with(&changes);

    // The list first, then the mode.
    let pick = toggle_device_include(&before, &firefox);
    assert_eq!(
        pick,
        vec![
            VoiceSettingChange::DeviceAudioIncludeSources(vec![firefox.clone()]),
            VoiceSettingChange::DeviceAudioMode(Mode::Apps),
        ]
    );
    changes.extend(pick);
    let video = video_with(&changes);
    assert_eq!(video.device_audio_mode, Mode::Apps);
    assert_eq!(device_include_sources(&video), [firefox.clone()]);

    // Unchecking the last one stays with the applications: no sound, not the system.
    assert_eq!(
        toggle_device_include(&video, &firefox),
        vec![
            VoiceSettingChange::DeviceAudioIncludeSources(vec![]),
            VoiceSettingChange::DeviceAudioMode(Mode::Apps),
        ]
    );

    // The system: nothing shows as picked, and a new pick starts a new list.
    changes.extend(pick_device_system());
    let video = video_with(&changes);
    assert_eq!(video.device_audio_mode, Mode::System);
    assert!(device_include_sources(&video).is_empty());
    assert_eq!(
        toggle_device_include(&video, &mpv)[0],
        VoiceSettingChange::DeviceAudioIncludeSources(vec![mpv.clone()])
    );
    changes.extend(toggle_device_exclude(&video, &firefox));
    let video = video_with(&changes);
    assert_eq!(video.device_audio_exclude_sources, vec![firefox.clone()]);
    assert_eq!(
        toggle_device_exclude(&video, &firefox),
        vec![VoiceSettingChange::DeviceAudioExcludeSources(vec![])]
    );

    // The screen and window shares keep theirs.
    assert_eq!(video.audio_source_mode, before.audio_source_mode);
    assert_eq!(video.audio_include_sources, vec![mpv.clone()]);
    assert_eq!(video.audio_exclude_sources, before.audio_exclude_sources);
    assert_eq!(video.window_audio_mode, before.window_audio_mode);
    assert_eq!(video.window_audio_include_sources, vec![mpv]);
}

#[test]
fn audio_rule_default_has_no_exclude() {
    assert!(AudioRule::default().exclude.is_empty());
}
