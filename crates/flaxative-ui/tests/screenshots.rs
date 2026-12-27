//! Screenshot tests (Foundation plan, Task 24; spec §5.4): whole screens drawn by iced's
//! wgpu renderer into an offscreen texture and compared with the PNGs in `fixtures/golden/`.
//! The state of every screen is built from the fixtures; nothing here starts the devserver.
//!
//! The tests are `#[ignore]`d because they need a Vulkan adapter, and the goldens are only
//! valid for the one CI uses (Mesa's lavapipe on the Linux runner; `docs/screenshots/README.md`
//! says how to get the same locally). `cargo xtask ci` runs them when
//! `FLUXER_SCREENSHOT_TESTS=1`; `UPDATE_GOLDEN=1` rewrites the goldens instead of comparing.

use flaxative_core::voice::LocalPublication;
use std::time::Duration;

use flaxative_core::voice::favourite_key;
use flaxative_core::voice::{TrackSource, VoiceEvent};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::testing::{DEFAULT_TOLERANCE, assert_matches_golden, render};
use flaxative_ui::{Local, UiMessage, view};
use fluxer_proto::{Message, Snowflake, SoundboardSound};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use url::Url;

mod common;
mod headless;
use common::{
    ADA, BOB, CHARLIE, GENERAL, HANGOUT, READY, app_with_history, call_create, dispatch, user,
    voice_state, voice_update,
};

const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");
const PRESENCE_UPDATE: &str = include_str!("../../../fixtures/gateway/presence_update.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

/// The size of the side-by-side screenshots in `docs/screenshots/`.
const SIZE: (u32, u32) = (1280, 720);
/// What the clock says in every screenshot: three minutes after the live message of the
/// basic scenario (`fixtures/gateway/message_create.json`).
const NOW: &str = "2026-11-11T14:05:00Z";

fn now_unix() -> i64 {
    OffsetDateTime::parse(NOW, &Rfc3339)
        .expect("a timestamp")
        .unix_timestamp()
}

/// The view-local state the shell would hold for `app`, with the clock stopped at [`NOW`]
/// and the screen's images loaded (the devserver's generated pictures).
fn local_for(app: &App) -> Local {
    // Before any view is built: what a view measures while it is built must not depend on
    // whether another test made a renderer first (#1511).
    flaxative_ui::testing::load_fonts();
    let mut local = Local::default();
    local.login.sync(app);
    local.account.messages.now_unix = now_unix();
    local.account.messages.sync(app);
    local.account.threads.sync(app, &local.account.messages);
    common::load_fixture_images(app, &mut local);
    local
}

/// The end of #general's history, as the basic scenario serves it: the guild's members in
/// rotation (their user objects are READY's `users`, which the members refer to by id), the
/// last of them minutes before the scenario's
/// live message. The first three are the day before, so the timeline has a day separator.
fn history() -> Vec<Message> {
    let ready: Value = serde_json::from_str(READY).expect("the READY fixture");
    let users = ready["d"]["users"].as_array().expect("READY's users");
    let members: Vec<&Value> = ready["d"]["guilds"][0]["members"]
        .as_array()
        .expect("the members of the first guild")
        .iter()
        .map(|member| {
            users
                .iter()
                .find(|user| user["id"] == member["user"]["id"])
                .expect("every member's user is in READY's users")
        })
        .collect();
    let texts = [
        ("2026-11-10T23:52:00Z", "Did the nightly build go through?"),
        (
            "2026-11-10T23:53:30Z",
            "It did. The **Windows** runner took its time, though.",
        ),
        ("2026-11-10T23:55:00Z", "nightly: 2 jobs, 0 failed"),
        (
            "2026-11-11T13:50:00Z",
            "I am looking at the gateway reconnect now: `compress=none` after a failed zstd frame.",
        ),
        (
            "2026-11-11T13:51:30Z",
            "Shout if you need a second pair of eyes.",
        ),
        ("2026-11-11T13:53:00Z", "task/7: review requested"),
        (
            "2026-11-11T13:54:30Z",
            "Looks right to me. One question about the *backoff*: is it capped?",
        ),
        ("2026-11-11T13:56:00Z", "Yes, at two minutes."),
    ];
    (0u64..)
        .zip(members.iter().cycle())
        .zip(texts)
        .map(|((n, user), (timestamp, content))| {
            serde_json::from_value(json!({
                "id": (1_554_249_000_000_000_000 + n).to_string(),
                "channel_id": GENERAL.to_string(),
                "author": user,
                "type": 0,
                "content": content,
                "timestamp": timestamp,
            }))
            .expect("a message")
        })
        .collect()
}

/// The store once `fixtures/scenarios/basic.toml` has played: logged in, the second guild
/// available, #general open with its history and its member list from the server, the live
/// message and the presence change.
fn basic_scenario() -> App {
    let mut app = app_with_history(history());
    for frame in [GUILD_CREATE, MEMBER_LIST, MESSAGE_CREATE, PRESENCE_UPDATE] {
        app.apply(CoreEvent::Gateway(dispatch(frame)));
    }
    app
}

#[test]
fn views_are_built_with_the_bundled_fonts() {
    // No renderer is made here: `local_for` registers the bundled fonts before any view is
    // built, so a view measures text in them even when it is the first of the run (#1511).
    // In fallback fonts "Example Quest" measures 121.69 on the CI image.
    let _local = local_for(&basic_scenario());
    let width = flaxative_ui::widgets::inline_flow::measure_text(
        "Example Quest",
        flaxative_ui::theme::fonts::FONT_SANS_MEDIUM,
        16.0,
    );
    assert!((width - 110.77).abs() < 0.5, "{width}");
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn login_screen_matches_golden() {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("login", &image, DEFAULT_TOLERANCE);
}

/// A fresh install (#1556): no instance named, so the instance field is empty under its
/// placeholder, and "Log in", "Forgot your password?", "Sign in with your browser" and
/// "Register" are disabled until one is typed.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn login_no_instance_matches_golden() {
    let app = App::new(CoreConfig::without_instance());
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("login_no_instance", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn main_screen_with_basic_scenario_matches_golden() {
    let app = basic_scenario();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("main-general", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_appearance_matches_golden() {
    let mut app = basic_scenario();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings-appearance", &image, DEFAULT_TOLERANCE);
}

/// The sidebar with people in #Hangout (Voice plan, Task 16): ada from a desktop that shares
/// its screen and from a muted phone, her devices shown; the logged-in user, muted and
/// deafened; relay with the camera on, muted by a moderator.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sidebar_voice_matches_golden() {
    let mut app = basic_scenario();
    let mut desktop = voice_state(ADA, "amber-kestrel");
    desktop["self_stream"] = true.into();
    voice_update(&mut app, desktop);
    let mut phone = voice_state(ADA, "brisk-marten");
    phone["is_mobile"] = true.into();
    phone["self_mute"] = true.into();
    voice_update(&mut app, phone);
    let mut me = voice_state(CHARLIE, "plain-heron");
    me["self_mute"] = true.into();
    me["self_deaf"] = true.into();
    voice_update(&mut app, me);
    let mut relay = voice_state(BOB, "quiet-otter");
    relay["self_video"] = true.into();
    relay["mute"] = true.into();
    voice_update(&mut app, relay);

    let mut local = local_for(&app);
    local.sidebar.voice.toggle(HANGOUT, Snowflake(ADA));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("sidebar_voice", &image, DEFAULT_TOLERANCE);
}

/// Joins #Hangout (Voice plan, Task 17): op 4 sent and the `VOICE_SERVER_UPDATE` fixture
/// received; the room is being joined.
fn joining_hangout() -> App {
    let mut app = basic_scenario();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(common::GUILD),
            channel_id: HANGOUT,
        },
    );
    app.apply(CoreEvent::Gateway(dispatch(VOICE_SERVER_UPDATE)));
    app
}

/// In #Hangout with ada (Voice plan, Task 17): the room is up, the ping steady around
/// 40 ms; the connection details are open above the panel.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_panel_connected_matches_golden() {
    let (app, local) = voice_panel_connected_scene();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_panel_connected", &image, DEFAULT_TOLERANCE);
}

/// The scene of `voice_panel_connected_matches_golden`, also drawn in the light theme.
fn voice_panel_connected_scene() -> (App, Local) {
    let mut app = joining_hangout();
    // The room was joined 1 min 23 s before [`NOW`]: the details say "Duration: 1:23" (#109).
    let joined =
        fluxer_proto::Timestamp::from_unix_millis((now_unix() - 83) * 1000).expect("a time");
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(joined));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, "amber-kestrel"));
    voice_update(&mut app, voice_state(ADA, "brisk-marten"));
    for ms in [42, 38, 41, 45, 39, 40, 52, 44, 41, 40] {
        app.apply(CoreEvent::Voice(VoiceEvent::Rtt(Duration::from_millis(ms))));
    }
    let mut local = local_for(&app);
    local.sidebar.toggle_voice_details();
    (app, local)
}

/// The voice panel of `voice_panel_connected` with its soundboard button pressed: the
/// soundboard popout above the button (`top-start`), Forked's sounds loaded, the button
/// drawn as open.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_panel_soundboard_matches_golden() {
    let mut app = joining_hangout();
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, "amber-kestrel"));
    voice_update(&mut app, voice_state(ADA, "brisk-marten"));
    app.apply(CoreEvent::Voice(VoiceEvent::Rtt(Duration::from_millis(40))));
    user(&mut app, UserAction::OpenSoundboard);
    let sounds: Value = serde_json::from_str(include_str!(
        "../../../fixtures/rest/soundboard_sounds.json"
    ))
    .expect("the soundboard_sounds fixture");
    let forked: Vec<SoundboardSound> =
        serde_json::from_value(sounds["items"].clone()).expect("sounds");
    app.apply(CoreEvent::Api(ApiResult::GuildSounds {
        guild_id: common::GUILD,
        sounds: forked,
    }));
    app.apply(CoreEvent::Api(ApiResult::DefaultSounds(Vec::new())));
    let mut local = local_for(&app);
    // The button's bounds as the panel reports them at 1280x720 (the second media cell).
    let button = iced::Rectangle::new(iced::Point::new(234.0, 623.0), iced::Size::new(150.0, 32.0));
    flaxative_ui::screens::main::update(
        &mut local,
        flaxative_ui::screens::main::Message::Voice(
            flaxative_ui::screens::main::voice_panel::Message::OpenSoundboard(button),
        ),
        &app,
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_panel_soundboard", &image, DEFAULT_TOLERANCE);
}

/// The room could not be joined (Voice plan, Task 17): "Connection failed" with Try again
/// and Dismiss.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_panel_failed_matches_golden() {
    let mut app = joining_hangout();
    app.apply(CoreEvent::Voice(VoiceEvent::ConnectFailed {
        error: "could not reach the media server".to_owned(),
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_panel_failed", &image, DEFAULT_TOLERANCE);
}

/// In #Hangout and looking at it (Voice plan, Task 18): the logged-in user, ada on two
/// devices (the phone one muted) and relay, deafened; ada's desktop is speaking.
fn in_hangout_call() -> App {
    let mut app = joining_hangout();
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, "amber-kestrel"));
    voice_update(&mut app, voice_state(ADA, "brisk-marten"));
    let mut phone = voice_state(ADA, "calm-heron");
    phone["is_mobile"] = true.into();
    phone["self_mute"] = true.into();
    voice_update(&mut app, phone);
    let mut relay = voice_state(BOB, "quiet-otter");
    relay["self_mute"] = true.into();
    relay["self_deaf"] = true.into();
    voice_update(&mut app, relay);
    let speaker = format!("user_{ADA}_brisk-marten");
    for event in [
        VoiceEvent::ParticipantJoined {
            identity: speaker.clone(),
        },
        VoiceEvent::TrackPublished {
            identity: speaker.clone(),
            sid: "TR_ada".to_owned(),
            source: TrackSource::Microphone,
        },
        VoiceEvent::ActiveSpeakers(vec![speaker]),
    ] {
        app.apply(CoreEvent::Voice(event));
    }
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

/// The call view with four tiles (Voice plan, Task 18).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_view_4_matches_golden() {
    let app = in_hangout_call();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("call_view_4", &image, DEFAULT_TOLERANCE);
}

/// The full call stage beside #Hangout's chat (#21). The old compact golden must be
/// regenerated from a real GPU capture; do not substitute an unrelated image.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_view_compact_matches_golden() {
    let app = in_hangout_call();
    let mut local = local_for(&app);
    local.call.server_voice_chat_open = true;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("call_view_compact", &image, DEFAULT_TOLERANCE);
}

/// The call of `call_view_4` with ada's desktop sharing its screen (Screen share plan,
/// Task 23): the share's tile next to hers, its preview (frame 7 of the test pattern) on the
/// `FrameBus`, and relay watching it.
fn hangout_with_stream() -> (App, Local) {
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;
    use fluxer_proto::stream::StreamKey;

    let mut app = in_hangout_call();
    let mut sharing = voice_state(ADA, "brisk-marten");
    sharing["self_stream"] = true.into();
    voice_update(&mut app, sharing);
    let identity = format!("user_{ADA}_brisk-marten");
    for (sid, source) in [
        ("TR_ada_screen", TrackSource::ScreenShare),
        ("TR_ada_screen_audio", TrackSource::ScreenShareAudio),
    ] {
        app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
            identity: identity.clone(),
            sid: sid.to_owned(),
            source,
        }));
    }
    let key = StreamKey::new(Some(common::GUILD), Some(HANGOUT), "brisk-marten");
    let mut relay = voice_state(BOB, "quiet-otter");
    relay["self_mute"] = true.into();
    relay["self_deaf"] = true.into();
    relay["viewer_stream_keys"] = vec![key.to_string()].into();
    voice_update(&mut app, relay);
    app.apply(CoreEvent::Api(ApiResult::StreamPreview {
        key: key.clone(),
        found: true,
    }));
    let local = local_for(&app);
    local.media.frames.publish(
        VideoKey::Preview {
            stream_key: key.to_string(),
        },
        TestPattern::new(640, 360).frame(7),
    );
    (app, local)
}

/// A stream tile not watched yet (Screen share plan, Task 23).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_tile_not_watching_matches_golden() {
    let (app, local) = hangout_with_stream();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_tile_not_watching", &image, DEFAULT_TOLERANCE);
}

/// The stream of `stream_tile_not_watching` watched: the room's video (frame 42 of the test
/// pattern, 1280x720) with its size in the info pill and the volume in the control pill.
fn watching_stream() -> (App, Local) {
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;
    use fluxer_proto::stream::StreamKey;

    let (mut app, local) = hangout_with_stream();
    let key = StreamKey::new(Some(common::GUILD), Some(HANGOUT), "brisk-marten");
    user(&mut app, UserAction::WatchStream(key));
    app.apply(CoreEvent::Voice(VoiceEvent::VideoFrameInfo {
        identity: format!("user_{ADA}_brisk-marten"),
        sid: "TR_ada_screen".to_owned(),
        width: 1280,
        height: 720,
    }));
    local.media.frames.publish(
        VideoKey::Remote {
            sid: "TR_ada_screen".to_owned(),
        },
        TestPattern::new(1280, 720).frame(42),
    );
    (app, local)
}

/// A watched stream tile (Screen share plan, Task 23).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_tile_watching_matches_golden() {
    let (app, local) = watching_stream();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_tile_watching", &image, DEFAULT_TOLERANCE);
}

/// The watched stream after ada stopped sharing (Screen share plan, Task 23): "Stream
/// ended" and "Stop watching".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_tile_ended_matches_golden() {
    let (mut app, local) = watching_stream();
    app.apply(CoreEvent::Voice(VoiceEvent::TrackUnpublished {
        identity: format!("user_{ADA}_brisk-marten"),
        sid: "TR_ada_screen".to_owned(),
    }));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_tile_ended", &image, DEFAULT_TOLERANCE);
}

/// The watched stream of `stream_tile_watching` pinned, as watching it from its tile pins it
/// (Screen share plan, Task 24): the stream over the others, the header with its size and
/// spectator, "Stop watching stream" in the bar, the corner controls.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_focus_matches_golden() {
    let (app, mut local) = watching_stream();
    local.call.sync(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_focus", &image, DEFAULT_TOLERANCE);
}

/// The focused stream of `stream_focus` while #general is open (Screen share plan, Task 24):
/// the picture-in-picture overlay in the bottom-right corner.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_pip_matches_golden() {
    let (mut app, mut local) = watching_stream();
    local.call.sync(&app);
    user(&mut app, UserAction::SelectChannel(GENERAL));
    local.account.messages.sync(&app);
    local.call.sync(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_pip", &image, DEFAULT_TOLERANCE);
}

/// The overlay of `stream_pip` dragged to the top-left corner (#934), with the pointer on
/// it: "Back to call", the expand button ("Enter fullscreen"), the streamer and who watches.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_pip_top_left_matches_golden() {
    use flaxative_core::voice::{PipCorner, VoiceSettingChange};

    let (mut app, mut local) = watching_stream();
    local.call.sync(&app);
    user(&mut app, UserAction::SelectChannel(GENERAL));
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::PipCorner(PipCorner::TopLeft)),
    );
    local.account.messages.sync(&app);
    local.call.sync(&app);
    // The card: 320 × 180, 20 px from the top-left corner.
    let image = flaxative_ui::testing::render_with_cursor(
        view(&app, &local),
        SIZE,
        iced::Point::new(180.0, 110.0),
    );
    assert_matches_golden("stream_pip_top_left", &image, DEFAULT_TOLERANCE);
}

/// Stream details (#1166): clicks along the row `y` of the call view, from `xs`, until one
/// lands on a video tile's info mark (shown while the pointer is on the tile); that mark's
/// message, which carries its bounds.
fn click_details_mark(
    app: &App,
    local: &Local,
    y: f32,
    xs: std::ops::Range<u16>,
) -> flaxative_ui::screens::main::call::stream_details::Message {
    use flaxative_ui::screens::main::{self, call};
    let press = iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left));
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    for x in xs.step_by(2) {
        let at = iced::Point::new(f32::from(x), y);
        for message in offscreen.event(view(app, local), SIZE, at, &press) {
            if let UiMessage::Main(main::Message::Call(call::Message::Details(message))) = message {
                return message;
            }
        }
    }
    panic!("no info mark on the row {y}");
}

/// Opens the stream details of the mark that [`click_details_mark`] finds, as the screen does.
fn open_details(app: &mut App, local: &mut Local, y: f32, xs: std::ops::Range<u16>) {
    use flaxative_ui::screens::main::call::stream_details;
    let message = click_details_mark(app, local, y, xs);
    for action in stream_details::update(&mut local.stream_details, message, app) {
        user(app, action);
    }
    assert!(app.voice.details.is_open());
}

/// The watched stream of `stream_tile_watching` with the pointer on it (#1166): the info mark
/// left of the HUD.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_details_mark_matches_golden() {
    let (app, local) = watching_stream();
    let image = flaxative_ui::testing::render_with_cursor(
        view(&app, &local),
        SIZE,
        iced::Point::new(850.0, 200.0),
    );
    assert_matches_golden("stream_details_mark", &image, DEFAULT_TOLERANCE);
}

/// The stream details of ada's watched stream (#1166): two readings a second apart, as the
/// open panel reads them. The mark stays shown while the panel is open.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_details_received_matches_golden() {
    use flaxative_core::voice::VideoCodec;
    use flaxative_core::voice::details::{DetailsTarget, ReceivedStats, TrackStats};

    let (mut app, mut local) = watching_stream();
    open_details(&mut app, &mut local, 105.0, 860..1000);
    let reading = |at: i64, bytes: u64, packets: u64, lost: i64, frames: u64| ReceivedStats {
        timestamp_us: at,
        codec: Some(VideoCodec::Vp9),
        width: 1280,
        height: 720,
        fps: 30.0,
        frames_received: frames,
        frames_decoded: u32::try_from(frames).expect("small"),
        frames_dropped: 3,
        freeze_count: 0,
        bytes_received: bytes,
        packets_received: packets,
        packets_lost: lost,
        jitter: 0.006,
        decoder: "libvpx".to_owned(),
        hardware: false,
        simulcast: false,
        published: None,
    };
    for stats in [
        reading(10_000_000, 4_000_000, 20_000, 10, 300),
        reading(11_000_000, 4_312_500, 20_299, 11, 330),
    ] {
        app.apply(CoreEvent::Voice(VoiceEvent::StreamStats {
            target: DetailsTarget::Remote {
                sid: "TR_ada_screen".to_owned(),
            },
            stats: Some(TrackStats::Received(stats)),
        }));
    }
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_details_received", &image, DEFAULT_TOLERANCE);
}

/// The stream details of the own share (#1166): what is sent, with what the client knows
/// (the cap, the encoder the share's statistics named, the stream audio). The build lists a
/// hardware encoder for the codec and the share runs on the software one: the encoder row is
/// a warning, with why.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_details_sent_matches_golden() {
    use flaxative_core::voice::details::{
        DetailsTarget, QualityLimit, SentAudio, SentLayer, SentStats, TrackStats,
    };
    use flaxative_core::voice::{CodecCap, VideoCodec};

    let mut app = sharing_hangout_call();
    app.apply(CoreEvent::Voice(VoiceEvent::CodecCapabilities {
        encode: VideoCodec::ALL
            .iter()
            .map(|codec| CodecCap {
                codec: *codec,
                hardware: true,
            })
            .collect(),
        decode: VideoCodec::ALL.to_vec(),
    }));
    app.apply(CoreEvent::Voice(VoiceEvent::HardwareEncoderFallback {
        codec: VideoCodec::Vp8,
        from: "hardware".to_owned(),
        reason: "it stalled for 3 s".to_owned(),
        to: None,
    }));
    // Its notice is dismissed; the panel keeps the reason.
    user(&mut app, UserAction::DismissVoiceError);
    let mut local = local_for(&app);
    open_details(&mut app, &mut local, 284.0, 820..1000);
    let reading = |at: i64, bytes: u64, audio: u64| SentStats {
        timestamp_us: at,
        codec: None,
        layers: vec![SentLayer {
            rid: String::new(),
            width: 1280,
            height: 720,
            fps: 30.0,
            bytes_sent: bytes,
            frames_encoded: 900,
            active: true,
            encoder: "libvpx".to_owned(),
            hardware: false,
            limitation: QualityLimit::Cpu,
            scalability_mode: String::new(),
        }],
        source: Some((1920, 1080)),
        round_trip: Some(0.031),
        fraction_lost: Some(0.004),
        audio: Some(SentAudio {
            timestamp_us: at,
            bytes_sent: audio,
        }),
    };
    for stats in [
        reading(20_000_000, 10_000_000, 300_000),
        reading(21_000_000, 10_262_500, 316_000),
    ] {
        app.apply(CoreEvent::Voice(VoiceEvent::StreamStats {
            target: DetailsTarget::OwnScreenShare,
            stats: Some(TrackStats::Sent(stats)),
        }));
    }
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_details_sent", &image, DEFAULT_TOLERANCE);
}

/// "Grid view" (#935): ada's stream of `stream_tile_watching` and bob's, both watched, as
/// tiles of the grid as large as the others, each letterboxed at its own aspect (bob's
/// 4:3).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_grid_matches_golden() {
    let (app, local) = grid_with_two_streams();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_grid", &image, DEFAULT_TOLERANCE);
}

/// The call of `stream_tile_watching` with bob's 4:3 share watched too, in Grid view.
fn grid_with_two_streams() -> (App, Local) {
    use flaxative_core::voice::{CallLayout, VoiceSettingChange};
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;
    use fluxer_proto::stream::StreamKey;

    let (mut app, mut local) = watching_stream();
    local.call.sync(&app);
    let mut sharing = voice_state(BOB, "quiet-otter");
    sharing["self_mute"] = true.into();
    sharing["self_stream"] = true.into();
    voice_update(&mut app, sharing);
    let identity = format!("user_{BOB}_quiet-otter");
    app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
        identity: identity.clone(),
        sid: "TR_bob_screen".to_owned(),
        source: TrackSource::ScreenShare,
    }));
    let key = StreamKey::new(Some(common::GUILD), Some(HANGOUT), "quiet-otter");
    user(&mut app, UserAction::AddStream(key));
    app.apply(CoreEvent::Voice(VoiceEvent::VideoFrameInfo {
        identity,
        sid: "TR_bob_screen".to_owned(),
        width: 1024,
        height: 768,
    }));
    local.media.frames.publish(
        VideoKey::Remote {
            sid: "TR_bob_screen".to_owned(),
        },
        TestPattern::new(1024, 768).frame(12),
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(CallLayout::Grid)),
    );
    local.call.sync(&app);
    (app, local)
}

/// `stream_grid` with "Show non-video participants" off: the two watched streams alone,
/// side by side, as large as the call area allows.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_grid_streams_only_matches_golden() {
    use flaxative_core::voice::VoiceSettingChange;

    let (mut app, mut local) = grid_with_two_streams();
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShowNonVideoParticipants(false)),
    );
    local.call.sync(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_grid_streams_only", &image, DEFAULT_TOLERANCE);
}

/// The stream menu of the watched stream of `stream_tile_watching`, opened by a right-click
/// on its tile (Screen share plan, Task 27): "Stop watching", then "Mute" and the stream
/// volume, set to 150 %.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_menu_matches_golden() {
    use fluxer_proto::stream::StreamKey;

    let (mut app, mut local) = watching_stream();
    let key = StreamKey::new(Some(common::GUILD), Some(HANGOUT), "brisk-marten");
    user(
        &mut app,
        UserAction::SetStreamVolume {
            key: key.clone(),
            percent: 150,
        },
    );
    local.stream_menu = Some(flaxative_ui::screens::main::stream_menu::State {
        key,
        position: iced::Point::new(760.0, 260.0),
        submenu: None,
    });
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_menu", &image, DEFAULT_TOLERANCE);
}

/// The soundboard popout over the call (Voice plan, Task 19): Forked's sounds (one starred,
/// one the server marks unavailable) and the second guild's.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn soundboard_popout_matches_golden() {
    let mut app = in_hangout_call();
    user(&mut app, UserAction::OpenSoundboard);
    let sounds: Value = serde_json::from_str(include_str!(
        "../../../fixtures/rest/soundboard_sounds.json"
    ))
    .expect("the soundboard_sounds fixture");
    let mut forked: Vec<SoundboardSound> =
        serde_json::from_value(sounds["items"].clone()).expect("sounds");
    let extra = |guild: Snowflake, id: u64, name: &str, emoji: &str| -> SoundboardSound {
        serde_json::from_value(json!({
            "sound_id": id.to_string(),
            "guild_id": guild.to_string(),
            "name": name,
            "volume": 1.0,
            "emoji_name": emoji,
            "user_id": CHARLIE.to_string(),
            "available": true,
            "duration_ms": 1500,
            "content_type": "audio/ogg",
            "url": format!("https://media.fluxer.test/soundboard-sounds/{}/{id}.ogg", guild.0),
        }))
        .expect("a sound")
    };
    forked.extend([
        extra(common::GUILD, 1_554_260_000_000_000_103, "applause", "👏"),
        extra(common::GUILD, 1_554_260_000_000_000_104, "drumroll", "🥁"),
    ]);
    let second = Snowflake(1_554_245_914_976_059_393);
    for (guild_id, sounds) in [
        (common::GUILD, forked),
        (
            second,
            vec![extra(second, 1_554_260_000_000_000_201, "bonk", "🔨")],
        ),
    ] {
        app.apply(CoreEvent::Api(ApiResult::GuildSounds { guild_id, sounds }));
    }
    app.apply(CoreEvent::Api(ApiResult::DefaultSounds(Vec::new())));
    user(
        &mut app,
        UserAction::ToggleFavouriteSound(favourite_key(
            Some(common::GUILD),
            Snowflake(1_554_260_000_000_000_101),
        )),
    );
    let mut local = local_for(&app);
    local.soundboard.open = true;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("soundboard_popout", &image, DEFAULT_TOLERANCE);
}

/// The soundboard of `soundboard_popout_matches_golden`, Forked with its icon, a sound with
/// Forked's custom emoji (`fixtures/gateway/guild_emojis_update.json`, moved to Forked), the
/// popout open and its images loaded (Text chat 59).
fn soundboard_with_icons() -> (App, Local) {
    let mut app = in_hangout_call();
    user(&mut app, UserAction::OpenSoundboard);
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/guild_emojis_update.json"
    ))
    .expect("fixture frame");
    let mut data = frame["d"].clone();
    data["guild_id"] = json!(common::GUILD.to_string());
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch("GUILD_EMOJIS_UPDATE", data)
            .expect("an emoji update"),
    ));
    app.guilds
        .by_id
        .get_mut(&common::GUILD)
        .expect("Forked")
        .guild
        .icon = Some("5c0f1e2d3c4b5a69".to_owned());
    let sounds: Value = serde_json::from_str(include_str!(
        "../../../fixtures/rest/soundboard_sounds.json"
    ))
    .expect("the soundboard_sounds fixture");
    let mut forked: Vec<SoundboardSound> =
        serde_json::from_value(sounds["items"].clone()).expect("sounds");
    let extra = |guild: Snowflake, id: u64, name: &str, emoji: Value, emoji_id: Value| {
        serde_json::from_value::<SoundboardSound>(json!({
            "sound_id": id.to_string(),
            "guild_id": guild.to_string(),
            "name": name,
            "volume": 1.0,
            "emoji_name": emoji,
            "emoji_id": emoji_id,
            "user_id": CHARLIE.to_string(),
            "available": true,
            "duration_ms": 1500,
            "content_type": "audio/ogg",
            "url": format!("https://media.fluxer.test/soundboard-sounds/{}/{id}.ogg", guild.0),
        }))
        .expect("a sound")
    };
    forked.extend([
        extra(
            common::GUILD,
            1_554_260_000_000_000_103,
            "applause",
            json!("👏"),
            Value::Null,
        ),
        extra(
            common::GUILD,
            1_554_260_000_000_000_104,
            "wave",
            Value::Null,
            json!("1539982384693272577"),
        ),
    ]);
    let second = Snowflake(1_554_245_914_976_059_393);
    for (guild_id, sounds) in [
        (common::GUILD, forked),
        (
            second,
            vec![extra(
                second,
                1_554_260_000_000_000_201,
                "bonk",
                json!("🔨"),
                Value::Null,
            )],
        ),
    ] {
        app.apply(CoreEvent::Api(ApiResult::GuildSounds { guild_id, sounds }));
    }
    app.apply(CoreEvent::Api(ApiResult::DefaultSounds(Vec::new())));
    let mut local = local_for(&app);
    local.soundboard.open = true;
    common::load_fixture_images(&app, &mut local);
    (app, local)
}

/// The soundboard popout with the guild icons in the section titles, a custom emoji tile,
/// and each available tile's preview button beside its star (Text chat 59, #141).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn soundboard_popout_icons_preview_matches_golden() {
    let (app, local) = soundboard_with_icons();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("soundboard_popout_icons_preview", &image, DEFAULT_TOLERANCE);
}

/// The confirmation before the airhorn is deleted, over the popout (Text chat 59, #139).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn soundboard_delete_confirm_matches_golden() {
    let (app, mut local) = soundboard_with_icons();
    local.soundboard.confirm = Some(flaxative_ui::screens::main::soundboard::PendingDelete {
        guild_id: common::GUILD,
        sound_id: Snowflake(1_554_260_000_000_000_101),
    });
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("soundboard_delete_confirm", &image, DEFAULT_TOLERANCE);
}

/// The edit dialog of the airhorn (80 %, 📯) with the emoji grid open and searched for
/// "blob": Forked's custom emoji (Text chat 59, #140, #141).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn soundboard_edit_sound_matches_golden() {
    use flaxative_ui::screens::main::soundboard::edit;
    let (app, mut local) = soundboard_with_icons();
    let mut form = edit::Form::open(&app, common::GUILD, Snowflake(1_554_260_000_000_000_101))
        .expect("the airhorn");
    form.emoji.update(edit::EmojiMessage::Toggle);
    // Searched, so the grid holds Forked's custom emoji and no Unicode glyph, which the
    // system's fonts draw differently from machine to machine.
    form.emoji
        .update(edit::EmojiMessage::Query("blob".to_owned()));
    local.soundboard.edit = Some(form);
    common::load_fixture_images(&app, &mut local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("soundboard_edit_sound", &image, DEFAULT_TOLERANCE);
}

/// The trimmer the upload dialog opens on a 45 s file: its waveform, the first 30 s chosen
/// then the start dragged to 6 s (Text chat 59).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sound_trimmer_matches_golden() {
    use flaxative_ui::files::SoundOutline;
    use flaxative_ui::screens::main::soundboard::{trimmer, upload};
    let (app, mut local) = soundboard_with_icons();
    let (mut trim, request) = trimmer::State::new(
        trimmer::SOUNDBOARD,
        "long take.mp3".to_owned(),
        b"ID3 long take".to_vec().into(),
        Some("audio/mpeg".to_owned()),
    );
    // A deterministic waveform: swells and pauses.
    let peaks: Vec<f32> = (0..600u16)
        .map(|n| {
            let t = f32::from(n) / 600.0;
            let swell = (t * 37.0).sin().abs() * (t * 5.0).sin().abs();
            if (n / 75) % 4 == 3 {
                swell * 0.15
            } else {
                swell
            }
        })
        .collect();
    trimmer::update(
        &mut trim,
        request.answer(Ok(SoundOutline {
            duration: Duration::from_secs(45),
            channels: 2,
            peaks,
            truncated: false,
        })),
    );
    trimmer::update(
        &mut trim,
        trimmer::Message::MoveStart(Duration::from_secs(6)),
    );
    let mut form = upload::Form::new(common::GUILD);
    form.path = "/music/long take.mp3".to_owned();
    form.name = "long take".to_owned();
    form.trimmer = Some(trim);
    local.soundboard.upload = Some(form);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("sound_trimmer", &image, DEFAULT_TOLERANCE);
}

/// The participant menu of relay, opened from their row in the sidebar during the call
/// (Voice plan, Task 20). Charlie owns the guild: every moderation row shows.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn participant_menu_matches_golden() {
    let mut app = in_hangout_call();
    user(
        &mut app,
        UserAction::SetUserVolume {
            user_id: Snowflake(BOB),
            percent: 150,
        },
    );
    let mut local = local_for(&app);
    local.participant_menu = Some(flaxative_ui::screens::main::participant_menu::State {
        user_id: Snowflake(BOB),
        connection_id: Some("quiet-otter".to_owned()),
        position: iced::Point::new(170.0, 332.0),
        submenu: None,
        surface: flaxative_ui::screens::main::participant_menu::Surface::List,
    });
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("participant_menu", &image, DEFAULT_TOLERANCE);
}

/// The participant menu of `participant_menu` with "Entrance sound" open (Text chat 60):
/// "Mute entrance sound" and the entrance sound volume at 150 %
/// (`VoiceParticipantMenuData.tsx:423-440`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn participant_menu_entrance_submenu_matches_golden() {
    let mut app = in_hangout_call();
    user(
        &mut app,
        UserAction::SetEntranceListenerVolume {
            user_id: Snowflake(BOB),
            percent: 150,
        },
    );
    let mut local = local_for(&app);
    // The drawn row of "Entrance sound", the lines between the groups counted (#636 put
    // "View profile" and "Add note" before it).
    let model = flaxative_ui::screens::main::participant_menu::model(
        &app,
        Snowflake(BOB),
        Some("quiet-otter"),
    );
    let mut row = 0;
    let mut entrance = None;
    for (index, group) in model.groups.iter().enumerate() {
        if index > 0 {
            row += 1;
        }
        for entry in group {
            if matches!(
                entry,
                flaxative_ui::screens::main::participant_menu::Entry::Submenu { .. }
            ) && entrance.is_none()
            {
                entrance = Some(row);
            }
            row += 1;
        }
    }
    local.participant_menu = Some(flaxative_ui::screens::main::participant_menu::State {
        user_id: Snowflake(BOB),
        connection_id: Some("quiet-otter".to_owned()),
        position: iced::Point::new(170.0, 232.0),
        submenu: Some(entrance.expect("the \"Entrance sound\" row")),
        surface: flaxative_ui::screens::main::participant_menu::Surface::List,
    });
    let image = render(view(&app, &local), SIZE);
    let tolerance = DEFAULT_TOLERANCE;
    assert_matches_golden("participant_menu_entrance_submenu", &image, tolerance);
}

/// Settings → Voice & video → "Entrance sound" (Text chat 60), the section alone next to the
/// navigation: Forked's scope chosen with ta-da set here, the second guild under
/// "Community overrides", the dropdown, the resolved card, "Upload new" with the library
/// count and the library's two rows (`EntranceSoundSection.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_entrance_sound_matches_golden() {
    use flaxative_ui::screens::settings::voice_video::entrance;
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, nav};
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row, scrollable};
    use iced::{Fill, Padding};

    let mut app = basic_scenario();
    common::enable_entrance_sounds(&mut app);
    common::load_entrance_library(&mut app, common::entrance_library(true));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    let local = local_for(&app);
    let model = settings::model(&app);
    let section_model = entrance::model(&app, &local.settings.entrance);
    let section =
        entrance::view(&section_model, Some(&local.media.images)).map(SettingsMessage::Entrance);
    let page = container(scrollable(
        container(container(section).max_width(740.0).width(Fill))
            .center_x(Fill)
            .padding(Padding {
                top: 24.0,
                left: 32.0,
                right: 32.0,
                bottom: 24.0,
            }),
    ))
    .width(Fill)
    .height(Fill)
    .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    let image = render(view.map(flaxative_ui::UiMessage::Settings), SIZE);
    assert_matches_golden("settings_entrance_sound", &image, DEFAULT_TOLERANCE);
}

/// Settings → Voice & video (Voice plan, Task 21): the devices the audio engine listed, the
/// custom profile with push-to-talk on and a key recorded, the mic test running.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_voice_matches_golden() {
    let (app, local) = settings_voice_scene();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_voice", &image, DEFAULT_TOLERANCE);
}

/// The scene of `settings_voice_matches_golden`, also drawn in the light theme.
fn settings_voice_scene() -> (App, Local) {
    use flaxative_core::voice::{
        AudioDevice, AudioDevices, AudioEvent, DeviceId, TransmitMode, VoiceProcessingMode,
        VoiceSettingChange,
    };

    let mut app = basic_scenario();
    let device = |id: &str, name: &str, is_default: bool| AudioDevice {
        id: DeviceId(id.to_owned()),
        name: name.to_owned(),
        is_default,
    };
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![
            device("hw:0", "Built-in Microphone", true),
            device("usb:1", "Yeti Stereo Microphone", false),
        ],
        outputs: vec![device("hw:0,out", "Speakers", true)],
    })));
    for change in [
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Custom),
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
        VoiceSettingChange::PttKey(Some("KeyF".to_owned())),
        VoiceSettingChange::VadAutoSensitivity(false),
    ] {
        user(&mut app, UserAction::SetVoiceSetting(change));
    }
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    user(&mut app, UserAction::StartMicTest);
    app.apply(CoreEvent::Audio(AudioEvent::LocalLevel {
        rms: 0.05,
        gate_open: true,
        gate: None,
    }));
    let local = local_for(&app);
    (app, local)
}

/// Settings → Voice & video, the mic test with the activity threshold marked (Charles,
/// 2026-11-27): the custom profile, voice activity, the threshold set by hand at 40; the
/// test running twice, the level just below the mark (muted fill, the gate closed) and
/// above it (brand fill, the gate open). The sections alone next to the navigation, laid
/// out as the page lays out a panel.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_voice_mic_test_threshold_matches_golden() {
    use flaxative_core::voice::{
        AudioEvent, GateLevel, TransmitMode, VoiceProcessingMode, VoiceSettingChange,
        gate_threshold_rms,
    };
    use flaxative_ui::screens::settings::voice_video::mic_test;
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, nav};
    use flaxative_ui::theme::palette;
    use iced::widget::{column, container, row};
    use iced::{Fill, Padding};

    let mut app = basic_scenario();
    for change in [
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Custom),
        VoiceSettingChange::TransmitMode(TransmitMode::VoiceActivity),
        VoiceSettingChange::VadAutoSensitivity(false),
        VoiceSettingChange::VadThreshold(40),
    ] {
        user(&mut app, UserAction::SetVoiceSetting(change));
    }
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    user(&mut app, UserAction::StartMicTest);
    let threshold = gate_threshold_rms(40);
    let mut meter = |level_rms: f32| {
        let open = level_rms >= threshold;
        app.apply(CoreEvent::Audio(AudioEvent::LocalLevel {
            rms: if open { level_rms } else { 0.0 },
            gate_open: open,
            gate: Some(GateLevel {
                level_rms,
                threshold_rms: threshold,
            }),
        }));
        mic_test::view(&mic_test::model(&app.machine.voice)).map(SettingsMessage::Voice)
    };
    let below = meter(threshold * 0.6);
    let above = meter(threshold * 3.0);
    let model = settings::model(&app);
    let page = container(
        container(column![below, above].spacing(24))
            .max_width(740.0)
            .width(Fill),
    )
    .center_x(Fill)
    .padding(Padding {
        top: 24.0,
        left: 32.0,
        right: 32.0,
        bottom: 24.0,
    })
    .width(Fill)
    .height(Fill)
    .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    let image = render(view.map(flaxative_ui::UiMessage::Settings), SIZE);
    assert_matches_golden(
        "settings_voice_mic_test_threshold",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// Settings → Voice & video, the video section (Screen share plan, Task 28) on the fixture
/// instance (self-hosted, no premium, no higher-quality limit): "Screen share quality" and
/// "Frame rate" at 720p30, the instance's 720p30 note and the preset note, "Open advanced
/// media settings". The section is far down the page, so the frame is the settings
/// navigation and the section alone, laid out as the page lays out a panel.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_screenshare_matches_golden() {
    use flaxative_ui::screens::settings::voice_video::screenshare;
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, nav};
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row};
    use iced::{Fill, Padding};

    let mut app = basic_scenario();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    let model = settings::model(&app);
    let section = screenshare::view(&screenshare::model(&app)).map(SettingsMessage::ScreenShare);
    let page = container(container(section).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    let image = render(view.map(flaxative_ui::UiMessage::Settings), SIZE);
    assert_matches_golden("settings_screenshare", &image, DEFAULT_TOLERANCE);
}

/// Settings → Advanced (Screen share plan, Task 28): Experimental, then Media with VP9 and
/// VP8 encoded in software and H.264 in hardware ("Automatic (H.264)"), AV1 allowed (its
/// default since #1535, set here all the same), the preview-behaviour switches and
/// "Configure".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_advanced_media_matches_golden() {
    use flaxative_core::voice::{CodecCap, VideoCodec, VoiceSettingChange};

    let mut app = basic_scenario();
    app.apply(CoreEvent::Voice(VoiceEvent::CodecCapabilities {
        encode: vec![
            CodecCap {
                codec: VideoCodec::H264,
                hardware: true,
            },
            CodecCap {
                codec: VideoCodec::Vp9,
                hardware: false,
            },
            CodecCap {
                codec: VideoCodec::Vp8,
                hardware: false,
            },
        ],
        decode: vec![VideoCodec::Vp8, VideoCodec::Vp9],
    }));
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ScreenShareAv1(true)),
    );
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AdvancedSettings)),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_advanced_media", &image, DEFAULT_TOLERANCE);
}

/// The encoder controls dialog on a machine with two GPUs that encode (#857): "Encoding GPU"
/// under the original's three rows, the AMD iGPU picked.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_encoder_controls_gpus_matches_golden() {
    use flaxative_core::voice::{CodecCap, EncoderGpu, GpuKind, VideoCodec, VoiceSettingChange};

    let mut app = basic_scenario();
    app.apply(CoreEvent::Voice(VoiceEvent::CodecCapabilities {
        encode: vec![
            CodecCap {
                codec: VideoCodec::H264,
                hardware: true,
            },
            CodecCap {
                codec: VideoCodec::Vp8,
                hardware: false,
            },
        ],
        decode: vec![VideoCodec::Vp8],
    }));
    let igpu = "1002:13c0@0000:13:00.0";
    app.apply(CoreEvent::Voice(VoiceEvent::EncoderGpus(vec![
        EncoderGpu {
            id: "10de:2b85@0000:01:00.0".to_owned(),
            name: "NVIDIA GeForce RTX 5090".to_owned(),
            kind: GpuKind::Discrete,
            display: true,
            encoder: Some("nvenc".to_owned()),
        },
        EncoderGpu {
            id: igpu.to_owned(),
            name: "AMD Radeon 610M".to_owned(),
            kind: GpuKind::Integrated,
            display: false,
            encoder: Some("vaapi".to_owned()),
        },
    ])));
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::EncoderGpu(Some(igpu.to_owned()))),
    );
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AdvancedSettings)),
    );
    let mut local = local_for(&app);
    local.settings.encoder_controls = true;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_encoder_controls_gpus", &image, DEFAULT_TOLERANCE);
}

/// Ada calls while #general is open (Voice plan, Task 22): the incoming-call prompt in the
/// middle of the window.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn incoming_call_matches_golden() {
    let mut app = basic_scenario();
    call_create(&mut app, &[ADA], &[CHARLIE]);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("incoming_call", &image, DEFAULT_TOLERANCE);
}

/// The video widget (Screen share plan, Task 6) showing the test pattern: frame 42 of a 4:3
/// pattern, letterboxed (`Fit::Contain`) in the left half and cropped (`Fit::Cover`) in the
/// right half of the window.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn video_widget_pattern_matches_golden() {
    use flaxative_ui::widgets::video::{Fit, video};
    use flaxative_video::pattern::TestPattern;
    use flaxative_video::{FrameBus, VideoKey};
    use iced::Length;
    use iced::widget::{container, row};

    let bus = FrameBus::new();
    let key = VideoKey::Remote {
        sid: "TR_pattern".to_owned(),
    };
    bus.publish(key.clone(), TestPattern::new(640, 480).frame(42));
    let half = |fit| {
        container(video(&bus, key.clone(), fit))
            .width(Length::FillPortion(1))
            .height(Length::Fill)
            .into()
    };
    let view: flaxative_ui::Element<'_, flaxative_ui::UiMessage> =
        row([half(Fit::Contain), half(Fit::Cover)])
            .spacing(8)
            .into();
    let image = render(view, SIZE);
    assert_matches_golden("video_widget_pattern", &image, DEFAULT_TOLERANCE);
}

/// Code-block syntax highlighting (Text chat 9): #general of the basic scenario with a
/// Rust block (keywords, a doc comment, a string, numbers, a macro) and a Markdown block
/// (a heading, list markers, the fork's inline strong, emphasis, code and link) as its
/// newest messages.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn code_block_highlighted_matches_golden() {
    let mut messages = history();
    let with = |template: &Message, id: u64, timestamp: &str, content: &str| -> Message {
        let mut value = serde_json::to_value(template).expect("a message as JSON");
        value["id"] = json!((1_554_249_000_000_000_100 + id).to_string());
        value["timestamp"] = json!(timestamp);
        value["content"] = json!(content);
        serde_json::from_value(value).expect("a message")
    };
    let rust = with(
        &messages[4],
        0,
        "2026-11-11T13:58:00Z",
        "Here is the cap:\n```rust\n/// Reconnects with backoff, capped at two minutes.\n\
         fn backoff(attempt: u32) -> Duration {\n    \
         let secs = 2u64.saturating_pow(attempt).min(120);\n    \
         tracing::debug!(\"retry in {secs} s\");\n    \
         Duration::from_secs(secs)\n}\n```",
    );
    let markdown = with(
        &messages[6],
        1,
        "2026-11-11T13:59:00Z",
        "```md\n# Release notes\n- **Windows** runner is *faster*, see `ci.yml`\n\
         - [the PR](https://git.forked.io/charles/fluxer-native) has ~~no~~ details\n```",
    );
    messages.extend([rust, markdown]);
    let app = app_with_history(messages);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("code_block_highlighted", &image, DEFAULT_TOLERANCE);
}

/// A TypeScript code block (Daily use 10, #293): #general of the basic scenario with a `ts`
/// block (an import, an interface, a doc comment, an async function with a template string,
/// numbers and type annotations) as its newest message, highlighted with the original's
/// GitHub Dark colours instead of plain.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn code_block_typescript_matches_golden() {
    let mut messages = history();
    let mut value = serde_json::to_value(&messages[4]).expect("a message as JSON");
    value["id"] = json!("1554249000000000110");
    value["timestamp"] = json!("2026-11-11T13:58:00Z");
    value["content"] = json!(
        "The retry helper:\n```ts\nimport { sleep } from \"./time\";\n\n\
         interface Retry {\n  attempts: number;\n  label?: string;\n}\n\n\
         /** Retries `run`, waiting up to two minutes between tries. */\n\
         export async function retry<T>(run: () => Promise<T>, { attempts }: Retry): Promise<T> {\n  \
         for (let i = 0; i < attempts; i++) {\n    \
         try {\n      return await run();\n    } catch (err) {\n      \
         console.debug(`retry ${i + 1} in ${2 ** i} s`, err);\n      \
         await sleep(Math.min(2 ** i, 120) * 1000);\n    }\n  }\n  \
         throw new Error(\"gave up\");\n}\n```"
    );
    messages.push(serde_json::from_value(value).expect("a message"));
    let app = app_with_history(messages);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("code_block_typescript", &image, DEFAULT_TOLERANCE);
}

/// Opens the profile of `user` in the guild at `anchor` and answers it with `profile` (a
/// `fixtures/rest/user_profile*.json`, as the devserver serves it).
fn with_profile(
    app: &mut App,
    user_id: u64,
    anchor: flaxative_core::ProfileAnchor,
    profile: fluxer_proto::UserProfileResponse,
) {
    let guild_id = Some(common::GUILD);
    user(
        app,
        UserAction::OpenProfile {
            user_id: Snowflake(user_id),
            guild_id,
            anchor,
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(user_id),
        guild_id,
        profile: Box::new(profile),
    }));
}

/// Ada's profile from her member list row: the member's banner (her override in Forked), her
/// "Bug Hunter" badge (Daily use 38), her custom status, bio and pronouns, both "Member since"
/// dates, "Message"; at the window's right edge the popout flips to the row's left.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_popout_member_matches_golden() {
    let mut app = basic_scenario();
    let profile = serde_json::from_str(include_str!("../../../fixtures/rest/user_profile.json"))
        .expect("user_profile.json");
    let anchor = flaxative_core::ProfileAnchor {
        x: 1024.0,
        y: 132.0,
        width: 248.0,
        height: 40.0,
    };
    with_profile(&mut app, ADA, anchor, profile);
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("profile_popout_member", &image, DEFAULT_TOLERANCE);
}

/// Ada's profile from her member list row with the roles menu of "Add role" open over it
/// (#217, `ManageRolesMenuContent`): the community's roles as checkboxes with their dots,
/// hers checked.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_popout_roles_menu_matches_golden() {
    let mut app = basic_scenario();
    let profile = serde_json::from_str(include_str!("../../../fixtures/rest/user_profile.json"))
        .expect("user_profile.json");
    let anchor = flaxative_core::ProfileAnchor {
        x: 1024.0,
        y: 132.0,
        width: 248.0,
        height: 40.0,
    };
    with_profile(&mut app, ADA, anchor, profile);
    let mut local = local_with_badges(&app);
    let opened = flaxative_ui::screens::main::update(
        &mut local,
        flaxative_ui::screens::main::Message::Profile(
            flaxative_ui::screens::main::profile_popout::Message::AddRole {
                guild_id: common::GUILD,
                user_id: Snowflake(ADA),
                bounds: iced::Rectangle::new(
                    iced::Point::new(990.0, 420.0),
                    iced::Size::new(16.0, 16.0),
                ),
            },
        ),
        &app,
    );
    assert!(opened.is_empty());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("profile_popout_roles_menu", &image, DEFAULT_TOLERANCE);
}

/// Relay's profile from a message author: no banner, so the banner is the accent colour;
/// the BOT tag; no bio, no roles.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_popout_no_banner_matches_golden() {
    let mut app = basic_scenario();
    let mut profile: fluxer_proto::UserProfileResponse = serde_json::from_str(include_str!(
        "../../../fixtures/rest/user_profile_relay.json"
    ))
    .expect("user_profile_relay.json");
    // A member without overrides, as the server answers with a `guild_id`.
    profile.guild_member_profile = Some(fluxer_proto::GuildMemberProfile::default());
    let anchor = flaxative_core::ProfileAnchor {
        x: 344.0,
        y: 300.0,
        width: 40.0,
        height: 40.0,
    };
    with_profile(&mut app, BOB, anchor, profile);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("profile_popout_no_banner", &image, DEFAULT_TOLERANCE);
}

/// #Hangout as the screen-share scenario has it (Screen share plan, Task 22): ada sharing
/// her screen from her desktop, relay with her. Returns the key of ada's share.
fn streaming_hangout() -> (App, fluxer_proto::stream::StreamKey) {
    let mut app = basic_scenario();
    let mut ada = voice_state(ADA, "amber-kestrel");
    ada["self_stream"] = true.into();
    voice_update(&mut app, ada);
    voice_update(&mut app, voice_state(BOB, "quiet-otter"));
    let key = flaxative_core::selectors::stream_of(&app, Snowflake(ADA), "amber-kestrel")
        .expect("ada's share has a key");
    (app, key)
}

/// The LIVE badge at the end of ada's row, and the screen share badge on Forked's icon in
/// the guild rail.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sidebar_live_matches_golden() {
    let (app, _) = streaming_hangout();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("sidebar_live", &image, DEFAULT_TOLERANCE);
}

/// Ada's hover card open beside her row: her preview (frame 42 of the test pattern on the
/// `FrameBus`, dimmed), "Watch stream" and the double-click hint.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_hover_card_matches_golden() {
    use flaxative_video::pattern::TestPattern;
    use flaxative_video::{FrameBus, VideoKey};
    use iced::{Point, Rectangle, Size};

    let (mut app, key) = streaming_hangout();
    user(&mut app, UserAction::RequestStreamPreview(key.clone()));
    app.apply(CoreEvent::Api(ApiResult::StreamPreview {
        key: key.clone(),
        found: true,
    }));
    let bus = FrameBus::new();
    bus.publish(
        VideoKey::Preview {
            stream_key: key.to_string(),
        },
        TestPattern::new(640, 360).frame(42),
    );
    let mut local = local_for(&app);
    local.stream_hover.frames = Some(bus);
    // Ada's row in the sidebar, in window coordinates.
    local.stream_hover.open(
        key,
        Rectangle::new(Point::new(96.0, 367.0), Size::new(288.0, 32.0)),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_hover_card", &image, DEFAULT_TOLERANCE);
}

/// The call of `call_view_4` while charlie shares his screen (Screen share plan, Task 25):
/// the published share, the own tile's LIVE badge.
fn sharing_hangout_call() -> App {
    use flaxative_core::voice::{
        CaptureCapabilities, CaptureEvent, CaptureSourceInfo, CaptureSources, SourceChoice,
        SourceKind,
    };
    let mut app = in_hangout_call();
    app.apply(CoreEvent::Capture(CaptureEvent::Sources(CaptureSources {
        sources: vec![CaptureSourceInfo {
            id: "screen-1".to_owned(),
            kind: SourceKind::Screen,
            title: "Screen 1".to_owned(),
            app_name: None,
            pid: None,
            hints: Default::default(),
        }],
        capabilities: CaptureCapabilities {
            in_app_picker: true,
            window_audio: true,
        },
    })));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 1920,
        height: 1080,
    }));
    for (sid, source) in [
        ("TR_my_video", TrackSource::ScreenShare),
        ("TR_my_audio", TrackSource::ScreenShareAudio),
    ] {
        let share = app
            .voice
            .streams
            .own_share()
            .expect("the share is publishing");
        app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
            sid: sid.to_owned(),
            source,
            publication: LocalPublication::Share(share),
        }));
    }
    let mut state = voice_state(CHARLIE, "amber-kestrel");
    state["self_stream"] = true.into();
    state["viewer_stream_keys"] = json!([format!("{}:{HANGOUT}:amber-kestrel", common::GUILD)]);
    voice_update(&mut app, state);
    app
}

/// The control bar while sharing (Screen share plan, Task 25): the button in
/// `--vc-success`, the caret's active-share menu open ("Stop streaming", "Change stream",
/// "Stream quality" with its submenu, "Share stream audio", "Screen share settings").
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn control_bar_sharing_matches_golden() {
    use flaxative_ui::screens::main::screenshare::{MenuOrigin, MenuState};
    let app = sharing_hangout_call();
    let mut local = local_for(&app);
    local.screenshare.menu = Some(MenuState {
        origin: MenuOrigin::ControlBar,
        anchor: iced::Point::new(711.0, 480.0),
        submenu: Some(2),
        premium_notice: false,
    });
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("control_bar_sharing", &image, DEFAULT_TOLERANCE);
}

/// The stream settings menu of the control bar's caret before sharing (Screen share plan,
/// Task 25): the custom mode, so "Resolution" and "Frame rate" show; the resolutions open.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_settings_menu_matches_golden() {
    use flaxative_core::voice::{StreamingMode, VoiceSettingChange};
    use flaxative_ui::screens::main::screenshare::{MenuOrigin, MenuState};
    let mut app = in_hangout_call();
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::StreamingMode(StreamingMode::Custom)),
    );
    let mut local = local_for(&app);
    local.screenshare.menu = Some(MenuState {
        origin: MenuOrigin::ControlBar,
        anchor: iced::Point::new(711.0, 300.0),
        submenu: Some(5),
        premium_notice: false,
    });
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_settings_menu", &image, DEFAULT_TOLERANCE);
}

/// The call of `call_view_4` before sharing, the sound server's nodes listed as the fake
/// capture backend lists them (Firefox and mpv playing, the speakers), mpv left out of the
/// system mix; the caret's stream settings menu open with the submenu whose label starts
/// with `submenu` open beside it (Text chat 53).
fn stream_menu_with_audio(submenu: &str) -> (App, Local) {
    use flaxative_core::voice::{AudioNode, AudioSourceMatch, CaptureEvent, VoiceSettingChange};
    use flaxative_ui::screens::main::screenshare::{self, MenuOrigin, MenuState};
    let mut app = in_hangout_call();
    let node = |props: &[(&str, &str)]| {
        AudioNode(
            props
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
        )
    };
    app.apply(CoreEvent::Capture(CaptureEvent::AudioTargets(Some(vec![
        node(&[
            ("media.class", "Stream/Output/Audio"),
            ("application.name", "Firefox"),
            ("application.process.id", "4242"),
        ]),
        node(&[
            ("media.class", "Stream/Output/Audio"),
            ("application.name", "mpv"),
            ("application.process.id", "4343"),
        ]),
        node(&[
            ("media.class", "Audio/Sink"),
            ("node.name", "alsa_output.pci-0000_00_1f.3.analog-stereo"),
            ("node.description", "Speakers"),
        ]),
    ]))));
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::AudioExcludeSources(vec![
            AudioSourceMatch::from_props([("application.name", "mpv")]),
        ])),
    );
    let mut local = local_for(&app);
    local.screenshare.menu = Some(MenuState {
        origin: MenuOrigin::ControlBar,
        anchor: iced::Point::new(600.0, 150.0),
        submenu: None,
        premium_notice: false,
    });
    let model = screenshare::menu(&app, &local.screenshare).expect("the menu is open");
    let index = model
        .entries
        .iter()
        .position(|entry| {
            matches!(entry, screenshare::Entry::Submenu { label, .. } if label.starts_with(submenu))
        })
        .expect("the submenu");
    if let Some(menu) = local.screenshare.menu.as_mut() {
        menu.submenu = Some(index);
    }
    (app, local)
}

/// The Linux "Audio sources" submenu of the stream settings menu (Text chat 53):
/// "Audio sources: Entire system", the "Capture" radios, "Include apps", "Exclude from
/// system" with mpv checked, "Refresh audio sources" (`AudioSourcePickerLinux.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_menu_audio_sources_matches_golden() {
    let (app, local) = stream_menu_with_audio("Audio sources");
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_menu_audio_sources", &image, DEFAULT_TOLERANCE);
}

/// The same menu with "Audio settings" open: the seven switches at their defaults
/// (`StreamSettingsMenuContent.tsx:1068-1170`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_menu_audio_settings_matches_golden() {
    let (app, local) = stream_menu_with_audio("Audio settings");
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_menu_audio_settings", &image, DEFAULT_TOLERANCE);
}

/// Settings → Voice & video, "Input and output" alone next to the navigation, with PipeWire
/// devices listed (Text chat 53, audio spec §3.2): "Linux default (Built-in Microphone)"
/// and "Linux default (Speakers)".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_devices_linux_default_matches_golden() {
    use flaxative_core::voice::{AudioDevice, AudioDevices, AudioEvent, DeviceId};
    use flaxative_ui::screens::settings::voice_video::devices;
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, nav};
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row};
    use iced::{Fill, Padding};

    let mut app = basic_scenario();
    let device = |id: &str, name: &str, is_default: bool| AudioDevice {
        id: DeviceId(id.to_owned()),
        name: name.to_owned(),
        is_default,
    };
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![
            device("pipewire:usb-yeti", "Yeti Stereo Microphone", false),
            device("pipewire:builtin-mic", "Built-in Microphone", true),
        ],
        outputs: vec![
            device("pipewire:hdmi", "HDMI Output", false),
            device("pipewire:speakers", "Speakers", true),
        ],
    })));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    let model = settings::model(&app);
    let section =
        devices::view(&devices::model(&app.voice, &app.machine.voice)).map(SettingsMessage::Voice);
    let page = container(container(section).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    let image = render(view.map(flaxative_ui::UiMessage::Settings), SIZE);
    assert_matches_golden("voice_devices_linux_default", &image, DEFAULT_TOLERANCE);
}

/// The call of `call_view_4` with the source picker open, as the fake capture backend
/// (`flaxative_capture::fake`, the devserver `screenshare` scenario's) lists its sources: two
/// screens and two windows, each window's thumbnail a frame of the test pattern on the
/// `FrameBus` (one of them none yet: its placeholder icon).
fn picking_hangout_call(in_app_picker: bool) -> App {
    use flaxative_core::voice::{
        CaptureCapabilities, CaptureEvent, CaptureSourceInfo, CaptureSources, SourceKind,
    };
    let mut app = in_hangout_call();
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    let source = |id: &str, kind, title: &str, app_name: Option<&str>, pid| CaptureSourceInfo {
        id: id.to_owned(),
        kind,
        title: title.to_owned(),
        app_name: app_name.map(str::to_owned),
        pid,
        hints: Default::default(),
    };
    let listed = CaptureSources {
        sources: vec![
            source("screen:0", SourceKind::Screen, "Screen 1", None, None),
            source("screen:1", SourceKind::Screen, "Screen 2", None, None),
            source(
                "window:100",
                SourceKind::Window,
                "Notes - todo.txt",
                Some("Notes"),
                Some(4100),
            ),
            source(
                "window:101",
                SourceKind::Window,
                "Music Player",
                Some("Music"),
                Some(4200),
            ),
        ],
        capabilities: CaptureCapabilities {
            in_app_picker: true,
            window_audio: true,
        },
    };
    app.apply(CoreEvent::Capture(CaptureEvent::Sources(listed.clone())));
    if !in_app_picker {
        // Wayland: the backend has no in-app picker (the store would hand the choice to the
        // portal at once; the picker shows what the original shows there).
        app.voice.streams.capture_sources = Some(CaptureSources {
            sources: Vec::new(),
            capabilities: CaptureCapabilities {
                in_app_picker: false,
                window_audio: false,
            },
        });
    }
    app
}

/// The source picker on its "Applications" tab (Screen share plan, Task 26): two window
/// cards, the first with a test-pattern thumbnail, the second with its placeholder; the
/// footer's summary, previews notice and gear (`ScreenSharePickerModal.{tsx,module.css}`,
/// `PickerCardButton.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn picker_windows_matches_golden() {
    use flaxative_video::pattern::TestPattern;
    use flaxative_video::{FrameBus, VideoKey};
    let app = picking_hangout_call(true);
    let mut local = local_for(&app);
    let bus = FrameBus::new();
    bus.publish(
        VideoKey::Source {
            id: "window:100".to_owned(),
        },
        TestPattern::new(480, 270).frame(42),
    );
    local.screenshare.picker.frames = Some(bus);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("picker_windows", &image, DEFAULT_TOLERANCE);
}

/// The source picker under Wayland (Screen share plan, Task 26): no in-app picker, so the
/// "Applications" tab shows the native-picker state with "Open system picker"
/// (`NativeDisplayPickerState.tsx`, `useNativePickerCopy.ts`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn picker_wayland_matches_golden() {
    let app = picking_hangout_call(false);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("picker_wayland", &image, DEFAULT_TOLERANCE);
}

/// The capture devices of the Capture card screens (Capture card plan, Task 6): a capture
/// card and a webcam as the camera back end lists them (the system default first, not
/// shown), a microphone and the card's own input, the card paired with its input.
fn with_capture_devices(app: &mut App) {
    use flaxative_core::voice::camera::{CameraDeviceInfo, CameraEvent};
    use flaxative_core::voice::{AudioDevice, AudioDevices, AudioEvent, CaptureEvent, DeviceId};
    let id = |id: &str| DeviceId(id.to_owned());
    app.apply(CoreEvent::Camera(CameraEvent::Devices(vec![
        CameraDeviceInfo {
            id: DeviceId::system_default(),
            name: "Default".to_owned(),
        },
        CameraDeviceInfo {
            id: id(CAPTURE_CARD),
            name: "Game Capture HD60 X".to_owned(),
        },
        CameraDeviceInfo {
            id: id(WEBCAM),
            name: "Integrated Camera".to_owned(),
        },
    ])));
    let input = |device: &str, name: &str, is_default| AudioDevice {
        id: id(device),
        name: name.to_owned(),
        is_default,
    };
    app.apply(CoreEvent::Audio(AudioEvent::Devices(AudioDevices {
        inputs: vec![
            input("default", "Default", true),
            input(
                "pipewire:alsa_input.usb-Acme_Microphone-00.mono-fallback",
                "Yeti Stereo Microphone",
                false,
            ),
            input(CAPTURE_CARD_INPUT, "Game Capture HD60 X Audio", false),
        ],
        outputs: Vec::new(),
    })));
    app.apply(CoreEvent::Capture(CaptureEvent::DevicePairs(vec![(
        id(CAPTURE_CARD),
        CAPTURE_CARD_INPUT.to_owned(),
    )])));
}

const CAPTURE_CARD: &str = "/dev/v4l/by-id/usb-Acme_Game_Capture_HD60_X_SN42-video-index0";
const CAPTURE_CARD_INPUT: &str =
    "pipewire:alsa_input.usb-Acme_Game_Capture_HD60_X_SN42-02.analog-stereo";
const WEBCAM: &str = "/dev/v4l/by-id/usb-Acme_Integrated_Camera-video-index0";

/// The picker of `picker_windows` on its "Devices" tab, the capture devices listed.
fn picking_devices() -> (App, Local) {
    use flaxative_ui::screens::main::screenshare::picker::Tab;
    let mut app = picking_hangout_call(true);
    with_capture_devices(&mut app);
    let mut local = local_for(&app);
    local.screenshare.picker.tab = Tab::Devices;
    (app, local)
}

/// `picking_devices` with the card selected: its preview (frame 42 of the test pattern on
/// the `FrameBus` under `VideoKey::DevicePreview`) in its lit card.
fn picking_devices_selected() -> (App, Local) {
    use flaxative_core::voice::DeviceId;
    use flaxative_video::pattern::TestPattern;
    use flaxative_video::{FrameBus, VideoKey};
    let (mut app, mut local) = picking_devices();
    user(
        &mut app,
        UserAction::PreviewShareDevice(Some(DeviceId(CAPTURE_CARD.to_owned()))),
    );
    let bus = FrameBus::new();
    bus.publish(
        VideoKey::DevicePreview,
        TestPattern::new(1280, 720).frame(42),
    );
    local.screenshare.picker.frames = Some(bus);
    (app, local)
}

/// The source picker on its "Devices" tab (Capture card plan, Task 6): the HDCP hint, the
/// card and the webcam by name with their placeholder, the footer's device summary
/// ("Gaming", the sound "Device audio only" before a selection) and the disabled "Stream"
/// (`ScreenSharePickerModal.tsx:1138-1263,1529-1538`, `PickerCardButton.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn picker_devices_matches_golden() {
    let (app, local) = picking_devices();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("picker_devices", &image, DEFAULT_TOLERANCE);
}

/// The same with the card selected: its preview in the card with the lit border, "Stream"
/// enabled, the summary's sound "Device audio (Game Capture HD60 X Audio)".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn picker_devices_selected_matches_golden() {
    let (app, local) = picking_devices_selected();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("picker_devices_selected", &image, DEFAULT_TOLERANCE);
}

/// The "Devices" tab with no camera listed: the original's desktop empty state
/// (`useDeviceEmptyStateCopy.ts`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn picker_devices_empty_matches_golden() {
    use flaxative_core::voice::camera::CameraEvent;
    use flaxative_ui::screens::main::screenshare::picker::Tab;
    let mut app = picking_hangout_call(true);
    app.apply(CoreEvent::Camera(CameraEvent::Devices(Vec::new())));
    let mut local = local_for(&app);
    local.screenshare.picker.tab = Tab::Devices;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("picker_devices_empty", &image, DEFAULT_TOLERANCE);
}

/// The "Devices" tab while the webcam is the camera: its card faded and not clickable,
/// "In use as your camera" under its name (Capture card spec §3).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn picker_devices_in_use_as_camera_matches_golden() {
    use flaxative_core::voice::DeviceId;
    use flaxative_core::voice::camera::CameraAction;
    use flaxative_ui::screens::main::screenshare::picker::Tab;
    let mut app = picking_hangout_call(true);
    with_capture_devices(&mut app);
    user(
        &mut app,
        UserAction::Camera(CameraAction::SelectDevice(DeviceId(WEBCAM.to_owned()))),
    );
    user(&mut app, UserAction::Camera(CameraAction::Toggle));
    let mut local = local_for(&app);
    local.screenshare.picker.tab = Tab::Devices;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("picker_devices_in_use_as_camera", &image, DEFAULT_TOLERANCE);
}

/// The selected card of `picker_devices_selected` after 3 s without a frame: "No picture
/// from this device. Check that the source is on and that HDCP is off." over its preview
/// (Capture card spec §6).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn picker_devices_no_picture_matches_golden() {
    use flaxative_core::voice::CaptureEvent;
    let (mut app, local) = picking_devices_selected();
    app.apply(CoreEvent::Capture(CaptureEvent::Stalled));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("picker_devices_no_picture", &image, DEFAULT_TOLERANCE);
}

/// Under Wayland (no in-app picker), "Share a capture device…" opened the picker with the
/// Devices alone: no tabs, the cards, the footer (Capture card spec §3, D7).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn picker_devices_only_modal_matches_golden() {
    use flaxative_core::voice::{CaptureCapabilities, CaptureEvent, CaptureSources};
    let mut app = in_hangout_call();
    app.apply(CoreEvent::Capture(CaptureEvent::Sources(CaptureSources {
        sources: Vec::new(),
        capabilities: CaptureCapabilities {
            in_app_picker: false,
            window_audio: false,
        },
    })));
    with_capture_devices(&mut app);
    user(&mut app, UserAction::OpenDevicePicker { switch: false });
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("picker_devices_only_modal", &image, DEFAULT_TOLERANCE);
}

/// The picker's gear on the "Devices" tab: the stream settings for a capture device, no
/// "Screen share" mode, "Capture device audio", the "Audio device" submenu open with
/// "Device audio only" and its subtext, the inputs by name and "Listen to this device"
/// (`StreamSettingsMenuContent.tsx:850-915`; Capture card spec §5.4).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_menu_audio_device_matches_golden() {
    use flaxative_ui::screens::main::screenshare::{self, MenuOrigin, MenuState};
    let (app, mut local) = picking_devices();
    local.screenshare.menu = Some(MenuState {
        origin: MenuOrigin::Picker,
        anchor: iced::Point::new(760.0, 260.0),
        submenu: None,
        premium_notice: false,
    });
    let model = screenshare::menu(&app, &local.screenshare).expect("the menu is open");
    let index = model
        .entries
        .iter()
        .position(|entry| {
            matches!(entry, screenshare::Entry::Submenu { label, .. } if label == "Audio device")
        })
        .expect("the submenu");
    if let Some(menu) = local.screenshare.menu.as_mut() {
        menu.submenu = Some(index);
    }
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_menu_audio_device", &image, DEFAULT_TOLERANCE);
}

/// The call of `call_view_4` while charlie streams the capture card and it has sent no
/// frame for 3 s: his own stream tile says "No picture from this device. …" and that his
/// stream is still live (Capture card spec §6).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stream_tile_no_picture_matches_golden() {
    use flaxative_core::voice::{CaptureEvent, DeviceId, SourceChoice};
    let mut app = in_hangout_call();
    with_capture_devices(&mut app);
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Device(DeviceId(CAPTURE_CARD.to_owned()))),
    );
    app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 1920,
        height: 1080,
    }));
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
    let mut state = voice_state(CHARLIE, "amber-kestrel");
    state["self_stream"] = true.into();
    voice_update(&mut app, state);
    app.apply(CoreEvent::Capture(CaptureEvent::Stalled));
    assert!(flaxative_core::voice::stream::no_picture(&app));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("stream_tile_no_picture", &image, DEFAULT_TOLERANCE);
}

/// Rich text with emoji images (Text chat 8): Twemoji SVGs and a custom emoji in a 480 px
/// column, the emoji stand-ins being simple SVGs and a gradient (the real Twemoji files are on
/// the instance's static CDN, not in the repository).
fn rich_text_with_emoji(
    contents: &[&str],
) -> flaxative_ui::Element<'static, flaxative_ui::UiMessage> {
    rich_text_column(contents, None)
}

/// [`rich_text_with_emoji`], drawn as messages whose text is selectable, with these
/// selections (#946).
fn rich_text_column(
    contents: &[&str],
    selections: Option<&[Option<flaxative_ui::widgets::text_selection::Marks>]>,
) -> flaxative_ui::Element<'static, flaxative_ui::UiMessage> {
    let name = |id: Snowflake| {
        if id.0 == 1 {
            "ada".to_owned()
        } else {
            "general".to_owned()
        }
    };
    rich_text_column_named(contents, selections, &name)
}

/// [`rich_text_column`] with the users, channels and roles mentioned named by `name`, and the
/// emoji in those names loaded as images too, as the main screen asks for them (#1566).
fn rich_text_column_named(
    contents: &[&str],
    selections: Option<&[Option<flaxative_ui::widgets::text_selection::Marks>]>,
    name: &dyn Fn(Snowflake) -> String,
) -> flaxative_ui::Element<'static, flaxative_ui::UiMessage> {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use flaxative_ui::images::{Images, LoadedImage};
    use flaxative_ui::theme::Theme;
    use flaxative_ui::widgets::emoji::EmojiImages;
    use flaxative_ui::widgets::rich_text::{self, RenderCtx, parse_message};
    use iced::widget::{Column, container};

    let well_known: fluxer_proto::WellKnown =
        serde_json::from_str(include_str!("../../../fixtures/rest/well_known.json"))
            .expect("the well-known fixture");
    let endpoints = well_known.endpoints;
    let palette = [
        "#ffcc4d", "#dd2e44", "#55acee", "#78b159", "#aa8dd8", "#f4900c",
    ];
    let mut images = Images::default();
    let mut drawn = Vec::new();
    for (index, content) in contents.iter().enumerate() {
        let nodes = parse_message(content);
        let (users, roles) = rich_text::mentions(&nodes);
        let names: Vec<String> = users.into_iter().chain(roles).map(name).collect();
        let in_names = names
            .iter()
            .flat_map(|name| flaxative_ui::widgets::emoji_text::wanted(name, &endpoints));
        for url in rich_text::wanted(&nodes, &endpoints)
            .into_iter()
            .chain(in_names)
        {
            let image = if url.path().ends_with(".svg") {
                let fill = palette[url.path().len() % palette.len()];
                let svg = format!(
                    "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 36 36'>\
                     <circle cx='18' cy='18' r='17' fill='{fill}'/>\
                     <circle cx='12' cy='14' r='3' fill='#664500'/>\
                     <circle cx='24' cy='14' r='3' fill='#664500'/>\
                     <path d='M10 22 Q18 30 26 22' stroke='#664500' stroke-width='2.5' fill='none'/>\
                     </svg>"
                );
                LoadedImage::Svg(Arc::from(svg.into_bytes()))
            } else {
                LoadedImage::Still(image::RgbaImage::from_fn(128, 128, |x, y| {
                    let shade = u8::try_from((x + y) / 2).unwrap_or(u8::MAX);
                    image::Rgba([shade, 120, 255 - shade, 255])
                }))
            };
            images.insert(url, image);
        }
        drawn.push((index, nodes));
    }
    let revealed = BTreeSet::new();
    let none = |_: Snowflake| None;
    let ctx = RenderCtx {
        resolve_user: name,
        resolve_channel: name,
        resolve_role: name,
        resolve_role_color: &none,
        revealed_spoilers: &revealed,
        utc_offset: time::UtcOffset::UTC,
        now_unix: 0,
        emoji: Some(EmojiImages {
            images: &images,
            endpoints: &endpoints,
            elapsed: Duration::ZERO,
        }),
        animate_emoji: false,
        display: Default::default(),
    };
    let column = Column::with_children(drawn.into_iter().map(|(index, nodes)| {
        let drawn = match selections {
            Some(selections) => rich_text::rich_text_selectable(
                &nodes,
                &ctx,
                selections.get(index).copied().flatten(),
            ),
            None => rich_text::rich_text(&nodes, &ctx),
        };
        drawn.map(|_| flaxative_ui::UiMessage::Tick(std::time::Instant::now()))
    }))
    .spacing(16)
    .width(480);
    container(column)
        .padding(24)
        .width(iced::Length::Fill)
        .height(iced::Length::Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_primary.into()),
            ..container::Style::default()
        })
        .into()
}

/// #1566: mention pills whose names have Unicode emoji, each drawn as one pill with its
/// emoji as the (stand-in) Twemoji picture, not the font's glyph: a user's ("@🎉 ada") and a
/// role's ("@🎨 artists", drawn as a channel's is, #655), next to a plain user pill and
/// wrapping in the 480 px column.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rich_text_mention_emoji_matches_golden() {
    // A pill with emoji measures its name while the view is built (#1511).
    flaxative_ui::testing::load_fonts();
    let name = |id: Snowflake| match id.0 {
        1 => "\u{1F389} ada".to_owned(),
        2 => "grace".to_owned(),
        4 => "\u{1F3A8} artists".to_owned(),
        _ => "someone".to_owned(),
    };
    let view = rich_text_column_named(
        &[
            "Thanks <@1> for the release notes, and <@2> for the review!",
            "<@1> moved the thread; ping <@&4> when the new icons are in, and <@1> will \
             merge them before the release.",
        ],
        None,
        &name,
    );
    let image = render(view, SIZE);
    assert_matches_golden("rich_text_mention_emoji", &image, DEFAULT_TOLERANCE);
}

/// Emoji inside text: Unicode emoji, shortcodes with a skin tone and a custom emoji at 1.5 em,
/// on the baseline next to a mention pill, bold text and a link, wrapping in a 480 px column.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rich_text_emoji_matches_golden() {
    let view = rich_text_with_emoji(&[
        "Shipped it 🎉 thanks <@1>! :thumbsup::skin-tone-3:",
        "The custom one <:blob:1533494601170563073> sits on the baseline, **bold ❤️ too**, \
         and a [link 🔗](https://fluxer.forked.io) after it, then the line wraps around 😄 😄 😄 \
         as the column ends.",
    ]);
    let image = render(view, SIZE);
    assert_matches_golden("rich_text_emoji", &image, DEFAULT_TOLERANCE);
}

/// Jumbo emoji: a message of only emoji (Unicode and custom) at 3 rem, then the same emoji
/// with a word, at 1.5 em.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rich_text_jumbo_matches_golden() {
    let view = rich_text_with_emoji(&[
        "🎉 😄 <:blob:1533494601170563073>",
        "🎉 😄 <:blob:1533494601170563073> nice",
    ]);
    let image = render(view, SIZE);
    assert_matches_golden("rich_text_jumbo", &image, DEFAULT_TOLERANCE);
}

/// A selection from (block, character) `anchor` to `focus` (#946).
fn marks(
    anchor: (usize, usize),
    focus: (usize, usize),
) -> Option<flaxative_ui::widgets::text_selection::Marks> {
    use flaxative_ui::widgets::text_selection::{Marks, TextPos};
    Some(Marks {
        anchor: TextPos::new(anchor.0, anchor.1),
        focus: TextPos::new(focus.0, focus.1),
        dragging: false,
    })
}

/// Selected message text (#946): a paragraph drawn by iced's `rich_text` (no emoji, no
/// mention) wrapping in a 480 px column, selected from the middle of its first line to the
/// middle of its second, in `--text-selection` behind the glyphs; then the same text
/// selected backwards over its line break.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn text_selection_wrapped_matches_golden() {
    let text = "The release went out this morning, and the reconnect fix is in it: a \
                client that loses the gateway now waits two minutes at most before it tries \
                again.";
    let lines = "first line\nsecond line with **bold** and a [link](https://fluxer.forked.io)";
    let view = rich_text_column(
        &[text, lines],
        Some(&[marks((0, 24), (0, 95)), marks((0, 30), (0, 6))]),
    );
    let image = render(view, SIZE);
    assert_matches_golden("text_selection_wrapped", &image, DEFAULT_TOLERANCE);
}

/// Selected message text over emoji and a mention (#946): the inline flow's highlight covers
/// the Unicode and custom emoji's boxes and the mention pill, from inside a word to inside
/// another, across the paragraph's wrap.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn text_selection_emoji_mention_matches_golden() {
    let view = rich_text_column(
        &[
            "Shipped it 🎉 thanks <@1>! <:blob:1533494601170563073> and a [link 🔗](https://fluxer.forked.io) \
             that wraps around 😄 as the column ends.",
        ],
        Some(&[marks((0, 5), (0, 70))]),
    );
    let image = render(view, SIZE);
    assert_matches_golden("text_selection_emoji_mention", &image, DEFAULT_TOLERANCE);
}

/// Selected code (#946): a highlighted Rust block selected from inside its first line to
/// inside its second (the language label is not part of the text).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn text_selection_code_block_matches_golden() {
    let view = rich_text_column(
        &[
            "Here is the cap:\n```rust\nfn backoff(attempt: u32) -> Duration {\n    \
           let secs = 2u64.saturating_pow(attempt).min(120);\n    \
           Duration::from_secs(secs)\n}\n```",
        ],
        Some(&[marks((1, 3), (1, 75))]),
    );
    let image = render(view, SIZE);
    assert_matches_golden("text_selection_code_block", &image, DEFAULT_TOLERANCE);
}

/// The DM list of the devserver `textchat` scenario (Text chat 32): the "Direct messages"
/// header with "Create DM", the DM with ada open, the group "Weekend plans" with its avatar
/// cluster and "3 members" under the pointer (its X shown).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn dm_list_matches_golden() {
    let mut app = common::textchat_app(None);
    user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    let mut local = local_for(&app);
    local
        .media
        .hover(flaxative_ui::screens::main::media::Hovered::Dm(
            common::GROUP_DM,
        ));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("dm_list", &image, DEFAULT_TOLERANCE);
}

/// The DM list while ada types in her DM and in the group "Weekend plans" (#383): both
/// status dots become the typing pill with its three dots (`DMListItem.tsx` `isTyping`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn dm_list_typing_matches_golden() {
    let mut app = common::textchat_app(None);
    user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    for channel in [common::DM_ADA, common::GROUP_DM] {
        app.apply(CoreEvent::Gateway(
            fluxer_proto::GatewayEvent::TypingStart {
                channel_id: channel,
                user_id: Snowflake(common::ADA),
                timestamp: 1_794_492_130,
                guild_id: None,
            },
        ));
    }
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("dm_list_typing", &image, DEFAULT_TOLERANCE);
}

/// The guild rail of the devserver `textchat` scenario with Forked open while two
/// conversations have unread messages (#783, `GuildListDMItem.tsx`): above the communities,
/// the group "Weekend plans" (grace wrote last; its avatar cluster, badge 1), then the DM with
/// ada (two messages, badge 2), each with its unread pill.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_unread_dms_matches_golden() {
    let mut app = common::textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    // READY's ada and grace.
    let ada = json!({
        "id": ADA.to_string(), "username": "ada", "discriminator": "0000",
        "global_name": "Ada L.", "avatar": "2b7c9e1f0a3d4c56", "avatar_color": 15_548_997,
    });
    let grace = json!({
        "id": "1554240000000000004", "username": "grace", "discriminator": "0000",
        "global_name": "Grace H.", "avatar": "5e1a7c3b9d2f4a60", "avatar_color": 10_181_046,
    });
    let written = [
        (common::DM_ADA, &ada, "are you around?"),
        (common::DM_ADA, &ada, "the build is green"),
        (common::GROUP_DM, &grace, "saturday then?"),
    ];
    for (n, (channel, author, content)) in (1u64..).zip(written) {
        let d = json!({
            "id": (1_554_270_000_000_000_000 + (n << 22)).to_string(),
            "channel_id": channel.to_string(),
            "author": author,
            "type": 0,
            "content": content,
            "timestamp": NOW,
            "mentions": [],
            "attachments": [],
            "embeds": [],
        });
        let event =
            fluxer_proto::GatewayEvent::from_dispatch("MESSAGE_CREATE", d).expect("a message");
        app.apply(CoreEvent::Gateway(event));
    }
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("rail_unread_dms", &image, DEFAULT_TOLERANCE);
}

/// "Select friends" (Text chat 32) over the DM list: a new group, ada picked, so the main
/// button says "Create DM".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn friend_picker_matches_golden() {
    let mut app = common::textchat_app(None);
    user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    user(&mut app, UserAction::OpenFriendPicker(None));
    user(
        &mut app,
        UserAction::ToggleFriendPick(Snowflake(1_554_240_000_000_000_002)),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("friend_picker", &image, DEFAULT_TOLERANCE);
}

/// The group "Weekend plans" open (Text chat 32): its whole history is one message from
/// ada, so the welcome heads it: the 80 px cluster, the name, "Welcome to **Weekend
/// plans**. Add friends to get the group going.", "Edit group" and "Add friends to group";
/// the header's picture, Pins, "Add friends to group" and the members toggle; the group's
/// member list.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn group_dm_welcome_matches_golden() {
    let app = group_dm_with_history();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("group_dm_welcome", &image, DEFAULT_TOLERANCE);
}

/// "Edit group" (Text chat 32) over the group of `group_dm_welcome`: no icon yet ("Upload
/// icon"), its name in the field.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn group_settings_matches_golden() {
    let app = group_dm_with_history();
    let mut local = local_for(&app);
    local.account.dms.settings =
        flaxative_ui::screens::main::dms::group_settings::Form::open(&app, common::GROUP_DM);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("group_settings", &image, DEFAULT_TOLERANCE);
}

/// The `textchat` scenario with the group DM open and its first (and only) page of history
/// loaded: one message from ada.
fn group_dm_with_history() -> App {
    let mut app = common::textchat_app(None);
    user(&mut app, UserAction::SelectChannel(common::GROUP_DM));
    let ready: Value = serde_json::from_str(common::TEXTCHAT_READY).expect("textchat READY");
    let ada = ready["d"]["private_channels"]
        .as_array()
        .and_then(|channels| channels.first())
        .map(|dm| dm["recipients"][0].clone())
        .expect("ada");
    let message: Message = serde_json::from_value(json!({
        "id": "1554256600000000000",
        "channel_id": common::GROUP_DM.to_string(),
        "author": ada,
        "type": 0,
        "content": "Cabin or beach this time?",
        "timestamp": "2026-11-11T13:58:00Z",
    }))
    .expect("a message");
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: common::GROUP_DM,
        before: None,
        items: vec![message],
    }));
    app
}
/// #general of the basic scenario with the showcase messages `ids` of
/// `fixtures/textchat/history.json` (the devserver's `textchat` scenario) after its history,
/// a minute apart (Text chat 22), and their pictures loaded: the devserver's generated picture
/// for each attachment (`fluxer_devserver::images::picture`, at the attachment's size) and
/// sticker (`images::frames`).
fn with_showcase(ids: &[u64]) -> (App, Local) {
    use flaxative_ui::images::LoadedImage;
    use flaxative_ui::screens::main;

    let showcase: Value =
        serde_json::from_str(include_str!("../../../fixtures/textchat/history.json"))
            .expect("the textchat history");
    let mut messages = history();
    for (minute, id) in (0..).zip(ids) {
        let mut value = showcase["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .find(|message| message["id"] == json!(id.to_string()))
            .expect("a showcase message")
            .clone();
        value["timestamp"] = json!(format!("2026-11-11T13:{:02}:00Z", 57 + minute));
        messages.push(serde_json::from_value(value).expect("a message"));
    }
    let app = app_with_history(messages);
    let mut local = local_for(&app);
    let sizes: Vec<(String, u32, u32)> = app
        .messages
        .by_channel
        .get(&GENERAL)
        .expect("#general")
        .items
        .values()
        .flat_map(|record| &record.message.attachments)
        .map(|attachment| {
            (
                attachment.id.to_string(),
                attachment.width.unwrap_or(640),
                attachment.height.unwrap_or(360),
            )
        })
        .collect();
    let model = main::model_with(&app, &local.member_list);
    let (still, animated) = main::media::wanted(&model, &app, &local);
    for url in still.into_iter().chain(animated) {
        let path = url.path().to_owned();
        let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let picture = match segments.as_slice() {
            ["media", "attachments", _, id, _] => sizes
                .iter()
                .find(|(attachment, ..)| attachment == id)
                .map(|(_, width, height)| {
                    fluxer_devserver::images::picture(&path, *width, *height)
                }),
            ["media", "stickers", file] => fluxer_devserver::images::frames(
                fluxer_devserver::images::Kind::Sticker,
                file.trim_end_matches(".webp"),
                false,
            )
            .into_iter()
            .next(),
            _ => None,
        };
        if let Some(picture) = picture {
            local.media.images.insert(url, LoadedImage::Still(picture));
        }
    }
    (app, local)
}

const SHOWCASE_THREE_IMAGES: u64 = 1_554_251_258_288_668_672;
const SHOWCASE_FOUR_IMAGES: u64 = 1_554_251_509_946_908_672;
const SHOWCASE_SEVEN_IMAGES: u64 = 1_554_252_264_921_628_672;
const SHOWCASE_AUDIO: u64 = 1_554_253_523_212_828_672;
const SHOWCASE_FILES: u64 = 1_554_253_774_871_068_672;
const SHOWCASE_STICKER: u64 = 1_554_254_781_504_028_672;

/// A generated test picture `width` × `height` whose edges show when cropped: a gradient
/// under a 6 px orange frame, with both diagonals (#1563).
fn framed_picture(width: u32, height: u32) -> image::RgbaImage {
    let (w, h) = (f64::from(width), f64::from(height));
    image::RgbaImage::from_fn(width, height, |x, y| {
        let (fx, fy) = (f64::from(x), f64::from(y));
        let edge = x < 6 || y < 6 || x + 6 >= width || y + 6 >= height;
        let diagonal = (fx / w - fy / h).abs() < 0.01 || (fx / w + fy / h - 1.0).abs() < 0.01;
        if edge {
            image::Rgba([240, 120, 20, 255])
        } else if diagonal {
            image::Rgba([250, 250, 250, 255])
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "0-255"
            )]
            let shade = (fy / h * 200.0) as u8;
            image::Rgba([
                40,
                60u8.saturating_add(shade / 2),
                120u8.saturating_add(shade / 2),
                255,
            ])
        }
    })
}

/// What the media proxy serves for `url` of a `natural`-sized picture: given both edges, the
/// picture centre-cropped to that box and scaled to it (`THUMB_CROP_CENTRE`); else as it is.
fn proxied(url: &Url, natural: (u32, u32)) -> image::RgbaImage {
    let source = framed_picture(natural.0, natural.1);
    let get = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .and_then(|(_, value)| value.parse::<u32>().ok())
    };
    let Some((width, height)) = get("width").zip(get("height")) else {
        return source;
    };
    let scale =
        (f64::from(width) / f64::from(natural.0)).max(f64::from(height) / f64::from(natural.1));
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "positive"
    )]
    let (crop_w, crop_h) = (
        ((f64::from(width) / scale).round() as u32).clamp(1, natural.0),
        ((f64::from(height) / scale).round() as u32).clamp(1, natural.1),
    );
    let cropped = image::imageops::crop_imm(
        &source,
        (natural.0 - crop_w) / 2,
        (natural.1 - crop_h) / 2,
        crop_w,
        crop_h,
    )
    .to_image();
    image::imageops::resize(
        &cropped,
        width,
        height,
        image::imageops::FilterType::Triangle,
    )
}

/// [`proxied`], checked to be drawn in a screenshot's one frame: iced_wgpu uploads a raster of
/// 2 MiB or more on a worker, so the first frame would not show it (`MAX_SYNC_SIZE`).
fn served_picture(url: &Url, natural: (u32, u32)) -> image::RgbaImage {
    let picture = proxied(url, natural);
    assert!(
        picture.as_raw().len() < 2 * 1024 * 1024,
        "{url} is served at {:?}, too large for the first frame",
        picture.dimensions()
    );
    picture
}

/// #general with one more message by Ada carrying one generated picture of `natural` size,
/// every picture of the screen served as the media proxy would (#1563).
fn with_single_picture(natural: (u32, u32)) -> (App, Local) {
    use flaxative_ui::images::LoadedImage;

    let showcase: Value =
        serde_json::from_str(include_str!("../../../fixtures/textchat/history.json"))
            .expect("the textchat history");
    let mut value = showcase["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|message| message["id"] == json!(SHOWCASE_FOUR_IMAGES.to_string()))
        .expect("a showcase message")
        .clone();
    value["timestamp"] = json!("2026-11-11T13:57:00Z");
    value["content"] = json!("");
    let mut attachment = value["attachments"][0].clone();
    attachment["filename"] = json!("picture.png");
    attachment["content_type"] = json!("image/png");
    attachment["width"] = json!(natural.0);
    attachment["height"] = json!(natural.1);
    attachment
        .as_object_mut()
        .expect("an attachment")
        .remove("placeholder");
    value["attachments"] = json!([attachment]);
    let mut messages = history();
    messages.push(serde_json::from_value(value).expect("a message"));
    let app = app_with_history(messages);
    let mut local = local_for(&app);
    let model = flaxative_ui::screens::main::model_with(&app, &local.member_list);
    let (still, _) = flaxative_ui::screens::main::media::wanted(&model, &app, &local);
    let mut served = 0;
    for url in still {
        if url.path().ends_with("/1554251505752604672/photo-4-1.png") {
            served += 1;
            local.media.images.insert(
                url.clone(),
                LoadedImage::Still(served_picture(&url, natural)),
            );
        }
    }
    assert_eq!(served, 1, "the picture is on screen");
    (app, local)
}

/// #1563: a tall picture (700 × 1001) on its own, fitted whole to 550 × 350 (245 × 350, its
/// aspect kept): the orange frame shows on all four sides, nothing cropped.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn attachment_single_tall_matches_golden() {
    let (app, local) = with_single_picture((700, 1001));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("attachment_single_tall", &image, DEFAULT_TOLERANCE);
}

/// #1563: a wide picture (1920 × 640) on its own, fitted whole to 550 px wide (550 × 183):
/// the orange frame shows on all four sides.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn attachment_single_wide_matches_golden() {
    let (app, local) = with_single_picture((1920, 640));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("attachment_single_wide", &image, DEFAULT_TOLERANCE);
}

/// #1563: the tall picture in the lightbox: as high as the window less the toolbar strips
/// (420 × 600 in 1280 × 720), centred, whole (`object-fit: contain`), frame on all sides.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_viewer_tall_matches_golden() {
    use flaxative_ui::screens::main::media_viewer;

    let natural = (700, 1001);
    let (mut app, mut local) = with_single_picture(natural);
    app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id: Snowflake(SHOWCASE_FOUR_IMAGES),
        index: 0,
    }));
    let viewer = media_viewer::model(
        &app,
        flaxative_ui::widgets::message_content::MediaPolicy::default(),
    )
    .expect("the lightbox");
    let url = media_viewer::picture_url(&viewer).expect("a URL");
    // The proxy serves it whole (no size asked for); served here at 490 × 701, its aspect,
    // because iced_wgpu uploads a raster of 2 MiB or more on a worker and does not draw it
    // in the first frame (`MAX_SYNC_SIZE`), the only one a screenshot renders. The lightbox
    // fits the payload's 700 × 1001 either way.
    let served = (490, 701);
    let picture = served_picture(&url, served);
    local
        .media
        .images
        .insert(url, flaxative_ui::images::LoadedImage::Still(picture));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("media_viewer_tall", &image, DEFAULT_TOLERANCE);
}

/// Four pictures (Text chat 22): the 2 × 2 mosaic at 3:2 in 550 px with 4 px gaps
/// (`MessageAttachmentUtils.ts:38-73`, `AttachmentLayoutGrid.module.css`), each picture
/// covering its tile.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn attachments_mosaic_4_matches_golden() {
    let (app, local) = with_showcase(&[SHOWCASE_FOUR_IMAGES]);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("attachments_mosaic_4", &image, DEFAULT_TOLERANCE);
}

/// Seven pictures: the 16:9 hero over 3 × 2 squares.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn attachments_mosaic_7_matches_golden() {
    let (app, local) = with_showcase(&[SHOWCASE_SEVEN_IMAGES]);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("attachments_mosaic_7", &image, DEFAULT_TOLERANCE);
}

/// File cards and the audio card: a PDF's card (400 px, the extension's icon in the 3 rem
/// box, the dimmed extension, the size, the download button; `AttachmentFile.module.css`),
/// the log's inline preview (its first six lines, the expand button, the name, the size and
/// "More options"; `TextualAttachmentPreview.module.css`, #377), then a WAV clip's card
/// with its play button, then a sticker (10 rem).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn attachment_file_card_matches_golden() {
    let (mut app, local) = with_showcase(&[SHOWCASE_FILES, SHOWCASE_AUDIO, SHOWCASE_STICKER]);
    load_build_log(&mut app, false);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("attachment_file_card", &image, DEFAULT_TOLERANCE);
}

/// The showcase's `build.log`: its text in the store, as the runtime answers its fetch, and
/// its preview expanded when `expanded` (#377).
fn load_build_log(app: &mut App, expanded: bool) {
    const BUILD_LOG: Snowflake = Snowflake(1_554_253_770_680_958_976);
    let text: String = (1..=24)
        .map(|step| format!("[13:{step:02}] step {step}/24: compiling crate {step} ... ok\n"))
        .collect();
    app.apply(CoreEvent::User(UserAction::LoadTextPreview {
        attachment_id: BUILD_LOG,
        url: "https://fluxer.forked.io/media/attachments/build.log".to_owned(),
    }));
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::AttachmentText {
        attachment_id: BUILD_LOG,
        text: Some(text),
    }));
    if expanded {
        app.apply(CoreEvent::User(UserAction::ToggleTextPreview(BUILD_LOG)));
    }
}

/// #377: a CSV file's preview: its first rows as a table, the header row first, and the
/// footer's "Expand (13 rows)", name, size and "More options" (`CsvAttachmentTablePanel.tsx`).
/// The showcase's `build.log` renamed `scores.csv`.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn attachment_text_preview_csv_matches_golden() {
    const BUILD_LOG: Snowflake = Snowflake(1_554_253_770_680_958_976);
    let (mut app, local) = with_showcase(&[SHOWCASE_FILES]);
    if let Some(record) = app
        .messages
        .by_channel
        .get_mut(&GENERAL)
        .and_then(|channel| channel.items.get_mut(&Snowflake(SHOWCASE_FILES)))
    {
        for attachment in &mut record.message.attachments {
            if attachment.id == BUILD_LOG {
                attachment.filename = "scores.csv".to_owned();
                attachment.content_type = Some("text/csv".to_owned());
            }
        }
    }
    let text: String = std::iter::once("player,score,time\n".to_owned())
        .chain((1..=12).map(|n| format!("player {n},{},{n}:0{n}\n", n * 125)))
        .collect();
    app.apply(CoreEvent::User(UserAction::LoadTextPreview {
        attachment_id: BUILD_LOG,
        url: "https://media.example/attachments/scores.csv".to_owned(),
    }));
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::AttachmentText {
        attachment_id: BUILD_LOG,
        text: Some(text),
    }));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("attachment_text_preview_csv", &image, DEFAULT_TOLERANCE);
}

/// #377: the log's preview expanded: its 24 lines in the taller surface, the button now
/// "Collapse".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn attachment_text_preview_expanded_matches_golden() {
    let (mut app, local) = with_showcase(&[SHOWCASE_FILES]);
    load_build_log(&mut app, true);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "attachment_text_preview_expanded",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// Three pictures, the second a spoiler: the 2fr + 1fr mosaic with the spoiler's tile under
/// the `--spoiler-overlay-color` cover and its "SPOILER" pill (`SpoilerOverlay.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn attachment_spoiler_matches_golden() {
    let (app, local) = with_showcase(&[SHOWCASE_THREE_IMAGES]);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("attachment_spoiler", &image, DEFAULT_TOLERANCE);
}

/// The lightbox on the second of four pictures: the 78 % black backdrop, the picture fitted
/// to the window less the toolbar strips, the name and "2 / 4", previous and next, the bottom
/// toolbar (`MediaModal.module.css`, `MediaControls.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_viewer_matches_golden() {
    let (mut app, _) = with_showcase(&[SHOWCASE_FOUR_IMAGES]);
    app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id: Snowflake(SHOWCASE_FOUR_IMAGES),
        index: 1,
    }));
    let (_, mut local) = with_showcase(&[SHOWCASE_FOUR_IMAGES]);
    // The lightbox's own picture, at its size.
    let viewer = flaxative_ui::screens::main::media_viewer::model(
        &app,
        flaxative_ui::widgets::message_content::MediaPolicy::default(),
    )
    .expect("the lightbox");
    let url = flaxative_ui::screens::main::media_viewer::picture_url(&viewer).expect("a URL");
    let picture = fluxer_devserver::images::picture(url.path(), 1200, 630);
    local
        .media
        .images
        .insert(url, flaxative_ui::images::LoadedImage::Still(picture));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("media_viewer", &image, DEFAULT_TOLERANCE);
}

/// The showcase messages of `ids` with the user (charlie) as their author: their attachments
/// are theirs to delete (Daily use 37a).
fn with_showcase_mine(ids: &[u64]) -> (App, Local) {
    let (mut app, local) = with_showcase(ids);
    let channel = app.messages.by_channel.get_mut(&GENERAL).expect("#general");
    for id in ids {
        if let Some(record) = channel.items.get_mut(&Snowflake(*id)) {
            record.message.author = serde_json::from_value(json!({
                "id": CHARLIE.to_string(),
                "username": "charlie",
                "discriminator": "0000",
                "global_name": "Charlie",
                "avatar": null,
            }))
            .expect("the user");
        }
    }
    (app, local)
}

/// The lightbox on the second of four pictures of the user's own message (Daily use 37a): the
/// whole toolbar of `MediaControls.tsx:167-375` — Close; Open in browser, Copy link, "Copy
/// media to clipboard", the star, "Download media", "Delete attachment"; the rotations, reset
/// and zoom; "Reply to message" and "Forward media" after the large gap.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_viewer_toolbar_matches_golden() {
    let (mut app, mut local) = with_showcase_mine(&[SHOWCASE_FOUR_IMAGES]);
    app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id: Snowflake(SHOWCASE_FOUR_IMAGES),
        index: 1,
    }));
    let viewer = flaxative_ui::screens::main::media_viewer::model(
        &app,
        flaxative_ui::widgets::message_content::MediaPolicy::default(),
    )
    .expect("the lightbox");
    let url = flaxative_ui::screens::main::media_viewer::picture_url(&viewer).expect("a URL");
    let picture = fluxer_devserver::images::picture(url.path(), 1200, 630);
    local
        .media
        .images
        .insert(url, flaxative_ui::images::LoadedImage::Still(picture));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("media_viewer_toolbar", &image, DEFAULT_TOLERANCE);
}

/// The user's four pictures with the pointer on the first: its hover toolbar
/// (`MediaContainer.tsx`, `ActionToolbar.module.css`) in the top right corner — Delete in
/// the danger colour, Download, the star (Daily use 37a).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn attachment_hover_toolbar_matches_golden() {
    let (app, local) = with_showcase_mine(&[SHOWCASE_FOUR_IMAGES]);
    let image = flaxative_ui::testing::render_with_cursor(
        view(&app, &local),
        SIZE,
        iced::Point::new(560.0, 420.0),
    );
    assert_matches_golden("attachment_hover_toolbar", &image, DEFAULT_TOLERANCE);
}

/// The showcase's audio file playing (Daily use 37a, `InlineAudioPlayer.tsx`): a 3:05 file
/// the media player reports at 1:02 at 1.5x — the pause button, "song · size · 3:05", the
/// progress bar a third along, "1:02 / 3:05", the volume, the rate button in the accent
/// colour, the star and the download button.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn audio_player_playing_matches_golden() {
    let (mut app, local) = with_showcase(&[SHOWCASE_AUDIO]);
    let message_id = Snowflake(SHOWCASE_AUDIO);
    let channel = app.messages.by_channel.get_mut(&GENERAL).expect("#general");
    let record = channel
        .items
        .get_mut(&message_id)
        .expect("the audio message");
    record.message.attachments[0].duration = Some(185.0);
    let attachment_id = record.message.attachments[0].id;
    app.apply(CoreEvent::User(UserAction::PlayAttachment {
        message_id,
        attachment_id,
    }));
    app.apply(CoreEvent::User(UserAction::CycleAttachmentRate {
        message_id,
        attachment_id,
    }));
    let player = app.chat.media.playing.as_ref().expect("playing").player;
    app.apply(CoreEvent::Media(flaxative_core::chat::MediaEvent::Opened {
        id: player,
        duration: Some(Duration::from_secs(185)),
        width: 0,
        height: 0,
        has_audio: true,
    }));
    app.apply(CoreEvent::Media(
        flaxative_core::chat::MediaEvent::Position {
            id: player,
            position: Duration::from_secs(62),
        },
    ));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("audio_player_playing", &image, DEFAULT_TOLERANCE);
}

/// #609: pictures with transparency in the lightbox, as the media proxy sends them (the
/// WebPs of `fixtures/media/transparent`, written by libvips with the proxy's settings): an
/// RGBA picture, a palette picture with `tRNS`, and a large one at the proxy's 2048 × 1536.
/// Each is drawn: its opaque pixels in its colours, its transparent ones showing the
/// backdrop, not an empty box. Asserted on pixels, without a golden image.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_viewer_draws_transparent_pictures() {
    use flaxative_ui::images::LoadedImage;
    use flaxative_ui::screens::main::media_viewer;
    use flaxative_ui::widgets::message_content::MediaPolicy;

    const FIXTURES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/media/transparent"
    );
    // (file, the attachment's size, a transparent and an opaque point of the picture as a
    // fraction of it, the opaque point's colour)
    type Point = (f32, f32);
    let cases: [(&str, (u32, u32), Point, Point); 3] = [
        ("rgba_proxy.webp", (800, 600), (0.02, 0.02), (0.5, 0.5)),
        ("palette_proxy.webp", (400, 300), (0.02, 0.02), (0.25, 0.33)),
        ("large_proxy.webp", (4000, 3000), (0.02, 0.02), (0.5, 0.5)),
    ];
    for (file, (width, height), clear, solid) in cases {
        let message: Message = serde_json::from_value(json!({
            "id": "1554260000000000300",
            "channel_id": GENERAL.to_string(),
            "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
            "type": 0,
            "content": "",
            "timestamp": "2026-11-11T14:00:00.000Z",
            "attachments": [{
                "id": "1554260000000000301",
                "filename": "transparent.png",
                "content_type": "image/png",
                "size": 50_000,
                "url": "https://fluxer.forked.io/media/attachments/1/2/transparent.png",
                "proxy_url": "https://fluxer.forked.io/media/attachments/1/2/transparent.png",
                "width": width,
                "height": height,
                "flags": 0
            }]
        }))
        .expect("a picture message");
        let mut app = app_with_history(vec![message]);
        user(
            &mut app,
            UserAction::OpenMedia {
                channel_id: GENERAL,
                message_id: Snowflake(1_554_260_000_000_000_300),
                index: 0,
            },
        );
        let viewer = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
        let url = media_viewer::picture_url(&viewer).expect("a URL");
        let bytes = std::fs::read(format!("{FIXTURES}/{file}")).expect("the fixture");
        let picture = image::load_from_memory(&bytes)
            .expect("the fixture decodes")
            .into_rgba8();
        flaxative_ui::testing::load_fonts();
        let mut local = Local::default();
        local
            .media
            .images
            .insert(url, LoadedImage::Still(picture.clone()));
        // A picture of 2 MiB or more is uploaded to the GPU off the frame (iced_wgpu's
        // `MAX_SYNC_SIZE`) and drawn by the frame the renderer then asks for, as a window
        // draws it (#1564); a smaller one is drawn by the first frame.
        let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
        let mut frame = offscreen.render(view(&app, &local), SIZE);
        if picture.as_raw().len() >= 2 * 1024 * 1024 {
            assert!(
                offscreen.wait_for_redraw(REDRAW_TIMEOUT),
                "{file}: the renderer asks for a frame once the picture is uploaded"
            );
            frame = offscreen.render(view(&app, &local), SIZE);
        }

        // Where the lightbox draws the picture (the window's default size is SIZE).
        #[expect(clippy::cast_precision_loss, reason = "small sizes")]
        let window = iced::Size::new(SIZE.0 as f32, SIZE.1 as f32);
        let fitted = media_viewer::fitted(viewer.natural, window, false);
        let left = (window.width - fitted.width) / 2.0;
        let top = (window.height - fitted.height) / 2.0;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "points inside the window"
        )]
        let at = |(x, y): (f32, f32)| {
            (
                (left + x * fitted.width) as u32,
                (top + y * fitted.height) as u32,
            )
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_precision_loss,
            clippy::cast_sign_loss,
            reason = "points inside the picture"
        )]
        let source = |(x, y): (f32, f32)| {
            *picture.get_pixel(
                (x * picture.width() as f32) as u32,
                (y * picture.height() as f32) as u32,
            )
        };
        let (x, y) = at(clear);
        let backdrop = frame.get_pixel(x, y);
        assert!(
            backdrop.0[..3].iter().all(|channel| *channel < 60),
            "{file}: the transparent corner at ({x}, {y}) is {backdrop:?}, not the backdrop"
        );
        assert_eq!(source(clear)[3], 0, "{file}: a transparent point");
        let expected = source(solid);
        assert_eq!(expected[3], 255, "{file}: an opaque point");
        let (x, y) = at(solid);
        let drawn = frame.get_pixel(x, y);
        let off = drawn.0[..3]
            .iter()
            .zip(&expected.0[..3])
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(
            off <= 24,
            "{file}: the opaque point at ({x}, {y}) is drawn {drawn:?}, the picture has {expected:?}"
        );
    }
}

/// #609, the reporter's second screenshot: a wide, dark screenshot with a transparent
/// background (a near-black table with grey rules, 2400 × 900, which the proxy sends at
/// 2048 × 768) in the lightbox. Drawn, it shows the table's own pixels and, where it is
/// transparent, the bare backdrop; the lighter, translucent, rounded box of the report is
/// the box of a picture still loading (or failed), never a drawn one. Also while the GPU
/// upload of a large picture is in flight (the first frame) there is no box: the backdrop.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_viewer_dark_transparent_picture_is_not_the_loading_box() {
    use flaxative_ui::images::LoadedImage;
    use flaxative_ui::screens::main::media_viewer;
    use flaxative_ui::widgets::message_content::MediaPolicy;
    use image::{Rgba, RgbaImage};

    let message: Message = serde_json::from_value(json!({
        "id": "1554260000000000310",
        "channel_id": GENERAL.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "attachments": [{
            "id": "1554260000000000311",
            "filename": "image.png",
            "content_type": "image/png",
            "size": 90_000,
            "url": "https://fluxer.forked.io/media/attachments/1/3/image.png",
            "proxy_url": "https://fluxer.forked.io/media/attachments/1/3/image.png",
            "width": 2400,
            "height": 900,
            "flags": 0
        }]
    }))
    .expect("a picture message");
    let mut app = app_with_history(vec![message]);
    user(
        &mut app,
        UserAction::OpenMedia {
            channel_id: GENERAL,
            message_id: Snowflake(1_554_260_000_000_000_310),
            index: 0,
        },
    );
    let viewer = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    let url = media_viewer::picture_url(&viewer).expect("a URL");
    // Transparent outside a near-black table (an inset of 64 px), with an 8-row grey rule
    // every 48 rows.
    let (width, height) = (2048, 768);
    let table = |x: u32, y: u32| (64..width - 64).contains(&x) && (64..height - 64).contains(&y);
    let picture = RgbaImage::from_fn(width, height, |x, y| match (table(x, y), y % 48 < 8) {
        (false, _) => Rgba([0, 0, 0, 0]),
        (true, true) => Rgba([90, 90, 100, 255]),
        (true, false) => Rgba([18, 18, 22, 255]),
    });

    // Where the picture is: 2400 × 900 fitted to 1248 × 600 is 1248 × 468, at (16, 126).
    #[expect(clippy::cast_precision_loss, reason = "small sizes")]
    let window = iced::Size::new(SIZE.0 as f32, SIZE.1 as f32);
    let fitted = media_viewer::fitted(viewer.natural, window, false);
    assert_eq!(fitted, iced::Size::new(1248.0, 468.0));
    let at = |x: u32, y: u32| (16 + x * 1248 / width, 126 + y * 468 / height);
    // A transparent corner, a dark cell and a rule of the picture.
    let (clear, cell, rule) = (at(16, 16), at(1024, 72), at(1024, 100));
    assert!(!table(16, 16) && table(1024, 72) && table(1024, 100) && 100 % 48 < 8);

    // Loading: the 6 % white rounded box.
    flaxative_ui::testing::load_fonts();
    let mut local = Local::default();
    let loading = render(view(&app, &local), SIZE);

    local.media.images.insert(url, LoadedImage::Still(picture));
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let first = offscreen.render(view(&app, &local), SIZE);
    assert!(
        offscreen.wait_for_redraw(REDRAW_TIMEOUT),
        "the renderer asks for a frame once the picture is uploaded (#1564)"
    );
    let drawn = offscreen.render(view(&app, &local), SIZE);

    let pixel = |frame: &image::RgbaImage, (x, y): (u32, u32)| frame.get_pixel(x, y).0;
    let sum = |p: [u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
    // The loading box is lighter than the bare backdrop; a drawn picture's transparent part,
    // and a picture still uploading, show the bare backdrop.
    assert!(
        sum(pixel(&loading, clear)) > sum(pixel(&drawn, clear)) + 15,
        "loading {:?} drawn {:?}",
        pixel(&loading, clear),
        pixel(&drawn, clear)
    );
    assert!(
        sum(pixel(&loading, clear)) > sum(pixel(&first, clear)) + 15,
        "loading {:?} uploading {:?}",
        pixel(&loading, clear),
        pixel(&first, clear)
    );
    // The table's own pixels.
    let close = |p: [u8; 4], q: [u8; 3]| p[..3].iter().zip(q).all(|(a, b)| a.abs_diff(b) <= 12);
    assert!(
        close(pixel(&drawn, cell), [18, 18, 22]),
        "cell {:?}",
        pixel(&drawn, cell)
    );
    assert!(
        close(pixel(&drawn, rule), [90, 90, 100]),
        "rule {:?}",
        pixel(&drawn, rule)
    );
}

/// How long a test waits for the renderer to ask for the frame that draws a picture it
/// uploaded off the frame: far more than lavapipe takes for a few MiB.
const REDRAW_TIMEOUT: Duration = Duration::from_secs(20);

/// #1564: a picture of 2 MiB or more (decoded) is uploaded to the GPU off the frame that meets
/// it (iced_wgpu's `MAX_SYNC_SIZE`), so that frame shows the lightbox without it. The
/// renderer then asks for another frame by itself, as it asks a window (no pointer movement
/// or other input), and that frame draws the picture. Asserted on pixels, without a golden.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_viewer_large_picture_appears_without_input() {
    use flaxative_ui::images::LoadedImage;
    use flaxative_ui::screens::main::media_viewer;
    use flaxative_ui::widgets::message_content::MediaPolicy;
    use image::{Rgba, RgbaImage};

    // 1400 × 1000 RGBA: 5.6 MB, well past the 2 MiB a frame uploads itself.
    let (width, height) = (1400_u32, 1000_u32);
    let message: Message = serde_json::from_value(json!({
        "id": "1554260000000000320",
        "channel_id": GENERAL.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "attachments": [{
            "id": "1554260000000000321",
            "filename": "large.png",
            "content_type": "image/png",
            "size": 900_000,
            "url": "https://fluxer.forked.io/media/attachments/1/4/large.png",
            "proxy_url": "https://fluxer.forked.io/media/attachments/1/4/large.png",
            "width": width,
            "height": height,
            "flags": 0
        }]
    }))
    .expect("a picture message");
    let mut app = app_with_history(vec![message]);
    user(
        &mut app,
        UserAction::OpenMedia {
            channel_id: GENERAL,
            message_id: Snowflake(1_554_260_000_000_000_320),
            index: 0,
        },
    );
    let viewer = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    let url = media_viewer::picture_url(&viewer).expect("a URL");
    let orange = [240, 120, 20];
    let picture =
        RgbaImage::from_pixel(width, height, Rgba([orange[0], orange[1], orange[2], 255]));
    assert!(
        picture.as_raw().len() >= 2 * 1024 * 1024,
        "uploaded off the frame"
    );

    flaxative_ui::testing::load_fonts();
    let mut local = Local::default();
    local.media.images.insert(url, LoadedImage::Still(picture));
    // The middle of the window, inside the fitted picture.
    let middle = (SIZE.0 / 2, SIZE.1 / 2);
    let is_orange = |p: [u8; 4]| p[..3].iter().zip(orange).all(|(a, b)| a.abs_diff(b) <= 12);

    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let first = offscreen.render(view(&app, &local), SIZE);
    let pixel = |frame: &RgbaImage| frame.get_pixel(middle.0, middle.1).0;
    assert!(
        !is_orange(pixel(&first)),
        "the first frame is drawn before the upload: {:?}",
        pixel(&first)
    );
    assert!(
        offscreen.wait_for_redraw(REDRAW_TIMEOUT),
        "the renderer asks for a frame once the picture is on the GPU"
    );
    let next = offscreen.render(view(&app, &local), SIZE);
    assert!(
        is_orange(pixel(&next)),
        "the frame asked for draws the picture: {:?}",
        pixel(&next)
    );
    // Nothing more is pending: the frame that drew it asks for none.
    assert!(!offscreen.wait_for_redraw(Duration::from_millis(500)));
}

/// #general of the basic scenario with one more message: a link alone, whose embed is
/// `fixtures/rest/message_embeds.json`'s embed `index` (Text chat 23). The embed's pictures
/// (served by the media proxy's `external/` path, which the devserver does not generate) are
/// gradients, one hue per picture.
fn with_embed(index: usize) -> (App, Local) {
    with_embed_after(history(), index)
}

/// [`with_embed`] with `messages` before the embed's message.
fn with_embed_after(messages: Vec<Message>, index: usize) -> (App, Local) {
    use flaxative_ui::images::LoadedImage;
    use flaxative_ui::widgets::message_content::embed;

    let mut messages = messages;
    let fixture: Value =
        serde_json::from_str(include_str!("../../../fixtures/rest/message_embeds.json"))
            .expect("message_embeds.json");
    let embed_value = fixture["embeds"][index].clone();
    let mut value = serde_json::to_value(&messages[6]).expect("a message as JSON");
    value["id"] = json!("1554249000000000200");
    value["timestamp"] = json!("2026-11-11T13:58:00Z");
    value["content"] = embed_value["url"].clone();
    value["embeds"] = json!([embed_value]);
    messages.push(serde_json::from_value(value).expect("a message"));
    let app = app_with_history(messages);
    let mut local = local_for(&app);
    let channel = app.messages.by_channel.get(&GENERAL).expect("#general");
    for record in channel.items.values() {
        let (still, animated) = embed::wanted(&app, &record.message);
        for (n, url) in still.into_iter().chain(animated).enumerate() {
            let hue = u8::try_from((url.path().len() * 37 + n * 61) % 200).unwrap_or(0);
            let picture = image::RgbaImage::from_fn(160, 120, |x, y| {
                let shade = u8::try_from((x + y) * 255 / 280).unwrap_or(u8::MAX);
                image::Rgba([hue.saturating_add(shade / 4), shade, 255 - shade / 2, 255])
            });
            local.media.images.insert(url, LoadedImage::Still(picture));
        }
    }
    (app, local)
}

/// #210: the role icon after an author's name: Ada holds a role with an uploaded icon (an
/// orange square here, 20 px after her name) and is the highest role with one, so each of her
/// messages shows it (`UserMessage.tsx:518-525`, `RoleIcon.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn message_role_icon_matches_golden() {
    use flaxative_ui::images::LoadedImage;

    let mut app = app_with_history(history());
    let guild = common::GUILD;
    let role: fluxer_proto::models::Role = serde_json::from_value(json!({
        "id": "1554260000000000001",
        "name": "Maintainers",
        "color": 0,
        "position": 9,
        "permissions": "0",
        "icon": "abc123",
    }))
    .expect("a role");
    let record = app.guilds.by_id.get_mut(&guild).expect("the guild");
    record.roles.insert(role.id, role.clone());
    if let Some(member) = record.members.get_mut(&Snowflake(ADA)) {
        member.roles.push(role.id);
    }
    let mut local = local_for(&app);
    let icon =
        flaxative_core::selectors::members::member_role_icon(&app, guild, Snowflake(ADA), 40)
            .expect("Ada's role icon");
    let square = image::RgbaImage::from_pixel(40, 40, image::Rgba([240, 140, 40, 255]));
    local
        .media
        .images
        .insert(icon.image.url().clone(), LoadedImage::Still(square));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("message_role_icon", &image, DEFAULT_TOLERANCE);
}

/// A bot's rich embed (Text chat 23): the green bar, the author with its icon, the title link,
/// a Markdown description, two inline fields and one full-width field, the 80 px thumbnail
/// beside the text and the footer with its icon and date (`RichEmbed.tsx`,
/// `ChannelEmbed.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn embed_rich_fields_matches_golden() {
    let (app, local) = with_embed(0);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("embed_rich_fields", &image, DEFAULT_TOLERANCE);
}

/// An article link preview: provider, title link, plain description and the cover image
/// under them in the 432 px card (the brand bar: the embed has no colour).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn embed_article_matches_golden() {
    let (app, local) = with_embed(1);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("embed_article", &image, DEFAULT_TOLERANCE);
}

/// The article link of [`embed_article_matches_golden`] sent as a spoiler (`||https://…||`,
/// #381): its card is under the "SPOILER" cover until clicked (`ChannelEmbed.tsx:123-158`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn embed_spoilered_link_matches_golden() {
    let (mut app, local) = with_embed(1);
    if let Some(record) = app
        .messages
        .by_channel
        .get_mut(&GENERAL)
        .and_then(|channel| channel.items.get_mut(&Snowflake(1_554_249_000_000_000_200)))
    {
        record.message.content = format!("||{}||", record.message.content);
    }
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("embed_spoilered_link", &image, DEFAULT_TOLERANCE);
}

/// A YouTube link: provider, channel, title, and the poster at 400 × 225 with the "Play video"
/// and "Open in new tab" buttons (`EmbedYouTube.tsx`); no description, as the original.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn embed_youtube_matches_golden() {
    let (app, local) = with_embed(2);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("embed_youtube", &image, DEFAULT_TOLERANCE);
}

/// A Tenor GIFV: media only, no card, at the video's size fitted to 400 px; before its player
/// plays (Text chat 67) its still thumbnail with the "GIF" indicator (`EmbedGifv.tsx`,
/// `GifIndicator.module.css`); the message's text, only the link, is hidden
/// (`shouldHideContent`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn embed_gifv_matches_golden() {
    let (app, local) = with_embed(3);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("embed_gifv", &image, DEFAULT_TOLERANCE);
}

/// The textchat scenario (`fixtures/scenarios/textchat.toml`, Text chat 20) as far as Text
/// chat 24's screens need it: logged in as charlie, a Moderator of "Forked", #general open with
/// the showcase of `textchat/history.json` up to and including `last`, so that `last` is the
/// newest message, at the bottom of the list.
fn textchat_general(last: u64) -> App {
    let ready = include_str!("../../../fixtures/gateway/textchat_ready.json");
    let history: Value =
        serde_json::from_str(include_str!("../../../fixtures/textchat/history.json"))
            .expect("the textchat history");
    let messages: Vec<Message> =
        serde_json::from_value(history["messages"].clone()).expect("messages");
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(ready)));
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let items: Vec<Message> = messages
        .into_iter()
        .filter(|message| message.channel_id == GENERAL && message.id.0 <= last)
        .rev()
        .collect();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items,
    }));
    app
}

/// [`local_for`] with stand-ins for the emoji images, which live on the instance's static CDN
/// and not in the repository: a smiley SVG per Twemoji file, a gradient per custom emoji.
fn local_with_emoji(app: &App) -> Local {
    use std::sync::Arc;

    use flaxative_ui::images::LoadedImage;
    use flaxative_ui::screens::main;

    let mut local = local_for(app);
    let model = main::model_with(app, &local.member_list);
    let (still, _) = main::media::wanted(&model, app, &local);
    let palette = ["#ffcc4d", "#dd2e44", "#55acee", "#78b159", "#aa8dd8"];
    for url in still {
        if local.media.images.get(&url).is_some() || local.media.images.svg(&url).is_some() {
            continue;
        }
        let image = if url.path().ends_with(".svg") {
            let fill = palette[url.path().len() % palette.len()];
            let svg = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 36 36'>\
                 <circle cx='18' cy='18' r='17' fill='{fill}'/>\
                 <circle cx='12' cy='14' r='3' fill='#664500'/>\
                 <circle cx='24' cy='14' r='3' fill='#664500'/>\
                 <path d='M10 22 Q18 30 26 22' stroke='#664500' stroke-width='2.5' fill='none'/>\
                 </svg>"
            );
            LoadedImage::Svg(Arc::from(svg.into_bytes()))
        } else if url.path().contains("/emojis/") {
            LoadedImage::Still(image::RgbaImage::from_fn(128, 128, |x, y| {
                let shade = u8::try_from((x + y) / 2).unwrap_or(u8::MAX);
                image::Rgba([shade, 120, 255 - shade, 255])
            }))
        } else {
            continue;
        };
        local.media.images.insert(url, image);
    }
    local
}

/// The showcase's forward (Text chat 24): grace forwards ada's release message: the bar,
/// "↪ Forwarded", the snapshot's text with the mention, its attachment, embed and sticker as
/// placeholder lines until Text chat 22 and 23, and "Forwarded from Forked › #general"
/// (`MessageAttachments.tsx`, `MessageAttachments.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn message_forwarded_matches_golden() {
    let app = textchat_general(1_554_255_284_820_508_672);
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("message_forwarded", &image, DEFAULT_TOLERANCE);
}

/// The showcase's replies: charlie answers ada's release message with a ping (the spine, ada's
/// 16 px avatar, "@ada" at 64 % and the line of her message; the reply mentions ada, not the
/// user, so no highlight), then grace replies to a message that is gone ("Original message was
/// deleted") (`ReplyPreview.tsx`, `Message.module.css` `.repliedMessage`). The release message
/// above them mentions the user: the mention background and bar.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn message_reply_matches_golden() {
    let app = textchat_general(1_554_255_788_136_988_672);
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("message_reply", &image, DEFAULT_TOLERANCE);
}

/// The showcase's pin and join system messages under the replies: the pin icon, "Charlie
/// pinned a message to this channel. See all pinned messages." with its two links, then the
/// join with its green arrow and the welcome picked by the id's timestamp
/// (`PinSystemMessage.tsx`, `GuildJoinMessage.tsx`, `SystemMessage.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn message_system_pin_matches_golden() {
    let app = textchat_general(1_554_256_291_453_468_672);
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("message_system_pin", &image, DEFAULT_TOLERANCE);
}

/// ada's "Text chat ships this week!" with its reactions: 🎉 and blobwave are the user's
/// (brand tint), 👩‍💻 and the animated partyparrot others' (its still: only the still
/// pictures are loaded here), then the
/// add-reaction button (`MessageReactions.tsx`, `MessageReactions.module.css`); the emoji
/// images are stand-ins.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn message_reactions_matches_golden() {
    let app = textchat_general(1_554_256_543_111_708_672);
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("message_reactions", &image, DEFAULT_TOLERANCE);
}

/// The same with the reactors modal open on 🎉 and its first page answered
/// (`fixtures/rest/reaction_users.json`): the emoji column with 🎉 ringed, the reactors with
/// their avatars, names and tags, an X on each (the user moderates)
/// (`MessageReactionsModal.{tsx,module.css}`, `MessageReactionsContent.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn reactors_modal_matches_golden() {
    use flaxative_ui::screens::main::messages;
    use flaxative_ui::widgets::message_content::reactions;

    let mut app = textchat_general(1_554_256_543_111_708_672);
    let tada = fluxer_proto::ReactionEmoji {
        id: None,
        name: "🎉".to_owned(),
        animated: false,
    };
    let mut local = local_with_emoji(&app);
    let actions = messages::update(
        &mut local.account.messages,
        messages::Message::Reactions {
            message: Snowflake(1_554_256_543_111_708_672),
            event: reactions::Message::OpenReactors(tada.clone()),
        },
        &app,
    );
    for action in actions {
        user(&mut app, action);
    }
    let page: fluxer_proto::models::ReactionUsersPage =
        serde_json::from_str(include_str!("../../../fixtures/rest/reaction_users.json"))
            .expect("reaction_users.json");
    app.apply(CoreEvent::Api(ApiResult::ReactionUsers {
        channel_id: GENERAL,
        message_id: Snowflake(1_554_256_543_111_708_672),
        emoji: tada,
        after: None,
        limit: 100,
        page,
    }));
    let mut fresh = local_with_emoji(&app);
    fresh.account.messages = local.account.messages.clone();
    let image = render(view(&app, &fresh), SIZE);
    assert_matches_golden("reactors_modal", &image, DEFAULT_TOLERANCE);
}

/// The message that started "Release checklist" (`textchat_ready.json`'s joined thread; the
/// thread has the message's id).
const RELEASE_THREAD: u64 = 1_554_256_794_769_948_672;

/// The three messages of "Release checklist", the last one its `last_message_id`: what
/// `GET /channels/{thread}/messages` answers once the thread is opened.
fn release_thread_messages(app: &mut App) {
    let message = |id: u64, author: u64, username: &str, timestamp: &str, content: &str| {
        json!({
            "id": id.to_string(),
            "channel_id": RELEASE_THREAD.to_string(),
            "author": {"id": author.to_string(), "username": username, "discriminator": "0000"},
            "type": 0,
            "content": content,
            "timestamp": timestamp,
        })
    };
    let items: Vec<Message> = serde_json::from_value(json!([
        message(
            1_554_258_053_061_148_672,
            ADA,
            "ada",
            "2026-09-28T22:31:10.000Z",
            "Tagged v0.4.0, the release notes are up."
        ),
        message(
            1_554_257_900_000_000_000,
            CHARLIE,
            "charlie",
            "2026-09-28T22:28:40.000Z",
            "Packaging next: the AppImage and the Windows installer."
        ),
        message(
            1_554_257_800_000_000_000,
            ADA,
            "ada",
            "2026-09-28T22:27:05.000Z",
            "Docs are updated."
        ),
    ]))
    .expect("thread messages");
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: Snowflake(RELEASE_THREAD),
        before: None,
        items,
    }));
}

/// #general up to the message that started "Release checklist": the chip under it with the
/// name, "3 messages" and the caret in `--brand-primary-light`, and ada's newest message of
/// the thread as the preview line (`MessageThreadChip.{tsx,module.css}`: ≤30 rem,
/// `--background-secondary-alt`); the thread is listed under #general in the sidebar, with
/// its spine (`SidebarThreadList.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn thread_chip_matches_golden() {
    let mut app = textchat_general(RELEASE_THREAD);
    // The thread's messages load when it is opened; closed again, the chip shows the newest.
    user(&mut app, UserAction::OpenThread(Snowflake(RELEASE_THREAD)));
    release_thread_messages(&mut app);
    user(&mut app, UserAction::CloseThread);
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("thread_chip", &image, DEFAULT_TOLERANCE);
}

/// The same with the chip clicked: the side panel at its default 450 px over the channel
/// view's right (the member list makes way), its header with the `Chats` icon, the name,
/// "Thread members", "Open in full view", "..." and the X, the thread's three messages and
/// its composer, `Send a message in "Release checklist"` (`ThreadSidePanel.{tsx,module.css}`);
/// the thread's sidebar row is selected.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn thread_panel_matches_golden() {
    let mut app = textchat_general(RELEASE_THREAD);
    user(&mut app, UserAction::OpenThread(Snowflake(RELEASE_THREAD)));
    release_thread_messages(&mut app);
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("thread_panel", &image, DEFAULT_TOLERANCE);
}

/// Long unbroken text in the narrow thread panel (#662): the thread of [`thread_panel`]
/// (its two newest messages) with two more, charlie's link to a Forgejo issue with its link preview, whose plain
/// description has a URL longer than the card's line, and ada's message whose text has a
/// long URL. Each URL breaks where the line ends, inside its card and its column
/// (`overflow-wrap: break-word`), instead of running out of them.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn thread_panel_long_url_matches_golden() {
    let mut app = textchat_general(RELEASE_THREAD);
    user(&mut app, UserAction::OpenThread(Snowflake(RELEASE_THREAD)));
    let long_url = "https://fluxer.forked.io/channels/1554245914976059392/1571586700650479616";
    let issue = "https://git.forked.io/charles/fluxer-native/issues/661";
    let items: Vec<Message> = serde_json::from_value(json!([
        {
            "id": "1554258153061148672",
            "channel_id": RELEASE_THREAD.to_string(),
            "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
            "type": 0,
            "content": format!("The report is at {long_url} if you want the screenshot."),
            "timestamp": "2026-09-28T22:33:30.000Z",
        },
        {
            "id": "1554258103061148672",
            "channel_id": RELEASE_THREAD.to_string(),
            "author": {"id": CHARLIE.to_string(), "username": "charlie", "discriminator": "0000"},
            "type": 0,
            "content": issue,
            "timestamp": "2026-09-28T22:32:20.000Z",
            "embeds": [{
                "type": "link",
                "url": issue,
                "provider": {"name": "Forgejo: Beyond coding. We forge."},
                "title": "After pasting an image, focus is not in the composer",
                "description": format!(
                    "**Reported by** wickedsun in #flaxative-bug-reports ({long_url}), \
                     2026-11-15 18:04Z (second report in the same post)."
                ),
            }],
        },
        // [`release_thread_messages`]'s three, in one page with the two above.
        {
            "id": "1554258053061148672",
            "channel_id": RELEASE_THREAD.to_string(),
            "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
            "type": 0,
            "content": "Tagged v0.4.0, the release notes are up.",
            "timestamp": "2026-09-28T22:31:10.000Z",
        },
        {
            "id": "1554257900000000000",
            "channel_id": RELEASE_THREAD.to_string(),
            "author": {"id": CHARLIE.to_string(), "username": "charlie", "discriminator": "0000"},
            "type": 0,
            "content": "Packaging next: the AppImage and the Windows installer.",
            "timestamp": "2026-09-28T22:28:40.000Z",
        },
    ]))
    .expect("thread messages");
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: Snowflake(RELEASE_THREAD),
        before: None,
        items,
    }));
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("thread_panel_long_url", &image, DEFAULT_TOLERANCE);
}

/// The textchat scenario's names with Unicode emoji (#622): "Release checklist" renamed as
/// the bug forum names a finished thread, `✅ search box` (the forum strikes the text
/// through with U+0336, which no bundled font has: the system's fallback draws it, and that
/// differs between machines, so the golden leaves it out; `emoji_text`'s unit tests cover
/// it); the guild, the category, #general and #announcements renamed with emoji too,
/// #announcements too long for its row.
fn rename_with_emoji(app: &mut App) {
    const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
    const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
    const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
    let mut rename = |id: Snowflake, name: &str| {
        app.channels.by_id.get_mut(&id).expect("a channel").name = Some(name.to_owned());
        if let Some(thread) = app.chat.threads.by_id.get_mut(&id) {
            thread.name = Some(name.to_owned());
        }
    };
    rename(Snowflake(RELEASE_THREAD), "✅ search box");
    rename(LOBBY, "🎮 Lobby");
    rename(TC_GENERAL, "💬 general");
    rename(
        ANNOUNCEMENTS,
        "📢 announcements 🎉 and every release note we ever wrote",
    );
    app.guilds
        .by_id
        .get_mut(&FORKED)
        .expect("Forked")
        .guild
        .name = "Forked 🍴".to_owned();
}

/// Names with Unicode emoji (#622, [`rename_with_emoji`]), the thread open in the side
/// panel. Every emoji is the (stand-in) Twemoji image at the text's size, not the font's
/// monochrome glyph: in the guild header, the category, the channel rows, the thread's row,
/// the forwarded message's source, the chip, the panel's header and the thread's welcome
/// heading. The long name ends with "…" (`text-overflow: ellipsis`, `ChannelItem.module.css`
/// `.channelItemLabel`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn emoji_names_matches_golden() {
    let mut app = textchat_general(RELEASE_THREAD);
    user(&mut app, UserAction::OpenThread(Snowflake(RELEASE_THREAD)));
    release_thread_messages(&mut app);
    rename_with_emoji(&mut app);
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("emoji_names", &image, DEFAULT_TOLERANCE);
}

/// The same names with the panel closed: the channel header's `💬 general` and the chip
/// under the thread's starter message.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn emoji_names_chip_matches_golden() {
    let mut app = textchat_general(RELEASE_THREAD);
    user(&mut app, UserAction::OpenThread(Snowflake(RELEASE_THREAD)));
    release_thread_messages(&mut app);
    user(&mut app, UserAction::CloseThread);
    rename_with_emoji(&mut app);
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("emoji_names_chip", &image, DEFAULT_TOLERANCE);
}

/// "Release checklist" opened in full view (Text chat 44): the header's crumb (#general, the
/// bold caret, the thread's `Chats` and name) with the bell, "Threads" and "Thread members";
/// the welcome section (the 3.5 rem disc, the name, "Started by …") over the thread's three
/// messages; the composer `Message #Release checklist` (`ChannelHeader.tsx`,
/// `ThreadParentCrumb.module.css`, `ThreadWelcomeSection.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn thread_full_view_matches_golden() {
    let app = release_thread_full(false);
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("thread_full_view", &image, DEFAULT_TOLERANCE);
}

/// The full view of a thread whose first message is its starter (type 21): ada's message
/// from #general drawn in full, the 8 px divider under it, then the replies
/// (`ThreadSystemMessages.{tsx,module.css}` `ThreadStarterMessage`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn thread_starter_message_matches_golden() {
    let app = release_thread_full(true);
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("thread_starter_message", &image, DEFAULT_TOLERANCE);
}

/// The full view with the header's "Threads" open: the browser popout (30 rem wide on
/// `--background-secondary`), its header with "Create thread", the tabs "Active", "Closed",
/// "Closed private" (charlie moderates), the search box and "Joined" with "Release
/// checklist" (`ThreadBrowser.{tsx,module.css}`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn thread_browser_matches_golden() {
    use flaxative_ui::screens::main::threads::crumb;

    let mut app = release_thread_full(false);
    let mut local = local_with_emoji(&app);
    let at = iced::Rectangle {
        x: 1_184.0,
        y: 8.0,
        width: 32.0,
        height: 32.0,
    };
    for action in flaxative_ui::screens::main::threads::update(
        &mut local.account.threads,
        flaxative_ui::screens::main::threads::Message::Header(crumb::Message::Browser(at)),
        &app,
    ) {
        user(&mut app, action);
    }
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("thread_browser", &image, DEFAULT_TOLERANCE);
}

/// "Edit thread": the settings modal over the full view, with the name, "Hide after
/// inactivity" (3 days selected) and the slowmode slider ("Off") of a moderator
/// (`ThreadSettingsModal.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn thread_settings_matches_golden() {
    use flaxative_ui::screens::main::threads::settings;

    let app = release_thread_full(false);
    let mut local = local_with_emoji(&app);
    local.account.threads.settings = settings::Form::open(&app, Snowflake(RELEASE_THREAD));
    assert!(local.account.threads.settings.is_some());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("thread_settings", &image, DEFAULT_TOLERANCE);
}

/// The thread locked, seen by a member without MANAGE_THREADS: the composer is replaced by
/// "This thread is locked. Only moderators can send messages." with the `LockSimple` icon
/// (`ThreadComposerArea.tsx`, `BarrierBase`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn thread_locked_notice_matches_golden() {
    use flaxative_core::chat::thread_admin::ThreadNotice;
    use flaxative_ui::screens::main::threads::full_view;

    let mut app = release_thread_full(false);
    // charlie loses the Moderators role, and the thread is locked.
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch(
            "GUILD_MEMBER_UPDATE",
            json!({
                "guild_id": common::GUILD.to_string(),
                "user": {"id": CHARLIE.to_string(), "username": "charlie", "discriminator": "0000"},
                "roles": [],
                "joined_at": "2026-08-01T10:00:00.000Z",
                "mute": false,
                "deaf": false
            }),
        )
        .expect("GUILD_MEMBER_UPDATE"),
    ));
    let mut thread = serde_json::to_value(
        app.chat
            .threads
            .by_id
            .get(&Snowflake(RELEASE_THREAD))
            .expect("the thread"),
    )
    .expect("a channel");
    thread["thread_metadata"]["locked"] = json!(true);
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch("THREAD_UPDATE", thread).expect("THREAD_UPDATE"),
    ));
    assert_eq!(
        full_view::model(&app).expect("the full view").notice,
        Some(ThreadNotice::Locked)
    );
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("thread_locked_notice", &image, DEFAULT_TOLERANCE);
}

/// "Release checklist" as the selected channel with its whole history; with `starter`, its
/// first message is the type 21 starter pointing at the message that started it.
fn release_thread_full(starter: bool) -> App {
    let mut app = textchat_general(RELEASE_THREAD);
    user(
        &mut app,
        UserAction::OpenThreadFull(Snowflake(RELEASE_THREAD)),
    );
    release_thread_messages(&mut app);
    if starter {
        let first: Message = serde_json::from_value(json!({
            "id": (RELEASE_THREAD + 1).to_string(),
            "channel_id": RELEASE_THREAD.to_string(),
            "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
            "type": 21,
            "content": "",
            "timestamp": "2026-09-28T22:20:00.000Z",
            "message_reference": {
                "channel_id": GENERAL.to_string(),
                "message_id": RELEASE_THREAD.to_string(),
                "guild_id": common::GUILD.to_string(),
                "type": 0
            }
        }))
        .expect("the starter");
        app.apply(CoreEvent::Gateway(
            fluxer_proto::GatewayEvent::MessageCreate(Box::new(first)),
        ));
    }
    app
}

/// The textchat scenario's #general with "release" searched (Text chat 30): the bar holds the
/// query, and the results panel replaces the member list with `answer`.
fn textchat_searched(answer: fluxer_proto::models::SearchResponse) -> (App, Local) {
    use flaxative_ui::screens::main::search;

    let mut app = textchat_general(1_554_256_543_111_708_672);
    let mut local = local_with_emoji(&app);
    for message in [
        search::Message::Edit("release".to_owned()),
        search::Message::Submit,
    ] {
        for action in search::update(&mut local.account.search, message, &app) {
            user(&mut app, action);
        }
    }
    app.apply(CoreEvent::Api(ApiResult::SearchResults {
        id: app.chat.search.loading.expect("a search on its way"),
        response: Box::new(answer),
    }));
    (app, local)
}

/// The results panel (Text chat 30) with `fixtures/rest/search_results.json` answered: "31
/// results", the scope and sort buttons, the run in #general under its name with ada's result
/// as a card, the pagination bar with page 1 of 2 (`ChannelSearchResults.{tsx,module.css}`,
/// `SearchResultsHeader.tsx`, `MessageContextPrefix.module.css`, `Pagination.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn search_results_matches_golden() {
    let results = serde_json::from_str(include_str!("../../../fixtures/rest/search_results.json"))
        .expect("search_results.json");
    let (app, local) = textchat_searched(fluxer_proto::models::SearchResponse::Results(results));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("search_results", &image, DEFAULT_TOLERANCE);
}

/// The same while the server indexes the channel (`fixtures/rest/search_indexing.json`):
/// "Indexing" in the header, no menus, "Indexing channel" and its line
/// (`SearchResultsStateViews.tsx` `SearchIndexingState`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn search_indexing_matches_golden() {
    let (app, local) = textchat_searched(fluxer_proto::models::SearchResponse::Indexing);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("search_indexing", &image, DEFAULT_TOLERANCE);
}

/// #general's pins popout (Text chat 30) with `fixtures/rest/pins_page.json` answered as the
/// last page: "Pinned messages", ada's pinned message as a card, "You've reached the end" with
/// the community line (`ChannelPinsPopout.{tsx,module.css}`, `ChannelPinsContent.tsx`,
/// `MessagePreview.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn pins_popout_matches_golden() {
    let mut app = textchat_general(1_554_256_543_111_708_672);
    user(&mut app, UserAction::OpenPins(GENERAL));
    let mut page: fluxer_proto::models::PinsPage =
        serde_json::from_str(include_str!("../../../fixtures/rest/pins_page.json"))
            .expect("pins_page.json");
    page.has_more = false;
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: GENERAL,
        before: None,
        page,
    }));
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("pins_popout", &image, DEFAULT_TOLERANCE);
}

/// The inbox popout (Text chat 30) on "Bookmarks" with `fixtures/rest/saved_messages.json`
/// answered: the tab column, ada's bookmark under "general · Forked" with its X and the card,
/// the bookmark the user lost access to, the end state (`InboxPopout.{tsx,module.css}`,
/// `SavedMessagesContent.tsx`, `InboxMessageHeader.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn inbox_bookmarks_matches_golden() {
    let mut app = textchat_general(1_554_256_543_111_708_672);
    user(
        &mut app,
        UserAction::OpenInbox(flaxative_core::chat::InboxTab::Bookmarks),
    );
    app.apply(CoreEvent::Api(ApiResult::SavedMessages {
        id: app.chat.inbox.loading.expect("a request"),
        items: serde_json::from_str(include_str!("../../../fixtures/rest/saved_messages.json"))
            .expect("saved_messages.json"),
    }));
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("inbox_bookmarks", &image, DEFAULT_TOLERANCE);
}

const TEXTCHAT_READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
/// #general of the textchat scenario.
const TC_GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The user's own message of [`textchat_scenario`], the one edited inline.
const TC_MINE: u64 = 1_554_249_000_000_000_204;
/// Ada's message of [`textchat_scenario`], the one replied to.
const TC_ADAS: u64 = 1_554_249_000_000_000_205;

/// The devserver `textchat` scenario's READY (`fixtures/gateway/textchat_ready.json`: the
/// "Forked" guild with its custom emoji, ada, grace, linus and relay), #general open with the
/// end of a conversation (Text chat 25's composer screenshots).
fn textchat_scenario() -> App {
    let ready: Value = serde_json::from_str(TEXTCHAT_READY).expect("the textchat READY");
    let users = ready["d"]["users"]
        .as_array()
        .expect("READY's users")
        .clone();
    let author = |name: &str| {
        users
            .iter()
            .find(|user| user["username"] == name)
            .cloned()
            .expect("a READY user")
    };
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(TEXTCHAT_READY)));
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(TC_GENERAL));
    let texts = [
        (
            "grace",
            "2026-11-11T13:50:00Z",
            "Release checklist is up in the thread.",
        ),
        (
            "linus",
            "2026-11-11T13:51:30Z",
            "Signed tags are pushed for 0.4.0.",
        ),
        (
            "ada",
            "2026-11-11T13:53:00Z",
            "Who is writing the **changelog**?",
        ),
        (
            "relay",
            "2026-11-11T13:54:00Z",
            "build #212 passed on both runners",
        ),
        (
            "charlie",
            "2026-11-11T13:55:30Z",
            "I can take it after lunch.",
        ),
        (
            "ada",
            "2026-11-11T13:57:00Z",
            "Perfect, I will review it tonight.",
        ),
    ];
    let history: Vec<Message> = (0u64..)
        .zip(texts)
        .map(|(n, (name, timestamp, content))| {
            serde_json::from_value(json!({
                "id": (1_554_249_000_000_000_200 + n).to_string(),
                "channel_id": TC_GENERAL.to_string(),
                "author": author(name),
                "type": 0,
                "content": content,
                "timestamp": timestamp,
            }))
            .expect("a message")
        })
        .collect();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TC_GENERAL,
        before: None,
        items: history.into_iter().rev().collect(),
    }));
    app
}

/// Types `text` into the composer of #general, as the text box would tell the store.
fn type_into_composer(app: &mut App, text: &str) {
    user(
        app,
        UserAction::ComposerEdited {
            channel_id: TC_GENERAL,
            text: text.to_owned(),
            cursor: text.len(),
        },
    );
}

/// A stand-in for the Twemoji SVG at `url`: a smiley whose colour follows the path, so
/// different emoji look different. The real files are on the instance's static CDN; without a
/// picture a Unicode emoji falls back to the system font, which differs between machines (the
/// CI image has no emoji font).
fn twemoji_stand_in(url: &Url) -> flaxative_ui::images::LoadedImage {
    let palette = ["#ffcc4d", "#dd2e44", "#55acee", "#78b159", "#aa8dd8"];
    let fill = palette[url.path().len() % palette.len()];
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 36 36'>\
         <circle cx='18' cy='18' r='17' fill='{fill}'/>\
         <circle cx='12' cy='14' r='3' fill='#664500'/>\
         <circle cx='24' cy='14' r='3' fill='#664500'/>\
         <path d='M10 22 Q18 30 26 22' stroke='#664500' stroke-width='2.5' fill='none'/>\
         </svg>"
    );
    flaxative_ui::images::LoadedImage::Svg(std::sync::Arc::from(svg.into_bytes()))
}

/// [`local_for`] with stand-in pictures for the Twemoji SVGs the composer screens want (they are on
/// the instance's static CDN, not in the repository) and for the custom emoji, as
/// `rich_text_with_emoji` draws them, and a gradient for any other picture not yet loaded
/// (Text chat 25's composer goldens).
fn local_with_composer_emoji(app: &App) -> Local {
    with_stand_ins(app, local_for(app))
}

/// `local` with the stand-ins of [`local_with_composer_emoji`] for every picture the screen
/// wants and does not have yet.
fn with_stand_ins(app: &App, mut local: Local) -> Local {
    use flaxative_ui::images::LoadedImage;
    use flaxative_ui::screens::main;

    let model = main::model(app);
    let (still, _) = main::media::wanted(&model, app, &local);
    for url in still {
        if url.path().ends_with(".svg") {
            let picture = twemoji_stand_in(&url);
            local.media.images.insert(url, picture);
        } else if local.media.images.get(&url).is_none() {
            // A custom emoji the devserver's pictures do not cover: a gradient.
            let picture = image::RgbaImage::from_fn(128, 128, |x, y| {
                let shade = u8::try_from((x + y) / 2).unwrap_or(u8::MAX);
                image::Rgba([shade, 120, 255 - shade, 255])
            });
            local.media.images.insert(url, LoadedImage::Still(picture));
        }
    }
    local
}

/// Replying to ada with the mention on (Text chat 25): the reply bar on top of the composer
/// box, "Replying to **ada**", "@ ON" and the cancel button; a draft in the box
/// (`ChannelReplyBar.{tsx,module.css}`, `textarea/InputWrapper.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn composer_reply_matches_golden() {
    let mut app = textchat_scenario();
    user(
        &mut app,
        UserAction::StartReply {
            channel_id: GENERAL,
            message_id: Snowflake(TC_ADAS),
            mention: true,
        },
    );
    type_into_composer(&mut app, "Thanks! I will ping you when it is up.");
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("composer_reply", &image, DEFAULT_TOLERANCE);
}

/// "@" typed (Text chat 25): the mentions popup over the composer, members first (recent
/// authors first) with their 24 px avatars (#211), then roles and `@everyone`/`@here`, the
/// first row selected (`Autocomplete.module.css`, `AutocompleteItem.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn composer_autocomplete_mentions_matches_golden() {
    let mut app = textchat_scenario();
    type_into_composer(&mut app, "@");
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("composer_autocomplete_mentions", &image, DEFAULT_TOLERANCE);
}

/// ":wave" typed (Text chat 25): the emoji popup, Unicode emoji (stand-in Twemoji
/// pictures) and the guild's "blobwave" (a stand-in gradient), 1.5 rem each, with "Default emoji" or the guild's
/// name on the right (`AutocompleteEmoji.{tsx,module.css}`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn composer_autocomplete_emoji_matches_golden() {
    let mut app = textchat_scenario();
    type_into_composer(&mut app, "bye :wave");
    let local = local_with_composer_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("composer_autocomplete_emoji", &image, DEFAULT_TOLERANCE);
}

/// The user's own message edited inline (Text chat 25): the edit box in the row with the
/// message's text, "Escape to cancel • Enter to save" under it
/// (`EditingMessageInput.{tsx,module.css}`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn composer_edit_inline_matches_golden() {
    let mut app = textchat_scenario();
    user(
        &mut app,
        UserAction::StartEdit {
            channel_id: TC_GENERAL,
            message_id: Snowflake(TC_MINE),
        },
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("composer_edit_inline", &image, DEFAULT_TOLERANCE);
}

/// A draft near the 2000-character limit (Text chat 25): the box grown with its text, the
/// counter (characters left, in `--status-danger` under 50) in its corner
/// (`MessageCharacterCounter.module.css`, `CharacterCounter.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn composer_counter_matches_golden() {
    let mut app = textchat_scenario();
    let sentence = "The changelog lists every fix of the release, one line each. ";
    let mut text = sentence.repeat(32);
    text.truncate(1_968);
    type_into_composer(&mut app, &text);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("composer_counter", &image, DEFAULT_TOLERANCE);
}

/// Files for #general's tray (Text chat 26): a picture, a text file and an archive marked as
/// a spoiler by its name.
fn attach_three(app: &mut App) {
    use flaxative_core::chat::{FileRef, FileSource};
    let file = |id: u64, name: &str, size: u64, content_type: &str| FileRef {
        id,
        source: FileSource::Path(std::path::PathBuf::from(format!("/tmp/{name}"))),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    };
    user(
        app,
        UserAction::AddFiles {
            channel_id: TC_GENERAL,
            files: vec![
                file(1, "holiday.png", 1_843_200, "image/png"),
                file(2, "release-notes.txt", 37_300, "text/plain"),
                file(3, "SPOILER_ending.zip", 3 * 1024 * 1024, "application/zip"),
            ],
        },
    );
}

/// The upload tray (Text chat 26): three tiles in the composer's box above the text, each
/// with its icon, name, size and extension and the spoiler / edit / remove bar over its
/// corner; the spoiler covered (`ChannelAttachmentArea.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn upload_tray_matches_golden() {
    let mut app = textchat_scenario();
    attach_three(&mut app);
    type_into_composer(&mut app, "Photos from the weekend");
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("upload_tray", &image, DEFAULT_TOLERANCE);
}

/// The upload tray with the picture's preview (#782): the image file's tile shows it over
/// its whole media box, cropped to fill it (`.media { object-fit: cover }`); the other files
/// keep their icons.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn upload_tray_thumbnail_matches_golden() {
    let mut app = textchat_scenario();
    attach_three(&mut app);
    type_into_composer(&mut app, "Photos from the weekend");
    let mut local = local_for(&app);
    // A sunset: a sky from orange to violet, a sun, the sea.
    let picture = image::RgbaImage::from_fn(640, 480, |x, y| {
        let (dx, dy) = (f64::from(x) - 400.0, f64::from(y) - 260.0);
        if dx.hypot(dy) < 70.0 {
            return image::Rgba([255, 214, 120, 255]);
        }
        if y > 300 {
            return image::Rgba([30, 60, 110, 255]);
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a channel between 0 and 255"
        )]
        let mix = |top: f64, bottom: f64| (top + (bottom - top) * f64::from(y) / 300.0) as u8;
        image::Rgba([mix(90.0, 250.0), mix(50.0, 120.0), mix(150.0, 60.0), 255])
    });
    local.media.previews.insert(1, picture);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("upload_tray_thumbnail", &image, DEFAULT_TOLERANCE);
}

/// Files dragged over the window with Shift held (Text chat 26): the window dimmed under
/// "Upload directly to #general" (`UploadDropModal.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn upload_drop_overlay_matches_golden() {
    let app = textchat_scenario();
    let mut local = local_for(&app);
    local.account.messages.composer.drop.hover();
    local.account.messages.composer.drop.modifiers(true);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("upload_drop_overlay", &image, DEFAULT_TOLERANCE);
}

/// "Edit attachment" of the picture (Text chat 26): file name, alt text with its counter,
/// "Mark as spoiler", Cancel and Save (`AttachmentEditModal.tsx`, `Modal.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn attachment_edit_modal_matches_golden() {
    use flaxative_ui::screens::main::composer::{Message as Composer, attachments};
    use flaxative_ui::screens::main::messages;
    let mut app = textchat_scenario();
    attach_three(&mut app);
    let mut local = local_for(&app);
    let actions = messages::update(
        &mut local.account.messages,
        messages::Message::Composer(Composer::Tray(attachments::Message::Edit(0))),
        &app,
    );
    assert!(actions.is_empty());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("attachment_edit_modal", &image, DEFAULT_TOLERANCE);
}

/// A message sent with files on its way (Text chat 26): the pending message with a
/// progress card per file at 40 % and "Cancel upload" (`MessageUploadProgress.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn upload_progress_matches_golden() {
    let mut app = textchat_scenario();
    attach_three(&mut app);
    type_into_composer(&mut app, "Photos from the weekend");
    user(&mut app, UserAction::SendDraft(TC_GENERAL));
    let nonce = app
        .chat
        .uploads
        .jobs
        .keys()
        .next()
        .cloned()
        .expect("an upload job");
    let total = app.chat.uploads.jobs[&nonce].total;
    app.apply(CoreEvent::Upload(
        flaxative_core::chat::UploadEvent::Progress {
            nonce,
            sent: total * 2 / 5,
            total,
        },
    ));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("upload_progress", &image, DEFAULT_TOLERANCE);
}

/// The view-local state with the expression picker open on `tab` in #general (Text chat 27),
/// searched for `query`, its pictures loaded with stand-ins.
fn local_with_picker(
    app: &App,
    tab: flaxative_ui::screens::main::expressions::Tab,
    query: &str,
) -> Local {
    use flaxative_ui::screens::main::expressions::{self, Message, emoji_grid};

    let mut local = local_for(app);
    local.expressions.toggle(TC_GENERAL, tab, None);
    local.account.messages.composer.expression_button = local.expressions.selected_button();
    if !query.is_empty() {
        let _ = expressions::update(
            &mut local.expressions,
            Message::Emoji(emoji_grid::Message::Query(query.to_owned())),
            app,
        );
    }
    with_stand_ins(app, local)
}

/// The expression picker on its emoji tab (Text chat 27): the tabs, the search bar with the
/// skin tone button, the rail (the guild's icon, then the categories), the guild's custom
/// emoji and the first categories in 48 px cells, the empty inspector
/// (`ExpressionPickerPopout.module.css`, `EmojiPicker.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn emoji_picker_matches_golden() {
    let app = textchat_scenario();
    let local = local_with_picker(
        &app,
        flaxative_ui::screens::main::expressions::Tab::Emojis,
        "",
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("emoji_picker", &image, DEFAULT_TOLERANCE);
}

/// "wave" searched in the emoji picker (Text chat 27): one section of results, Unicode and
/// the guild's "blobwave", ranked as the original (`EmojiPickerSearchBar.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn emoji_picker_search_matches_golden() {
    let app = textchat_scenario();
    let local = local_with_picker(
        &app,
        flaxative_ui::screens::main::expressions::Tab::Emojis,
        "wave",
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("emoji_picker_search", &image, DEFAULT_TOLERANCE);
}

/// The stickers tab (Text chat 27): the guild's two stickers in 120 px tracks under its
/// header, its icon in the rail (`StickersPicker.tsx`, `StickerPickerConstants.ts`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sticker_picker_matches_golden() {
    let app = textchat_scenario();
    let local = local_with_picker(
        &app,
        flaxative_ui::screens::main::expressions::Tab::Stickers,
        "",
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("sticker_picker", &image, DEFAULT_TOLERANCE);
}

/// `fixture` (a `fixtures/rest/channel_*.json`) moved into the `textchat` guild's Lobby as
/// `id` at `position`.
fn lobby_channel(fixture: &str, id: u64, position: u32) -> Value {
    let mut channel: Value = serde_json::from_str(fixture).expect("channel fixture");
    channel["id"] = json!(id.to_string());
    channel["guild_id"] = json!(common::GUILD.to_string());
    channel["parent_id"] = json!("1554245919271026688");
    channel["position"] = json!(position);
    channel["permission_overwrites"] = json!([]);
    channel
}

fn create_channel(app: &mut App, channel: Value) {
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch("CHANNEL_CREATE", channel).expect("a channel"),
    ));
}

/// The `textchat` guild with a channel of every sidebar type (Text chat 43): its READY
/// already has an announcement, a forum, a media, a link and a voice channel (Text chat 41);
/// a locked and a mature text channel are added; #general open.
fn channel_types_app() -> App {
    let mut app = common::textchat_app(None);
    let text = include_str!("../../../fixtures/rest/channel_text.json");
    let base = 1_554_245_923_565_994_000;
    let mut locked = lobby_channel(text, base + 6, 14);
    locked["name"] = json!("staff");
    locked["permission_overwrites"] = json!([
        {"id": common::GUILD.to_string(), "type": 0, "allow": "0", "deny": "1024"},
        {"id": CHARLIE.to_string(), "type": 1, "allow": "1024", "deny": "0"}
    ]);
    create_channel(&mut app, locked);
    let mut mature = lobby_channel(text, base + 7, 15);
    mature["name"] = json!("after-dark");
    mature["nsfw"] = json!(true);
    create_channel(&mut app, mature);
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

/// Every channel type in the sidebar (Text chat 43, spec §18.2): the fork's text,
/// announcement, forum, link and voice icons, the media channel's `ImagesSquare`, the locked
/// and mature text icons.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sidebar_channel_types_matches_golden() {
    let app = channel_types_app();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("sidebar_channel_types", &image, DEFAULT_TOLERANCE);
}

/// The link channel clicked (Text chat 43, spec §18.2.3): the external-link warning over
/// the screen, its host not trusted, the box unticked.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn external_link_warning_matches_golden() {
    let mut app = channel_types_app();
    user(
        &mut app,
        UserAction::OpenExternal {
            url: "https://example.org/handbook/getting-started".to_owned(),
        },
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("external_link_warning", &image, DEFAULT_TOLERANCE);
}

/// The user's personal notes open with nothing in them (Text chat 43, spec §18.2.7): the
/// entry above the DM list (selected), the header's icon and "Personal notes" with Pins
/// only, `PersonalNotesWelcomeSection` with the wavy divider over the composer.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn personal_notes_welcome_matches_golden() {
    let mut app = common::textchat_app(None);
    let mut notes: Value = serde_json::from_str(include_str!(
        "../../../fixtures/rest/channel_personal_notes.json"
    ))
    .expect("notes fixture");
    notes["id"] = json!(CHARLIE.to_string());
    notes["last_message_id"] = Value::Null;
    create_channel(&mut app, notes);
    let me = Snowflake(CHARLIE);
    user(&mut app, UserAction::SelectChannel(me));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: me,
        before: None,
        items: Vec::new(),
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("personal_notes_welcome", &image, DEFAULT_TOLERANCE);
}

/// [`textchat_scenario`] with the pointer on Ada's last message (Text chat 29): its hover bar
/// at the top right of the row, three quick reactions (stand-in Twemoji pictures), the
/// divider, Add reaction, Reply, Forward and More (`MessageActionBar.{tsx,module.css}`,
/// `ActionToolbar.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn message_hover_bar_matches_golden() {
    use flaxative_ui::screens::main::media::Hovered;

    let app = textchat_scenario();
    let mut local = local_for(&app);
    local.media.hover(Hovered::Message(Snowflake(TC_ADAS)));
    let local = with_stand_ins(&app, local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("message_hover_bar", &image, DEFAULT_TOLERANCE);
}

/// A [`context_menu`](flaxative_ui::widgets::context_menu) of `items` over the main screen of the
/// basic scenario, opened at `anchor` with the submenu `open` open.
fn context_menu_over_main(
    items: Vec<flaxative_ui::widgets::context_menu::Item<'static, flaxative_ui::UiMessage>>,
    anchor: iced::Point,
    open: Option<usize>,
) -> image::RgbaImage {
    use flaxative_ui::widgets::context_menu::{self, Menu};
    use flaxative_ui::{UiMessage, WindowEvent};

    let app = basic_scenario();
    let local = local_for(&app);
    let menu = Menu {
        items,
        anchor,
        open_submenu: open,
        on_submenu: Box::new(|_| UiMessage::Window(WindowEvent::Focused)),
        on_close: UiMessage::Window(WindowEvent::Focused),
    };
    render(context_menu::view(view(&app, &local), menu), SIZE)
}

/// An action row of a test menu: it copies its own label.
fn menu_action(
    label: &str,
) -> flaxative_ui::widgets::context_menu::Item<'static, flaxative_ui::UiMessage> {
    flaxative_ui::widgets::context_menu::Item::Action {
        label: label.to_owned(),
        on_press: flaxative_ui::UiMessage::Copy(label.to_owned()),
        danger: false,
        hint: None,
        disabled: false,
        icon: None,
    }
}

/// The context menu sized to its content (Daily use 8, #367, #443): a card as wide as its
/// widest label, "Audio sources: Entire system" on one line, a label past 21.5 rem cut with
/// an ellipsis, and the "Mute channel" submenu (its row also mutes when clicked) open with
/// the original's durations, 10 px past its row (`ContextMenu.module.css:18-43,351-369`,
/// `ContextMenu.tsx:66-68`, `TimeWindowPresets.ts:82-139`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn context_menu_long_labels_matches_golden() {
    use flaxative_ui::UiMessage;
    use flaxative_ui::widgets::context_menu::Item;

    let durations = [
        "For 15 minutes",
        "For 30 minutes",
        "For 1 hour",
        "For 3 hours",
        "For 4 hours",
        "For 8 hours",
        "For 24 hours",
        "For 3 days",
        "Until I turn it back on",
    ];
    let items = vec![
        menu_action("Mark as read"),
        Item::Separator,
        menu_action("Audio sources: Entire system"),
        menu_action("Notification settings for #a-channel-whose-name-goes-on-and-on-and-on"),
        Item::Separator,
        Item::Submenu {
            label: "Mute channel".to_owned(),
            items: durations.into_iter().map(menu_action).collect(),
            on_press: Some(UiMessage::Copy("Mute channel".to_owned())),
        },
        Item::Toggle {
            label: "Hide muted channels".to_owned(),
            checked: true,
            on_toggle: UiMessage::Copy("Hide muted channels".to_owned()),
        },
    ];
    let image = context_menu_over_main(items, iced::Point::new(180.0, 160.0), Some(5));
    assert_matches_golden("context_menu_long_labels", &image, DEFAULT_TOLERANCE);
}

/// The rows Daily use adds to the context menu (Daily use 8): an "Unmute channel" row with
/// its "Muted until …" hint under the label in `.75rem`, a disabled row drawn faded, a row
/// with an icon at its end and a danger row (`ContextMenu.module.css:56-200`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn context_menu_hint_row_matches_golden() {
    use flaxative_ui::UiMessage;
    use flaxative_ui::theme::icons::IconName;
    use flaxative_ui::widgets::context_menu::Item;

    let items = vec![
        Item::Action {
            label: "Mark as read".to_owned(),
            on_press: UiMessage::Copy("Mark as read".to_owned()),
            danger: false,
            hint: None,
            disabled: true,
            icon: None,
        },
        Item::Separator,
        Item::Action {
            label: "Unmute channel".to_owned(),
            on_press: UiMessage::Copy("Unmute channel".to_owned()),
            danger: false,
            hint: Some("Muted until 14/11/2026, 18:30".to_owned()),
            disabled: false,
            icon: None,
        },
        Item::Action {
            label: "Notification settings".to_owned(),
            on_press: UiMessage::Copy("Notification settings".to_owned()),
            danger: false,
            hint: None,
            disabled: false,
            icon: Some(IconName::Bell),
        },
        Item::Separator,
        Item::Action {
            label: "Leave community".to_owned(),
            on_press: UiMessage::Copy("Leave community".to_owned()),
            danger: true,
            hint: None,
            disabled: false,
            icon: None,
        },
    ];
    let image = context_menu_over_main(items, iced::Point::new(180.0, 160.0), None);
    assert_matches_golden("context_menu_hint_row", &image, DEFAULT_TOLERANCE);
}

/// The context menu of Ada's last message, opened by a right click (Text chat 29, #129): the
/// four quick reactions, Add reaction, Reply, Forward, Create thread, Copy text, Pin message, Bookmark
/// message, Mark as unread, Copy message link, Delete message, Copy message ID
/// (`MessageContextMenu.tsx`, `ContextMenu.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn message_context_menu_matches_golden() {
    let (app, local) = message_context_menu_scene();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("message_context_menu", &image, DEFAULT_TOLERANCE);
}

/// The scene of `message_context_menu_matches_golden`, also drawn in the light theme.
fn message_context_menu_scene() -> (App, Local) {
    use flaxative_ui::screens::main::message_actions::{self, Message};

    let app = textchat_scenario();
    let mut local = local_for(&app);
    let _ = message_actions::update(
        &mut local.account.messages.actions,
        Message::OpenMenu {
            channel_id: TC_GENERAL,
            message_id: Snowflake(TC_ADAS),
            position: iced::Point::new(640.0, 220.0),
        },
        &app,
    );
    let local = with_stand_ins(&app, local);
    (app, local)
}

/// The same context menu while read aloud speaks (read aloud Task 14): "Stop speaking" with
/// the slashed speaker in place of "Speak message" (`MessageActionMenu.tsx:407-421`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn message_menu_stop_speaking_matches_golden() {
    use flaxative_core::read_aloud::machine::ReadAloudAction;
    let mut app = textchat_scenario();
    user(
        &mut app,
        UserAction::ReadAloud(ReadAloudAction::SpeakMessage {
            channel_id: TC_GENERAL,
            message_id: Snowflake(TC_ADAS),
        }),
    );
    let mut local = local_for(&app);
    let _ = flaxative_ui::screens::main::message_actions::update(
        &mut local.account.messages.actions,
        flaxative_ui::screens::main::message_actions::Message::OpenMenu {
            channel_id: TC_GENERAL,
            message_id: Snowflake(TC_ADAS),
            position: iced::Point::new(640.0, 220.0),
        },
        &app,
    );
    let local = with_stand_ins(&app, local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("message_menu_stop_speaking", &image, DEFAULT_TOLERANCE);
}

/// "Delete message" asked for Ada's last message (Text chat 29): the question, the message
/// as the list draws it, the Shift tip, Cancel and the red Delete (`ConfirmModal.{tsx,
/// module.css}`, `Modal.module.css` `.root.small`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn delete_confirm_matches_golden() {
    let mut app = textchat_scenario();
    user(
        &mut app,
        UserAction::DeleteMessage {
            channel_id: TC_GENERAL,
            message_id: Snowflake(TC_ADAS),
            confirmed: false,
        },
    );
    let local = with_stand_ins(&app, local_for(&app));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("delete_confirm", &image, DEFAULT_TOLERANCE);
}

/// The forward modal for Ada's last message with her DM chosen (Text chat 29): the search,
/// the group DM and the DM, the checkboxes, the comment field and "Send (1/5)"
/// (`ForwardModal.{tsx,module.css}`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forward_modal_matches_golden() {
    use flaxative_ui::screens::main::message_actions::forward;

    let app = textchat_scenario();
    let mut local = local_for(&app);
    let mut state = forward::State::new(TC_GENERAL, Snowflake(TC_ADAS));
    state.toggle(Snowflake(1_554_246_065_299_914_752));
    local.account.messages.actions.forward = Some(state);
    let local = with_stand_ins(&app, local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forward_modal", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario after two more messages arrived (Text chat 33): #general's list with
/// the new-messages divider ("NEW") before the first message after the one read last, and
/// the new-messages bar over the list, "3 new messages since …" and "Mark as read"
/// (`ChannelDivider.module.css`, `NewMessagesBar.tsx`, `ChannelMessages.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn message_list_new_divider_matches_golden() {
    let mut app = basic_scenario();
    let live: Value = serde_json::from_str(MESSAGE_CREATE).expect("the MESSAGE_CREATE fixture");
    for (n, (author, content)) in [
        (BOB, "Back from lunch. What did I miss?"),
        (ADA, "The reconnect fix, see above."),
    ]
    .into_iter()
    .enumerate()
    {
        let mut message = live["d"].clone();
        let id = 1_554_250_000_000_000_003 + n as u64;
        message["id"] = Value::String(id.to_string());
        message["author"]["id"] = Value::String(author.to_string());
        message["author"]["username"] =
            Value::String(if author == BOB { "bob" } else { "ada" }.to_owned());
        message["content"] = Value::String(content.to_owned());
        message["timestamp"] = Value::String(format!("2026-11-11T14:0{}:00.000Z", 3 + n));
        app.apply(CoreEvent::Gateway(
            fluxer_proto::GatewayEvent::from_dispatch("MESSAGE_CREATE", message)
                .expect("a message"),
        ));
    }
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("message_list_new_divider", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario after a jump to a message of the day before (Text chat 33): the
/// messages around it are loaded and do not reach the newest one, so the pill at the bottom
/// of the list says "You're viewing older messages" with "Jump to present"
/// (`ChannelMessages.tsx` `JumpToPresentBar`, `ChannelMessages.module.css`). The message
/// jumped to is lit up in the middle of the list (`jumpFixTarget`, #848).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn jump_to_present_matches_golden() {
    let mut app = basic_scenario();
    let target = Snowflake(1_554_248_000_000_000_010);
    user(
        &mut app,
        UserAction::JumpToMessage {
            channel_id: GENERAL,
            message_id: target,
        },
    );
    let around: Vec<Message> = (0..20_u64)
        .rev()
        .map(|n| {
            serde_json::from_value(json!({
                "id": (target.0 - 10 + n).to_string(),
                "channel_id": GENERAL.to_string(),
                "author": {
                    "id": if n % 3 == 0 { BOB } else { ADA }.to_string(),
                    "username": if n % 3 == 0 { "bob" } else { "ada" },
                    "discriminator": "0000",
                },
                "type": 0,
                "content": format!("An older message about the build, number {n}."),
                "timestamp": format!("2026-11-10T09:{:02}:00Z", 10 + n),
            }))
            .expect("a message")
        })
        .collect();
    app.apply(CoreEvent::Api(ApiResult::MessagesAround {
        channel_id: GENERAL,
        around: target,
        items: around,
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("jump_to_present", &image, DEFAULT_TOLERANCE);
}

/// Settings → Chat (Text chat 33): Display (media display, link previews, reactions, the
/// spoiler radio) and Input ("Turn text smileys into emoji"), the account's defaults
/// (`ChatSettingsTab.tsx`, `chat_settings_tab/DisplayTab.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_chat_matches_golden() {
    let mut app = basic_scenario();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::ChatSettings)),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_chat", &image, DEFAULT_TOLERANCE);
}

/// Settings → Advanced → Chat (Text chat 33): the rows of the original's Advanced tab chat
/// category, switches and "Configure" (`AdvancedChatControls.tsx`), "Trust all external
/// links" after "Strip tracking parameters from URLs" (Daily use 37c), with "Keep attachments
/// when clearing an edit" turned on. The section is below Experimental and Media, so the frame is the settings
/// navigation and the section alone, laid out as the page lays out a panel.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_advanced_chat_matches_golden() {
    use flaxative_core::chat::settings::ChatSettingChange;
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, advanced_chat, nav};
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row};
    use iced::{Fill, Padding};

    let mut app = basic_scenario();
    user(
        &mut app,
        UserAction::SetChatSetting(ChatSettingChange::KeepAttachmentsOnEmptyEdit(true)),
    );
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AdvancedSettings)),
    );
    let model = settings::model(&app);
    let section =
        advanced_chat::view(&advanced_chat::model(&app)).map(SettingsMessage::AdvancedChat);
    let page = container(container(section).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    // 1060 px high: the whole section, with the rows of Settings plan Task 20 at its end.
    let image = render(view.map(flaxative_ui::UiMessage::Settings), (1280, 1060));
    assert_matches_golden("settings_advanced_chat", &image, DEFAULT_TOLERANCE);
}

/// In #Hangout with #general open, just after ada played the airhorn and relay a sound
/// with Forked's custom emoji: each emoji, 16 px, after their name in the sidebar
/// (`SoundboardEffectEmoji variant="inline"`, `VoiceParticipantItem.tsx:290`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sidebar_voice_effect_matches_golden() {
    let mut app = joining_hangout();
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, "amber-kestrel"));
    voice_update(&mut app, voice_state(ADA, "brisk-marten"));
    let mut relay = voice_state(BOB, "quiet-otter");
    relay["self_mute"] = true.into();
    voice_update(&mut app, relay);
    for frame in [
        include_str!("../../../fixtures/gateway/voice_channel_effect_send.json"),
        include_str!("../../../fixtures/gateway/voice_channel_effect_send_custom_emoji.json"),
    ] {
        app.apply(CoreEvent::Gateway(dispatch(frame)));
    }
    let mut local = local_for(&app);
    common::load_emoji_images(&app, &mut local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("sidebar_voice_effect", &image, DEFAULT_TOLERANCE);
}

/// The textchat scenario with the featured GIFs fetched (`fixtures/rest/gifs_featured.json`)
/// and the picker open on its GIFs tab.
fn gif_picker_scenario() -> (App, Local) {
    use flaxative_core::chat::GifView;
    use flaxative_ui::screens::main::expressions::Tab;

    let mut app = textchat_scenario();
    user(&mut app, UserAction::OpenGifView(GifView::Default));
    app.apply(CoreEvent::Api(ApiResult::GifsFeatured(Box::new(
        serde_json::from_str(include_str!("../../../fixtures/rest/gifs_featured.json"))
            .expect("gifs_featured fixture"),
    ))));
    let mut local = local_for(&app);
    local.expressions.toggle(TC_GENERAL, Tab::Gifs, None);
    local.account.messages.composer.expression_button = local.expressions.selected_button();
    (app, local)
}

/// The GIF picker's default view (Text chat 28): the search field "Search Klipy", then the
/// Favorites, "Trending GIFs" and featured category tiles in two 200 px lanes, each name
/// over its darkened preview (`GifPickerGridData.ts`, `GifPicker.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn gif_picker_categories_matches_golden() {
    let (app, local) = gif_picker_scenario();
    let local = with_stand_ins(&app, local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("gif_picker_categories", &image, DEFAULT_TOLERANCE);
}

/// A category's results in the GIF picker (Text chat 28): the back button and "GIFs" in the
/// header, the GIFs of `fixtures/rest/gifs_search.json` in the masonry (`GifPickerHeader.tsx`,
/// `GifPickerGrid.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn gif_picker_results_matches_golden() {
    use flaxative_core::chat::GifView;

    let (mut app, local) = gif_picker_scenario();
    user(
        &mut app,
        UserAction::OpenGifView(GifView::Category("happy".to_owned())),
    );
    app.apply(CoreEvent::Api(ApiResult::GifSearchResults {
        query: "happy".to_owned(),
        gifs: serde_json::from_str(include_str!("../../../fixtures/rest/gifs_search.json"))
            .expect("gifs_search fixture"),
    }));
    let local = with_stand_ins(&app, local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("gif_picker_results", &image, DEFAULT_TOLERANCE);
}

/// The store of the basic scenario once the updater runtime started a release build
/// (2026.1101.7, nightly) and its first check found the nightly fixture (2026.1113.412),
/// with "Install updates automatically when quitting" off: the button offers it.
fn update_available() -> App {
    update_checked(
        "2026.1101.7",
        include_bytes!("../../../fixtures/update/nightly_v1.json"),
    )
}

/// The basic scenario on release `installed` (install on quit off), the first check answered
/// with the manifest `manifest` (a `fixtures/update/` file).
fn update_checked(installed: &str, manifest: &[u8]) -> App {
    use flaxative_core::update::{BuildInfo, InstallCapability, UpdateAction, UpdateEvent};
    use fluxer_proto::update::{Channel, PlatformKey, parse_manifest};

    let mut app = basic_scenario();
    app.apply(CoreEvent::Update(UpdateEvent::Started {
        build: BuildInfo {
            version: Some(installed.parse().expect("a release version")),
            channel: Channel::Nightly,
            commit: "0123456789ab".to_owned(),
            platform: Some(PlatformKey::LinuxX86_64),
        },
        install: InstallCapability::Restart,
        install_location: Some(r"C:\Users\ada\AppData\Local\Flaxative\current".to_owned()),
        now_ms: 1_000,
    }));
    user(
        &mut app,
        UserAction::Update(UpdateAction::SetAutomatic(false)),
    );
    let id = app.machine.update.next_check.expect("a check is scheduled");
    app.apply(CoreEvent::Timer(id));
    let manifest = parse_manifest(
        manifest,
        &Url::parse("https://git.forked.io/charles/fluxer-native/releases/download/update-feed/")
            .expect("feed URL"),
        Channel::Nightly,
    )
    .expect("the nightly fixture parses");
    app.apply(CoreEvent::Update(UpdateEvent::Checked {
        channel: Channel::Nightly,
        result: Ok(Some(manifest)),
        now_ms: 20_000,
    }));
    app
}

/// "Keyboard shortcut to jump to unread" of the forum "ideas": an image, the user is in it.
const FORUM_SHORTCUT: u64 = 1_553_959_083_072_028_683;

/// The `textchat` scenario's forum "ideas" or media channel "gallery" with the devserver's
/// posts (Text chat 45), its images and emoji loaded.
fn forum_screen(forum: Snowflake) -> (App, Local) {
    let app = common::forum_app(forum);
    let local = with_forum_pictures(&app, local_with_emoji(&app));
    (app, local)
}

/// `local` with the forum cards' pictures, drawn as the devserver draws attachments
/// (`fluxer_devserver::images::picture`, seeded by the attachment's path).
fn with_forum_pictures(app: &App, mut local: Local) -> Local {
    use flaxative_ui::images::LoadedImage;

    for url in flaxative_ui::screens::main::forum::wanted(app) {
        if url.path().starts_with("/media/attachments/") {
            let picture = fluxer_devserver::images::picture(url.path(), 480, 360);
            local.media.images.insert(url, LoadedImage::Still(picture));
        }
    }
    local
}

/// The forum "ideas" as a list (Text chat 45, spec §18.2.1): the header without the member
/// toggle and pins, "Post guidelines" collapsed, the search card ("Search or create a
/// post..." and "New post"), the filter row ("Sort & view", the four tag pills), then the
/// pinned post and the active ones as list cards with their tags, title, "author: preview",
/// 👍 count, message count and last activity, and a thumbnail where the starter has an image
/// (`ForumChannelView.tsx`, `ForumToolbar.tsx`, `ForumPostCard.tsx`, `Forum.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_list_matches_golden() {
    let (app, local) = forum_screen(common::IDEAS);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_list", &image, DEFAULT_TOLERANCE);
}

/// The media channel "gallery": always the gallery, cards in `minmax(14rem, 1fr)` columns
/// with the starter's picture in a 4:3 area and `Play` over the videos (`.postGrid`,
/// `.cardMedia`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_gallery_matches_golden() {
    let (app, local) = forum_screen(common::GALLERY);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_gallery", &image, DEFAULT_TOLERANCE);
}

/// "ideas" as a list where some posts' starters have reactions (#620): beside the footer's
/// 👍, "Per-channel notification sounds" shows 🎉 5 (the user's, in the brand tint), the
/// custom `blobwave` 3 and 🚀 1 as the message's reaction pills on one line above the footer;
/// "Compact mode for the member list" has twenty: as many as fit on the line, then "+N"; the
/// pinned post has none.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_list_reactions_matches_golden() {
    let app = common::forum_app_with_reactions(common::IDEAS);
    let local = with_forum_pictures(&app, local_with_emoji(&app));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_list_reactions", &image, DEFAULT_TOLERANCE);
}

/// The same posts of "ideas" as gallery cards (#620): the narrower cards hold fewer pills
/// before "+N".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_gallery_reactions_matches_golden() {
    let mut app = common::forum_app_with_reactions(common::IDEAS);
    user(
        &mut app,
        UserAction::Forum(flaxative_core::chat::ForumAction::SetLayout(
            fluxer_proto::ForumLayout::Grid,
        )),
    );
    let local = with_forum_pictures(&app, local_with_emoji(&app));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_gallery_reactions", &image, DEFAULT_TOLERANCE);
}

/// "ideas" with "Sort & view" open under its pill: "Sort by" (Recently active, Date posted)
/// and "View as" (List, Gallery) with their radios (`ForumSortViewPanel`, `.sortPanel`), and
/// #780's "Show" (Active, Archived, All) in the same style.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_sort_popout_matches_golden() {
    let (app, mut local) = forum_screen(common::IDEAS);
    local.account.forum.sort_open = Some(iced::Rectangle::new(
        iced::Point::new(408.0, 184.0),
        iced::Size::new(129.0, 34.0),
    ));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_sort_popout", &image, DEFAULT_TOLERANCE);
}

/// `forum` of [`forum_screen`] under the archived-post `filter` (#780), with only the pinned
/// post and the first `active` other active posts left, so the end of the list is on screen.
fn forum_trimmed(
    forum: Snowflake,
    filter: flaxative_core::chat::ArchivedFilter,
    active: usize,
    layout: Option<fluxer_proto::ForumLayout>,
) -> (App, Local) {
    let mut app = common::forum_app_filtered(forum, filter);
    if let Some(layout) = layout {
        user(
            &mut app,
            UserAction::Forum(flaxative_core::chat::ForumAction::SetLayout(layout)),
        );
    }
    let model = flaxative_core::selectors::forum_view(&app, forum);
    let current = model
        .sections
        .iter()
        .find(|section| section.title.is_none())
        .map(|section| section.posts.clone())
        .unwrap_or_default();
    for post in current.iter().skip(1 + active) {
        app.chat.threads.by_id.remove(post);
        for posts in app.chat.threads.by_parent.values_mut() {
            posts.retain(|id| id != post);
        }
    }
    let local = with_forum_pictures(&app, local_with_emoji(&app));
    (app, local)
}

/// #780: "ideas" under the default "Active" filter with a few posts: the pinned and active
/// cards, no "Older posts", and the quiet `Archive` "Show archived posts" at the end in
/// `--text-tertiary`; the "Sort & view" pill names no filter.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_active_show_archived_matches_golden() {
    let (app, local) = forum_trimmed(
        common::IDEAS,
        flaxative_core::chat::ArchivedFilter::Active,
        2,
        None,
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_active_show_archived", &image, DEFAULT_TOLERANCE);
}

/// #780: "ideas" under "All" as a list: the pill reads "Sort & view (All)", the pinned card,
/// then "Older posts" and the archived cards, each with `Archive` "Archived" at the end of
/// its footer and a quieter title.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_all_archived_list_matches_golden() {
    let (app, local) = forum_trimmed(
        common::IDEAS,
        flaxative_core::chat::ArchivedFilter::All,
        0,
        None,
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_all_archived_list", &image, DEFAULT_TOLERANCE);
}

/// #780: the same as gallery cards, 1024 px high so the archived cards' footers are on
/// screen: the archived cards marked in the gallery too.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_all_archived_gallery_matches_golden() {
    let (app, local) = forum_trimmed(
        common::IDEAS,
        flaxative_core::chat::ArchivedFilter::All,
        0,
        Some(fluxer_proto::ForumLayout::Grid),
    );
    let image = render(view(&app, &local), (1280, 1024));
    assert_matches_golden("forum_all_archived_gallery", &image, DEFAULT_TOLERANCE);
}

/// A forum without posts: `ChatsTeardrop`, "There are no posts yet" and "Be the first to
/// start a conversation here." (`ForumEmptyState`). Under the default "Active" filter (#780)
/// it says "There are no active posts" with its hint, then "Show archived posts".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_empty_matches_golden() {
    let mut app = common::textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    let effects = app.apply(CoreEvent::User(UserAction::SelectChannel(common::IDEAS)));
    for effect in effects {
        if let flaxative_core::Effect::Api {
            req: flaxative_core::ApiRequest::SearchThreads { channel_id, query },
            ..
        } = effect
        {
            let response = serde_json::from_value(
                json!({"threads": [], "members": [], "has_more": false, "total_results": 0}),
            )
            .expect("a search answer");
            app.apply(CoreEvent::Api(ApiResult::ThreadSearch {
                channel_id,
                query,
                response,
            }));
        }
    }
    let local = local_with_emoji(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_empty", &image, DEFAULT_TOLERANCE);
}

/// "Keyboard shortcut to jump to unread" clicked: the forum list stays on the left with the
/// card selected, the post opens in the side panel with the post header (its name, "..." and
/// X: no `Chats`, members or full view), its starter followed by "React to post",
/// "Following" and the link button over a line, then the replies
/// (`ThreadSidePanel.tsx` `PanelHeader`, `ForumPostActions.{tsx,module.css}`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_post_panel_matches_golden() {
    let mut app = common::forum_app(common::IDEAS);
    let post = Snowflake(FORUM_SHORTCUT);
    user(&mut app, UserAction::OpenThread(post));
    let posts: Value =
        serde_json::from_str(include_str!("../../../fixtures/textchat/forum_posts.json"))
            .expect("the forum posts fixture");
    let mut items: Vec<Message> =
        serde_json::from_value(posts["messages"].clone()).expect("messages");
    items.retain(|message| message.channel_id == post);
    items.sort_by_key(|message| std::cmp::Reverse(message.id));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: post,
        before: None,
        items,
    }));
    let local = with_forum_pictures(&app, local_with_emoji(&app));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_post_panel", &image, DEFAULT_TOLERANCE);
}

/// "ideas" with the new-post composer open (Text chat 46, spec §18.2.1 "Create"): titled,
/// the body typed, "Feature" chosen; the bar with attach, emoji, "Add tags" and the tag,
/// preview and "Post" (`ForumPostComposer.tsx`, `.composerCard`, `.composerBar`).
fn forum_composer_screen() -> (App, Local) {
    let mut app = common::forum_app(common::IDEAS);
    user(
        &mut app,
        UserAction::Forum(flaxative_core::chat::ForumAction::OpenComposer {
            title: Some("Dark mode for the post cards".to_owned()),
        }),
    );
    user(
        &mut app,
        UserAction::Forum(flaxative_core::chat::ForumAction::ComposerTags(vec![
            Snowflake(1_554_245_923_565_994_002),
        ])),
    );
    let text = "The cards are hard to read at night. Could they follow the **dark** theme?";
    user(
        &mut app,
        UserAction::ComposerEdited {
            channel_id: common::IDEAS,
            text: text.to_owned(),
            cursor: text.len(),
        },
    );
    let mut local = with_forum_pictures(&app, local_with_emoji(&app));
    local.account.forum.sync(&app, now_unix());
    (app, local)
}

/// The new-post composer of "ideas" in place of the search card.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_composer_matches_golden() {
    let (app, local) = forum_composer_screen();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_composer", &image, DEFAULT_TOLERANCE);
}

/// "Add tags" open above its button: every tag of "ideas" ("Feature" chosen; the moderated
/// "Announcement" usable, as Charlie moderates) and "You can pick up to 5 tags."
/// (`ForumTagPopoutContent`, `.tagPopout`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forum_composer_tags_matches_golden() {
    let (app, mut local) = forum_composer_screen();
    local.account.forum.composer.tags_open = Some(iced::Rectangle::new(
        iced::Point::new(FORUM_TAGS_BUTTON.0, FORUM_TAGS_BUTTON.1),
        iced::Size::new(96.0, 34.0),
    ));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("forum_composer_tags", &image, DEFAULT_TOLERANCE);
}

/// Where "Add tags" is in [`forum_composer_screen`], in window coordinates.
const FORUM_TAGS_BUTTON: (f32, f32) = (500.0, 245.0);

/// The media channel "gallery" composing a post without a picture: the body's placeholder
/// "Add a description (optional)", "Post" disabled and, after a try, "Attach an image or a
/// video to post in a media channel." (spec §18.2.2).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_composer_matches_golden() {
    let mut app = common::forum_app(common::GALLERY);
    user(
        &mut app,
        UserAction::Forum(flaxative_core::chat::ForumAction::OpenComposer {
            title: Some("Sunset from the roof".to_owned()),
        }),
    );
    user(
        &mut app,
        UserAction::Forum(flaxative_core::chat::ForumAction::SubmitPost),
    );
    let mut local = with_forum_pictures(&app, local_with_emoji(&app));
    local.account.forum.sync(&app, now_unix());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("media_composer", &image, DEFAULT_TOLERANCE);
}

/// "Sunset over the lake" of the media channel "gallery": a picture.
const MEDIA_SUNSET: u64 = 1_554_110_078_016_028_732;

/// "gallery" (`HIDE_MEDIA_DOWNLOAD_OPTIONS`) with "Sunset over the lake" open in the side
/// panel, its messages loaded from `fixtures/textchat/media_posts.json` and the pictures of
/// its starter drawn as the devserver draws attachments (Text chat 47).
fn media_post_screen() -> (App, Local) {
    use flaxative_ui::images::LoadedImage;
    use flaxative_ui::widgets::message_content::{MediaPolicy, attachments};

    let mut app = common::forum_app(common::GALLERY);
    let post = Snowflake(MEDIA_SUNSET);
    user(&mut app, UserAction::OpenThread(post));
    let posts: Value =
        serde_json::from_str(include_str!("../../../fixtures/textchat/media_posts.json"))
            .expect("the media posts fixture");
    let mut items: Vec<Message> =
        serde_json::from_value(posts["messages"].clone()).expect("messages");
    items.retain(|message| message.channel_id == post);
    items.sort_by_key(|message| std::cmp::Reverse(message.id));
    let revealed = std::collections::HashSet::new();
    let ctx = attachments::Ctx {
        revealed: &revealed,
        now_unix: 0,
        policy: MediaPolicy::default(),
    };
    let mut local = with_forum_pictures(&app, local_with_emoji(&app));
    for message in &items {
        let (still, _) = attachments::wanted(&attachments::model(&app, message, &ctx), false);
        for url in still {
            let picture = fluxer_devserver::images::picture(url.path(), 480, 360);
            local.media.images.insert(url, LoadedImage::Still(picture));
        }
    }
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: post,
        before: None,
        items,
    }));
    (app, local)
}

/// The media channel "gallery" with a post open (Text chat 47, spec §18.2.2): the forum view
/// as a gallery (no "View as"), the cards' pictures, `Play` over the videos, the post in the
/// side panel with its starter's picture and `ForumPostActions` (`ForumChannelView.tsx`,
/// `ForumChannelUtils.ts` `isMediaChannel`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_channel_matches_golden() {
    let (app, local) = media_post_screen();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("media_channel", &image, DEFAULT_TOLERANCE);
}

/// The starter's picture of "Sunset over the lake" in the lightbox: "gallery" has
/// `HIDE_MEDIA_DOWNLOAD_OPTIONS`, so the toolbar has no Download, Open in browser or Copy
/// link (`MediaViewerModal.tsx` `downloadHidden`, `MediaDownloadPolicy.ts`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_post_no_downloads_matches_golden() {
    use flaxative_ui::screens::main::media_viewer;

    let (mut app, mut local) = media_post_screen();
    let post = Snowflake(MEDIA_SUNSET);
    app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: post,
        message_id: post,
        index: 0,
    }));
    let viewer =
        media_viewer::model(&app, media_viewer::channel_policy(&app)).expect("the lightbox");
    assert!(!viewer.downloads);
    let url = media_viewer::picture_url(&viewer).expect("a URL");
    let picture = fluxer_devserver::images::picture(url.path(), 1200, 800);
    local
        .media
        .images
        .insert(url, flaxative_ui::images::LoadedImage::Still(picture));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("media_post_no_downloads", &image, DEFAULT_TOLERANCE);
}

/// #releases, the textchat scenario's announcement channel (Text chat 48).
const TC_RELEASES: Snowflake = Snowflake(1_554_245_923_565_993_990);
/// The user's newest message in #releases, not published yet.
const TC_RELEASE_MINE: Snowflake = Snowflake(1_554_249_000_000_000_402);

/// [`textchat_scenario`] with #releases open: a published release note of the user's, one of
/// Ada's, then the user's newest, unpublished one (spec §18.6).
fn releases_scenario() -> App {
    let mut app = textchat_scenario();
    let ready: Value = serde_json::from_str(TEXTCHAT_READY).expect("the textchat READY");
    let author = |name: &str| {
        ready["d"]["users"]
            .as_array()
            .expect("READY's users")
            .iter()
            .find(|user| user["username"] == name)
            .cloned()
            .expect("a READY user")
    };
    user(&mut app, UserAction::SelectChannel(TC_RELEASES));
    let texts = [
        (
            "charlie",
            "2026-11-11T13:40:00Z",
            "**0.4.0** is out: threads, forums and the new composer.",
            1,
        ),
        (
            "ada",
            "2026-11-11T13:48:00Z",
            "The changelog is in the docs.",
            1,
        ),
        (
            "charlie",
            "2026-11-11T13:58:00Z",
            "**0.4.1** is out: the gateway reconnect fix.",
            0,
        ),
    ];
    let history: Vec<Message> = (0u64..)
        .zip(texts)
        .map(|(n, (name, timestamp, content, flags))| {
            serde_json::from_value(json!({
                "id": (1_554_249_000_000_000_400 + n).to_string(),
                "channel_id": TC_RELEASES.to_string(),
                "author": author(name),
                "type": 0,
                "flags": flags,
                "content": content,
                "timestamp": timestamp,
            }))
            .expect("a message")
        })
        .collect();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TC_RELEASES,
        before: None,
        items: history.into_iter().rev().collect(),
    }));
    app
}

/// The header's update button (Text chat 73, update §6.1): the green `DownloadSimple`
/// between the search bar and the inbox (`ChannelHeader.tsx:1152`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn update_button_available_matches_golden() {
    let app = update_available();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("update_button_available", &image, DEFAULT_TOLERANCE);
}

/// The button clicked: the download runs, `ArrowClockwise` spinning (drawn at the start of
/// its turn), the button disabled.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn update_button_downloading_matches_golden() {
    use flaxative_core::update::{UpdateAction, UpdateEvent};

    let mut app = update_available();
    user(&mut app, UserAction::Update(UpdateAction::ButtonClicked));
    app.apply(CoreEvent::Update(UpdateEvent::Progress {
        received: 42,
        total: 100,
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("update_button_downloading", &image, DEFAULT_TOLERANCE);
}

/// The download the user started failed: the button in `--status-danger`.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn update_button_error_matches_golden() {
    use flaxative_core::update::{UpdateAction, UpdateError, UpdateEvent};

    let mut app = update_available();
    user(&mut app, UserAction::Update(UpdateAction::ButtonClicked));
    app.apply(CoreEvent::Update(UpdateEvent::Downloaded(Err(
        UpdateError::Download("the connection dropped".to_owned()),
    ))));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("update_button_error", &image, DEFAULT_TOLERANCE);
}

/// Advanced → "Updates" (update §6.2) with the update available: the version line, the
/// install location (a Velopack install's `current` folder) with "Open folder" (#614), the
/// channel dropdown, "Check for updates" with the status line, the install-on-quit switch;
/// the navigation with the client info footer.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_updates_section_matches_golden() {
    let app = update_available();
    let image = render_updates_section(app);
    assert_matches_golden("settings_updates_section", &image, DEFAULT_TOLERANCE);
}

/// The Updates section of `app` alone next to the settings navigation, as
/// `settings_updates_section` draws it.
fn render_updates_section(mut app: App) -> image::RgbaImage {
    use flaxative_ui::screens::settings::{
        self, Message as SettingsMessage, advanced, client_info,
    };
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row};
    use iced::{Fill, Padding};

    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AdvancedSettings)),
    );
    let model = settings::model(&app);
    let section = advanced::updates_view(&flaxative_core::selectors::update_settings(&app));
    let page = container(container(section).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let footer = client_info::model(&app).map(|line| client_info::view(&line, false));
    let view: flaxative_ui::Element<'_, SettingsMessage> =
        row![settings::nav::view_with_footer(&model.nav, footer), page].into();
    render(view.map(flaxative_ui::UiMessage::Settings), SIZE)
}

/// Advanced → "Updates" with 2026.1113.412 offered to 2026.1101.7 and its changelog unfolded
/// ("Show all changes" clicked): "What's new" under "Check for updates", the highlight of
/// 2026.1113.412 first (semibold), then the fixes of both versions, then the other line; each
/// issue number a link at the line's end; "Show fewer changes".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_updates_whats_new_matches_golden() {
    use flaxative_core::update::UpdateAction;
    let mut app = update_checked(
        "2026.1101.7",
        include_bytes!("../../../fixtures/update/nightly_changelog.json"),
    );
    user(
        &mut app,
        UserAction::Update(UpdateAction::ShowAllChanges(true)),
    );
    let image = render_updates_section(app);
    assert_matches_golden("settings_updates_whats_new", &image, DEFAULT_TOLERANCE);
}

/// Advanced → "Updates" up to date on 2026.1113.412 with "What's new in 2026.1113.412" opened:
/// that version's three lines.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_updates_up_to_date_whats_new_matches_golden() {
    use flaxative_core::update::UpdateAction;
    let mut app = update_checked(
        "2026.1113.412",
        include_bytes!("../../../fixtures/update/nightly_changelog.json"),
    );
    user(
        &mut app,
        UserAction::Update(UpdateAction::ShowAllChanges(true)),
    );
    let image = render_updates_section(app);
    assert_matches_golden(
        "settings_updates_up_to_date_whats_new",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The settings sidebar's client info footer (`ClientInfo.tsx`) after a click: "Copied"
/// in place of the build line's hint.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_client_info_footer_matches_golden() {
    let mut app = update_available();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let mut local = local_for(&app);
    local.settings.client_info_copied = true;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_client_info_footer", &image, DEFAULT_TOLERANCE);
}

/// #releases with the pointer on the user's newest message (Text chat 48): its hover bar with
/// "Publish" after Forward (`MessageActionBar.tsx:640-652`), the publish nudge under it, the
/// header's "Follow" after the channel's name.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn announcement_publish_matches_golden() {
    use flaxative_ui::screens::main::media::Hovered;

    let app = releases_scenario();
    let mut local = local_for(&app);
    local.media.hover(Hovered::Message(TC_RELEASE_MINE));
    let local = with_stand_ins(&app, local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("announcement_publish", &image, DEFAULT_TOLERANCE);
}

/// #releases at rest (Text chat 48): "Not sent to followers yet." with "Publish", the dismiss
/// X and "Don't show again" under the user's newest message (`CrosspostPublishNudge`), none
/// under the published one.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn announcement_nudge_matches_golden() {
    let app = releases_scenario();
    let local = with_stand_ins(&app, local_for(&app));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("announcement_nudge", &image, DEFAULT_TOLERANCE);
}

/// "Follow this channel" for #releases (Text chat 48): the banner with Forked and the
/// channel's chip, the title and its line, Forked chosen as the community and the channel
/// picker open on its text channels, the hint, Cancel and the disabled "Follow"
/// (`ChannelFollowModal.{tsx,module.css}`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn follow_modal_matches_golden() {
    use flaxative_ui::screens::main::announcements::{self, follow};

    let app = releases_scenario();
    let mut local = local_for(&app);
    let state = &mut local.account.messages.announcements;
    for message in [
        announcements::Message::OpenFollow(TC_RELEASES),
        announcements::Message::Follow(follow::Message::PickGuild(common::GUILD)),
        announcements::Message::Follow(follow::Message::TogglePicker(follow::Picker::Channel)),
    ] {
        let _ = announcements::update(state, message, &app, false);
    }
    let local = with_stand_ins(&app, local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("follow_modal", &image, DEFAULT_TOLERANCE);
}

/// A crossposted copy in #general from Fluxer HQ (Text chat 48): its author with the
/// "Community" badge, no reply line, and its community card open beside the author with the
/// fetched name, description, counts and "Join community" (`UserMessage.tsx:527-531`,
/// `CrosspostCommunityCard.{tsx,module.css}`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn crosspost_copy_matches_golden() {
    use flaxative_ui::screens::main::announcements;

    const CROSSPOST_SOURCE: &str = include_str!("../../../fixtures/rest/crosspost_source.json");
    let copy = Snowflake(1_554_249_000_000_000_500);
    let mut app = textchat_scenario();
    let message: Message = serde_json::from_value(json!({
        "id": copy.to_string(),
        "channel_id": TC_GENERAL.to_string(),
        "author": {
            "id": "1554300000000000099",
            "username": "Fluxer HQ #announcements",
            "discriminator": "0000",
            "avatar": null,
        },
        "webhook_id": "1554300000000000099",
        "type": 0,
        "flags": 2,
        "content": "**Fluxer 2.0** is out. Read the release notes on the blog.",
        "timestamp": "2026-11-11T13:59:00Z",
        "message_reference": {
            "channel_id": "1569950000000000901",
            "guild_id": "1569950000000000900",
            "message_id": "1569950000000000902",
            "type": 0,
        },
    }))
    .expect("a message");
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::MessageCreate(Box::new(message)),
    ));
    app.apply(CoreEvent::Api(ApiResult::CrosspostSource {
        channel_id: TC_GENERAL,
        message_id: copy,
        source: serde_json::from_str(CROSSPOST_SOURCE).expect("crosspost_source fixture"),
    }));
    let mut local = local_for(&app);
    let _ = announcements::update(
        &mut local.account.messages.announcements,
        announcements::Message::OpenCard {
            channel_id: TC_GENERAL,
            message_id: copy,
            bounds: iced::Rectangle::new(
                iced::Point::new(460.0, 588.0),
                iced::Size::new(270.0, 22.0),
            ),
        },
        &app,
        false,
    );
    let local = with_stand_ins(&app, local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("crosspost_copy", &image, DEFAULT_TOLERANCE);
}

const SHOWCASE_VIDEO: u64 = 1_554_253_271_554_588_672;
const SHOWCASE_EMBEDS: u64 = 1_554_254_278_187_548_672;

/// The showcase's video attachment with its player open in the store, reported open (3:20
/// long, at 1:05) and paused, and frame 42 of a 1280x720 test pattern on its `FrameBus` key
/// (Text chat 67).
fn with_video_player(
    paused: bool,
) -> (
    App,
    Local,
    flaxative_core::chat::video::PlayerId,
    flaxative_core::chat::video::VideoTarget,
) {
    use flaxative_core::chat::video::{MediaEvent, VideoTarget};
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;

    let (mut app, mut local) = with_showcase(&[SHOWCASE_VIDEO]);
    let attachment_id = app.messages.by_channel[&GENERAL].items[&Snowflake(SHOWCASE_VIDEO)]
        .message
        .attachments[0]
        .id;
    let target = VideoTarget::Attachment {
        message_id: Snowflake(SHOWCASE_VIDEO),
        attachment_id,
    };
    user(&mut app, UserAction::PlayVideo(target));
    let id = app.chat.video.find(&target).expect("the player").id;
    app.apply(CoreEvent::Media(MediaEvent::Opened {
        id,
        duration: Some(Duration::from_secs(200)),
        width: 1280,
        height: 720,
        has_audio: true,
    }));
    app.apply(CoreEvent::Media(MediaEvent::Position {
        id,
        position: Duration::from_secs(65),
    }));
    if paused {
        user(&mut app, UserAction::PauseVideo(id));
    }
    local.media.videos.sync(&app);
    local.media.frames.publish(
        VideoKey::Media { id: id.0 },
        TestPattern::new(1280, 720).frame(42),
    );
    (app, local, id, target)
}

/// A video attachment inline, paused at 1:05 of 3:20: the test pattern fitted in the
/// 550 px box, the control bar under the progress bar (a quarter played): play, the speaker,
/// "1:05 / 3:20", "1x" and "Enter fullscreen" (`VideoPlayer.module.css`; Text chat 67).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn video_player_inline_paused_matches_golden() {
    let (app, local, _, _) = with_video_player(true);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("video_player_inline_paused", &image, DEFAULT_TOLERANCE);
}

/// The same video playing with the pointer just over it: the controls shown with the pause
/// button, the volume slider open over the speaker and the time tooltip over the progress
/// bar at 1:40.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn video_player_controls_visible_matches_golden() {
    use flaxative_ui::widgets::video_player::Message as Video;

    let (app, mut local, id, _) = with_video_player(false);
    for message in [
        Video::Pointer { id, inside: true },
        Video::VolumeOpen { id, open: true },
        Video::SeekHover {
            id,
            hover: Some((275.0, Duration::from_secs(100))),
        },
    ] {
        local.media.videos.update(message, &app);
    }
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("video_player_controls_visible", &image, DEFAULT_TOLERANCE);
}

/// The Tenor GIFV of the showcase's embeds playing: its player's frames (frame 7 of the test
/// pattern) in the embed's box with the "GIF" indicator, no controls (`EmbedGifv.tsx`,
/// `GifIndicator.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn gifv_embed_playing_matches_golden() {
    use flaxative_core::chat::video::{MediaEvent, VideoTarget};
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;

    let (mut app, local) = with_showcase(&[SHOWCASE_EMBEDS]);
    user(&mut app, UserAction::WindowFocus(true));
    let target = VideoTarget::Embed {
        message_id: Snowflake(SHOWCASE_EMBEDS),
        embed_index: 3,
    };
    user(
        &mut app,
        UserAction::GifvView {
            target,
            url: "https://fluxer.forked.io/media/external/party.mp4".to_owned(),
            visible: true,
            hovered: false,
        },
    );
    let id = app.chat.video.find(&target).expect("the GIFV player").id;
    app.apply(CoreEvent::Media(MediaEvent::Opened {
        id,
        duration: Some(Duration::from_secs(2)),
        width: 498,
        height: 280,
        has_audio: false,
    }));
    local.media.frames.publish(
        VideoKey::Media { id: id.0 },
        TestPattern::new(498, 280).frame(7),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("gifv_embed_playing", &image, DEFAULT_TOLERANCE);
}

/// The lightbox on the video: the player filling the viewer (frame 42 of the test pattern)
/// with its controls, no zoom or rotation in the toolbar (`MediaViewerModal.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_viewer_video_matches_golden() {
    use flaxative_core::chat::video::{MediaEvent, VideoTarget};
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;

    let (mut app, mut local) = with_showcase(&[SHOWCASE_VIDEO]);
    user(
        &mut app,
        UserAction::OpenMedia {
            channel_id: GENERAL,
            message_id: Snowflake(SHOWCASE_VIDEO),
            index: 0,
        },
    );
    let target = VideoTarget::Lightbox {
        message_id: Snowflake(SHOWCASE_VIDEO),
        index: 0,
    };
    let id = app
        .chat
        .video
        .find(&target)
        .expect("the lightbox's player")
        .id;
    app.apply(CoreEvent::Media(MediaEvent::Opened {
        id,
        duration: Some(Duration::from_secs(200)),
        width: 1280,
        height: 720,
        has_audio: true,
    }));
    user(&mut app, UserAction::PauseVideo(id));
    local.media.videos.sync(&app);
    local.media.frames.publish(
        VideoKey::Media { id: id.0 },
        TestPattern::new(1280, 720).frame(42),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("media_viewer_video", &image, DEFAULT_TOLERANCE);
}

// Daily use 29: the channel, category and guild menus (spec §3.2 (a)–(d)).

const DAILYUSE_READY: &str = include_str!("../../../fixtures/gateway/dailyuse_ready.json");
/// The category "Lobby" of "Forked" in the `dailyuse` READY.
const DU_LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);

/// The `dailyuse` scenario's READY (`fixtures/scenarios/dailyuse.toml`), logged in, in
/// #general of "Forked" with the text chat history.
fn dailyuse_scenario() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    let mut ready: Value = serde_json::from_str(DAILYUSE_READY).expect("the dailyuse READY");
    ready["t"] = json!("READY");
    app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

/// The `dailyuse` scenario with the menu of `target` open at `at`, and with `submenu` open.
fn menu_screen(
    target: flaxative_ui::screens::main::menus::Target,
    at: iced::Point,
    submenu: Option<&str>,
) -> image::RgbaImage {
    use flaxative_ui::screens::main::{self, menus};

    let app = dailyuse_scenario();
    let mut local = local_for(&app);
    let _ = main::update(
        &mut local,
        main::Message::Menus(menus::Message::Open {
            target,
            position: at,
        }),
        &app,
    );
    if let Some(label) = submenu {
        let row = menus::model(&app, target)
            .flatten()
            .iter()
            .position(
                |row| matches!(row, flaxative_core::menus::MenuRow::Item(item) if item.label == label),
            )
            .expect("the submenu's row");
        let _ = main::update(
            &mut local,
            main::Message::Menus(menus::Message::Submenu(Some(row))),
            &app,
        );
    }
    render(view(&app, &local), SIZE)
}

/// #general's menu, right-pressed on its row (`AM/ChannelContextMenu.tsx`,
/// `ChannelMenuData.tsx:429-632`): "Mark as read", "Invite people", "Copy channel link", "Mute channel ▸",
/// "Notification settings", "Copy channel ID", with the original's icons.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_menu_matches_golden() {
    use flaxative_ui::screens::main::menus::Target;
    let image = menu_screen(
        Target::Channel(GENERAL),
        iced::Point::new(200.0, 250.0),
        None,
    );
    assert_matches_golden("channel_menu", &image, DEFAULT_TOLERANCE);
}

/// The same with "Mute channel" hovered: its nine durations 10 px past the row
/// (`MuteTargetMenuItem.tsx`, `TimeWindowPresets.ts:82-139`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_menu_mute_submenu_matches_golden() {
    use flaxative_ui::screens::main::menus::Target;
    let image = menu_screen(
        Target::Channel(GENERAL),
        iced::Point::new(200.0, 250.0),
        Some("Mute channel"),
    );
    assert_matches_golden("channel_menu_mute_submenu", &image, DEFAULT_TOLERANCE);
}

/// The category "Lobby"'s menu (`AM/CategoryContextMenu.tsx`, `CategoryMenuData.tsx:263-339`):
/// "Mark as read", "Collapse category", "Collapse all categories", "Copy category ID",
/// "Mute category ▸".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn category_menu_matches_golden() {
    use flaxative_ui::screens::main::menus::Target;
    let image = menu_screen(
        Target::Category(DU_LOBBY),
        iced::Point::new(140.0, 216.0),
        None,
    );
    assert_matches_golden("category_menu", &image, DEFAULT_TOLERANCE);
}

/// "Forked"'s menu from the guild rail (`AM/GuildContextMenu.tsx`,
/// `GuildMenuData.tsx:314-497`): "Mark as read", "Invite members", "Notification settings",
/// "Edit community profile" (Community profiles 7), the "Hide muted channels" checkbox, "Leave community", "Copy community ID",
/// "Mute community ▸".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_menu_matches_golden() {
    use flaxative_ui::screens::main::menus::Target;
    let image = menu_screen(
        Target::Guild(common::GUILD),
        iced::Point::new(40.0, 92.0),
        None,
    );
    assert_matches_golden("guild_menu", &image, DEFAULT_TOLERANCE);
}

// Daily use 30: the "Notification settings" modal and the muted look (spec §3.4).

/// The `dailyuse` scenario with its clock at 11:50 UTC on its day, before READY: the
/// 15-minute mute of "Quiet corner" (until 12:02) still runs.
fn dailyuse_scenario_muted() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    // The login starts a new store: its clock is set after it.
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-14T11:50:00.000Z".parse().expect("timestamp"),
        ));
    let mut ready: Value = serde_json::from_str(DAILYUSE_READY).expect("the dailyuse READY");
    ready["t"] = json!("READY");
    app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

/// "Forked"'s "Notification settings" (`GuildNotificationSettingsModal.tsx`,
/// `GuildNotificationSettingsModal.module.css`, `Modal.module.css` `.root.medium`): the mute
/// switch with its description, the three levels, the suppress switches, mobile push, the
/// overrides picker and the table of "Quiet corner", "Archive", "releases" and "gallery".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn notification_settings_modal_matches_golden() {
    let (app, local) = notification_settings_modal_scene();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("notification_settings_modal", &image, DEFAULT_TOLERANCE);
}

/// The scene of `notification_settings_modal_matches_golden`, also drawn in the light theme.
fn notification_settings_modal_scene() -> (App, Local) {
    use flaxative_ui::screens::main::{self, menus};

    let app = dailyuse_scenario_muted();
    let mut local = local_for(&app);
    let target = menus::Target::Guild(common::GUILD);
    let _ = main::update(
        &mut local,
        main::Message::Menus(menus::Message::Open {
            target,
            position: iced::Point::new(40.0, 92.0),
        }),
        &app,
    );
    let row = menus::model(&app, target)
        .flatten()
        .iter()
        .position(|row| {
            matches!(row, flaxative_core::menus::MenuRow::Item(item) if item.label == "Notification settings")
        })
        .expect("the row");
    let _ = main::update(
        &mut local,
        main::Message::Menus(menus::Message::Pick(row)),
        &app,
    );
    (app, local)
}

/// The sidebar of "Forked" with "releases" muted and "Quiet corner" muted for 15 minutes:
/// both at half opacity (`ChannelItem.module.css:272` `.channelItemMutedState`);
/// "off-topic", muted only through its category, as before.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sidebar_muted_channels_matches_golden() {
    let app = dailyuse_scenario_muted();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("sidebar_muted_channels", &image, DEFAULT_TOLERANCE);
}

/// The friends page of the devserver `dailyuse` scenario (Daily use 33;
/// `DMFriendsView.{tsx,module.css}`, `FriendListItem.module.css`): the DMs selected with no
/// DM open, "Friends" selected in the DM list, the Online tab with ada (idle), the Pending
/// tab's badge for hedy's request.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn friends_online_matches_golden() {
    let app = common::dailyuse_app();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("friends_online", &image, DEFAULT_TOLERANCE);
}

/// The same on the Pending tab: "Incoming friend requests — 1" (hedy, Accept and Ignore),
/// "Outgoing friend requests — 1" (nova, Cancel).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn friends_pending_matches_golden() {
    let mut app = common::dailyuse_app();
    user(
        &mut app,
        UserAction::OpenFriends(flaxative_core::FriendsTab::Pending),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("friends_pending", &image, DEFAULT_TOLERANCE);
}

/// The "Add friend" tab (`AddFriendView.tsx`, `AddFriendForm.tsx`) after "nobody#12" was
/// sent: the field keeps it, with "No user found with that username." under it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn friends_add_matches_golden() {
    let mut app = common::dailyuse_app();
    user(
        &mut app,
        UserAction::OpenFriends(flaxative_core::FriendsTab::AddFriend),
    );
    user(
        &mut app,
        UserAction::Friend {
            action: flaxative_core::FriendAction::SendByTag("nobody#12".to_owned()),
            surface: flaxative_core::FriendSurface::FriendsRow,
            confirmed: false,
        },
    );
    let mut local = local_for(&app);
    local.account.friends.input = "nobody#12".to_owned();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("friends_add", &image, DEFAULT_TOLERANCE);
}

/// An empty list (`EmptyStateView.tsx`): the All tab searched for a name nobody has, "No
/// friends match that search".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn friends_empty_matches_golden() {
    let mut app = common::dailyuse_app();
    user(
        &mut app,
        UserAction::OpenFriends(flaxative_core::FriendsTab::All),
    );
    user(&mut app, UserAction::FriendsSearch("zelda".to_owned()));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("friends_empty", &image, DEFAULT_TOLERANCE);
}

/// Settings → "Blocked users" (`BlockedUsersTab.{tsx,module.css}`): mallory's card with
/// Unblock and the more button.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn blocked_users_matches_golden() {
    let mut app = common::dailyuse_app();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::BlockedUsers)),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("blocked_users", &image, DEFAULT_TOLERANCE);
}

/// "Leave group" (`LeaveConfirmModal.tsx`, `useLeaveGroup.tsx`) from the DM list's X on
/// "Weekend plans": the question, "Leave silently" off, Cancel and the red "Leave group"
/// (no "Delete my messages", spec §13).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn leave_group_confirm_matches_golden() {
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectChannel(common::GROUP_DM));
    user(
        &mut app,
        UserAction::LeaveGroup {
            channel_id: common::GROUP_DM,
            silent: false,
            confirmed: false,
        },
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("leave_group_confirm", &image, DEFAULT_TOLERANCE);
}

// Daily use 34b: "Create or join a community" and the invite modal (spec §3.6).

/// The rail's add button pressed: "Add a community" on its landing view
/// (`AddGuildModal.{tsx,module.css}`, `add_guild_modal/LandingView.tsx`, `Modal.module.css`
/// `.root.small`): the description, the "Create community" and "Join community" tiles, and
/// the wide "Import Discord template" tile under them (#1533).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_guild_landing_matches_golden() {
    use flaxative_ui::screens::main::{self, modals::add_guild};

    let mut app = dailyuse_scenario();
    let mut local = local_for(&app);
    for action in main::update(
        &mut local,
        main::Message::AddGuild(add_guild::Message::Open),
        &app,
    ) {
        user(&mut app, action);
    }
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("add_guild_landing", &image, DEFAULT_TOLERANCE);
}

/// "Create a community" with "Book club" typed (`GuildCreateForm.tsx`,
/// `GuildCreateShared.tsx`): the description, "Community icon" with the 80 px round
/// placeholder showing the acronym and "Upload icon", "Community name", Back and
/// "Create community".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_guild_create_matches_golden() {
    use flaxative_core::{AddGuildAction, AddGuildStep};

    let mut app = dailyuse_scenario();
    user(
        &mut app,
        UserAction::AddGuild(AddGuildAction::Open(AddGuildStep::Create)),
    );
    user(
        &mut app,
        UserAction::AddGuild(AddGuildAction::SetName("Book club".to_owned())),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("add_guild_create", &image, DEFAULT_TOLERANCE);
}

// #1533: importing a Discord template.

const STUDY_GROUP_TEMPLATE: &str = include_str!("../../../fixtures/templates/study_group.json");

/// The `dailyuse` scenario with "Import Discord template" open and `link` typed.
fn template_import(link: &str) -> App {
    use flaxative_core::{AddGuildAction, AddGuildStep};

    let mut app = dailyuse_scenario();
    user(
        &mut app,
        UserAction::AddGuild(AddGuildAction::Open(AddGuildStep::Import)),
    );
    user(
        &mut app,
        UserAction::AddGuild(AddGuildAction::SetTemplateLink(link.to_owned())),
    );
    app
}

/// [`template_import`] with the demo template looked up and answered: the preview.
fn template_preview() -> App {
    use flaxative_core::AddGuildAction;
    use fluxer_proto::models::{TemplateCode, TemplateDocument};

    let mut app = template_import("https://discord.new/flaxdemo");
    user(
        &mut app,
        UserAction::AddGuild(AddGuildAction::FetchTemplate),
    );
    app.apply(CoreEvent::Api(ApiResult::TemplateFetched {
        code: TemplateCode::new("flaxdemo").expect("code"),
        outcome: Ok(Box::new(
            TemplateDocument::parse(STUDY_GROUP_TEMPLATE.as_bytes()).expect("the fixture"),
        )),
    }));
    app
}

/// "Import a template", the link view with a link that is not a template's and "Next"
/// pressed: the description, "Template link" with the refusal under it ("Enter a valid
/// Discord template URL or code."), the note on what "Next" sends, Back and Next.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_guild_template_link_matches_golden() {
    use flaxative_core::AddGuildAction;

    let mut app = template_import("https://example.com/flaxdemo");
    user(
        &mut app,
        UserAction::AddGuild(AddGuildAction::FetchTemplate),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("add_guild_template_link", &image, DEFAULT_TOLERANCE);
}

/// The paste fallback after the lookup could not reach the host: "Couldn't load the template
/// automatically…", "Open template document", "Template JSON" with "Paste from clipboard",
/// Back.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_guild_template_paste_matches_golden() {
    use flaxative_core::AddGuildAction;
    use fluxer_proto::models::{TemplateCode, TemplateFetchError};

    let mut app = template_import("flaxdemo");
    user(
        &mut app,
        UserAction::AddGuild(AddGuildAction::FetchTemplate),
    );
    app.apply(CoreEvent::Api(ApiResult::TemplateFetched {
        code: TemplateCode::new("flaxdemo").expect("code"),
        outcome: Err(TemplateFetchError::Network),
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("add_guild_template_paste", &image, DEFAULT_TOLERANCE);
}

/// The preview of `fixtures/templates/study_group.json`: "TEMPLATE", its name and counts,
/// the scrolled box with the channels as a channel list shows them (categories in capitals,
/// their channels in, the glyph of each type, Staff and #mod-log locked), then the roles with
/// their colour dots and "Left out"; the icon beside "Community name" (the source's name) and
/// its button; Back and "Create community".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_guild_template_preview_matches_golden() {
    let app = template_preview();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("add_guild_template_preview", &image, DEFAULT_TOLERANCE);
}

/// The preview of the devserver's `flaxdanger` template: above the list, the warning in the
/// theme's warning colour ("Everyone who joins will have: Administrator, Manage roles, Ban
/// members"), "Remove these from @everyone" ticked, "Roles with Administrator: Moderator";
/// the list shorter, the footer on screen.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_guild_template_powers_matches_golden() {
    use flaxative_core::AddGuildAction;
    use fluxer_proto::models::{TemplateCode, TemplateDocument};

    let mut app = template_import("https://discord.new/flaxdanger");
    user(
        &mut app,
        UserAction::AddGuild(AddGuildAction::FetchTemplate),
    );
    let document = fluxer_devserver::dangerous_template().to_string();
    app.apply(CoreEvent::Api(ApiResult::TemplateFetched {
        code: TemplateCode::new("flaxdanger").expect("code"),
        outcome: Ok(Box::new(
            TemplateDocument::parse(document.as_bytes()).expect("the template"),
        )),
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("add_guild_template_powers", &image, DEFAULT_TOLERANCE);
}

/// The same preview scrolled to its end: the roles and "Left out" (a channel of a type Fluxer
/// lacks, the stage made voice, the permissions Fluxer lacks, the member overwrite, what a
/// template never holds).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_guild_template_left_out_matches_golden() {
    use iced::{Event, Point, mouse};

    let app = template_preview();
    let local = local_for(&app);
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -3000.0 },
    });
    // The middle of the card's scrolled box.
    offscreen.event(view(&app, &local), SIZE, Point::new(640.0, 290.0), &wheel);
    let image = offscreen.render_at(view(&app, &local), SIZE, mouse::Cursor::Unavailable);
    assert_matches_golden("add_guild_template_left_out", &image, DEFAULT_TOLERANCE);
}

/// The same preview scrolled past the channels: "ROLES" with Moderator, Tutor and Member
/// highest first, each with its colour dot, and the start of "LEFT OUT".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_guild_template_roles_matches_golden() {
    use iced::{Event, Point, mouse};

    let app = template_preview();
    let local = local_for(&app);
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -236.0 },
    });
    offscreen.event(view(&app, &local), SIZE, Point::new(640.0, 290.0), &wheel);
    let image = offscreen.render_at(view(&app, &local), SIZE, mouse::Cursor::Unavailable);
    assert_matches_golden("add_guild_template_roles", &image, DEFAULT_TOLERANCE);
}

/// The preview after the server built only part of it: the outcome in the danger colour
/// ("The community was created, but not everything in the template is in it: 5 of 11
/// channels and 4 of 4 roles…") and "Go to community" in place of "Create community".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_guild_template_partial_matches_golden() {
    use flaxative_core::AddGuildAction;

    let mut app = template_preview();
    user(&mut app, UserAction::AddGuild(AddGuildAction::Create));
    let guild: fluxer_proto::Guild =
        serde_json::from_str(include_str!("../../../fixtures/rest/guild.json")).expect("guild");
    let id = guild.id;
    app.apply(CoreEvent::Api(ApiResult::GuildCreated(Box::new(guild))));
    let channels: Vec<serde_json::Value> = (0..5_u64)
        .map(|n| {
            serde_json::json!({
                "id": (id.0 + 1 + n).to_string(), "guild_id": id.0.to_string(),
                "type": 0, "name": format!("c{n}"), "position": n,
            })
        })
        .collect();
    let roles: Vec<serde_json::Value> = (0..4_u64)
        .map(|n| {
            serde_json::json!({
                "id": (id.0 + 100 + n).to_string(), "name": format!("r{n}"), "color": 0,
                "position": n, "permissions": "0", "hoist": false, "mentionable": false,
            })
        })
        .collect();
    let properties: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/rest/guild.json")).expect("guild");
    let data: fluxer_proto::GuildReadyData = serde_json::from_value(serde_json::json!({
        "id": id.0.to_string(), "properties": properties, "channels": channels, "roles": roles,
    }))
    .expect("guild create");
    app.apply(CoreEvent::Gateway(fluxer_proto::GatewayEvent::GuildCreate(
        Box::new(data),
    )));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("add_guild_template_partial", &image, DEFAULT_TOLERANCE);
}

// #663: creating channels and categories.

/// "Create channel" opened from Lobby's "+" in Forked (with `MANAGE_CHANNELS` given to the
/// user's role) with "game-night" typed (`ChannelCreateModal.{tsx,module.css}`,
/// `ChannelCreateModalUtils.ts`, `RadioGroup.module.css`): "Channel type" with Text chosen
/// and Voice, Announcement, Link, Forum and Media (Forked has threads), "Channel name" with
/// the text channel icon in the field, Cancel and "Create channel"; no "Private channel"
/// switch (later, server administration).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_create_matches_golden() {
    use flaxative_core::ChannelCreateAction;

    let mut app = dailyuse_scenario();
    common::dailyuse::grant_manage_channels(&mut app);
    user(
        &mut app,
        UserAction::ChannelCreate(ChannelCreateAction::Open {
            guild_id: common::GUILD,
            parent_id: Some(common::dailyuse::LOBBY),
        }),
    );
    user(
        &mut app,
        UserAction::ChannelCreate(ChannelCreateAction::SetName("game-night".to_owned())),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("channel_create", &image, DEFAULT_TOLERANCE);
}

/// "Create category" from Forked's guild menu with "Events" typed (`CategoryCreateModal.tsx`):
/// the title, "Name", Cancel and "Create category".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn category_create_matches_golden() {
    use flaxative_core::ChannelCreateAction;

    let mut app = dailyuse_scenario();
    common::dailyuse::grant_manage_channels(&mut app);
    user(
        &mut app,
        UserAction::ChannelCreate(ChannelCreateAction::OpenCategory {
            guild_id: common::GUILD,
        }),
    );
    user(
        &mut app,
        UserAction::ChannelCreate(ChannelCreateAction::SetName("Events".to_owned())),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("category_create", &image, DEFAULT_TOLERANCE);
}

/// #general's "Invite people" with the default invite created
/// (`fixtures/rest/invite_metadata.json`): "Invite friends to Forked", "Recipients will be
/// taken to # general", the search, ada's DM, "Weekend plans" and the other friends with
/// Invite, the link with Copy and "Your invite link expires in 7 days." with "Edit invite
/// link" (`InviteModal.{tsx,module.css}`, `RecipientList.module.css`,
/// `CopyLinkSection.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn invite_modal_matches_golden() {
    let (app, local) = invite_open();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("invite_modal", &image, DEFAULT_TOLERANCE);
}

/// The same after "Edit invite link": "Invite link settings" with "Expire after" at 7 days,
/// "Max number of uses" at No limit, "Temporary membership" off, Cancel and "Create new
/// link".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn invite_settings_matches_golden() {
    use flaxative_ui::screens::main::{self, modals::invite};

    let (app, mut local) = invite_open();
    let _ = main::update(
        &mut local,
        main::Message::Invite(invite::Message::EditLink),
        &app,
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("invite_settings", &image, DEFAULT_TOLERANCE);
}

/// The `dailyuse` scenario with #general's invite modal open and its default invite
/// created.
fn invite_open() -> (App, Local) {
    let mut app = dailyuse_scenario();
    user(
        &mut app,
        UserAction::Invite(flaxative_core::InviteAction::Create {
            channel_id: GENERAL,
        }),
    );
    app.apply(CoreEvent::Api(ApiResult::InviteCreated {
        channel_id: GENERAL,
        invite: Box::new(
            serde_json::from_str(include_str!("../../../fixtures/rest/invite_metadata.json"))
                .expect("invite metadata"),
        ),
    }));
    let local = local_for(&app);
    (app, local)
}

/// The `dailyuse` READY with Forked's #general open, `target`'s menu open at `at` (Daily use
/// 31), and the submenu of row `submenu` open.
fn with_user_menu(
    app: &App,
    target: flaxative_ui::screens::main::menus::Target,
    at: iced::Point,
    submenu: Option<usize>,
) -> Local {
    let mut local = local_for(app);
    local.account.menus.open = Some(flaxative_ui::screens::main::menus::Open {
        target,
        position: at,
        top_right: false,
        submenu,
        mark_read: None,
    });
    local
}

/// Forked's #general of the `dailyuse` scenario.
fn dailyuse_general() -> App {
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(common::GENERAL));
    app
}

/// grace's menu from her member list row (`GuildMemberContextMenu.tsx`, `ContextMenu.module.css`;
/// spec §3.2 (e)): View profile, Mention, Message, Add note, Change friend nickname; Remove
/// friend; Block; Copy user ID.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_menu_matches_golden() {
    let app = dailyuse_general();
    let target = flaxative_ui::screens::main::menus::Target::User(
        flaxative_ui::screens::main::menus::user::member(&app, Snowflake(common::GRACE)),
    );
    let local = with_user_menu(&app, target, iced::Point::new(1030.0, 150.0), None);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("member_menu", &image, DEFAULT_TOLERANCE);
}

/// The user's own menu as one of Forked's moderators, its read-only "Roles" submenu open on
/// "Moderators" (`ManageRolesMenuItem`; editing roles is not built, spec §3.2 (e)).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_menu_moderator_matches_golden() {
    let app = dailyuse_general();
    let target = flaxative_ui::screens::main::menus::Target::User(
        flaxative_ui::screens::main::menus::user::member(&app, Snowflake(common::CHARLIE)),
    );
    // View profile, Mention, the line, then "Roles".
    let local = with_user_menu(&app, target, iced::Point::new(850.0, 120.0), Some(3));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("member_menu_moderator", &image, DEFAULT_TOLERANCE);
}

/// The DM with ada's menu from the DM list (`DMContextMenu.tsx`, `DMMenuData.tsx`; spec §3.2
/// (f)): View profile, Voice call, Add note, Change friend nickname; Pin DM; Remove friend,
/// Block; Close DM; Copy user ID, Copy channel ID; Mute @Ada L.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn dm_menu_matches_golden() {
    let app = common::dailyuse_app();
    let target = flaxative_ui::screens::main::menus::dm::target(common::DM_ADA);
    let local = with_user_menu(&app, target, iced::Point::new(160.0, 150.0), None);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("dm_menu", &image, DEFAULT_TOLERANCE);
}

/// The group "Weekend plans"'s menu (`GroupDMContextMenu.tsx:108-131`): Pin group DM; Leave
/// group; Copy channel ID; Unmute Weekend plans (the scenario has it muted).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn group_dm_menu_matches_golden() {
    let app = common::dailyuse_app();
    let target = flaxative_ui::screens::main::menus::dm::target(common::GROUP_DM);
    let local = with_user_menu(&app, target, iced::Point::new(160.0, 200.0), None);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("group_dm_menu", &image, DEFAULT_TOLERANCE);
}

/// "Block" picked in linus's member menu: the generic confirm (Daily use 33;
/// `RelationshipActionUtils.tsx`): "Block user", "Block linus? They won't be able to message
/// or friend you.", the Shift tip, Cancel and the red Block.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn block_confirm_matches_golden() {
    let mut app = dailyuse_general();
    user(
        &mut app,
        UserAction::Friend {
            action: flaxative_core::FriendAction::Block(Snowflake(common::LINUS)),
            surface: flaxative_core::FriendSurface::Menu,
            confirmed: false,
        },
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("block_confirm", &image, DEFAULT_TOLERANCE);
}

/// Forked's #general with a message from ada, its report opened from the message menu and
/// answered with `fixtures/rest/report_flow_message.json` (Daily use 39).
fn report_opened() -> (App, Local) {
    let mut app = dailyuse_general();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: common::GENERAL,
        before: None,
        items: vec![common::message(
            common::NEW,
            common::ADA,
            "2026-11-11T14:02:00Z",
            "Cheap followers, best prices, DM me now!",
        )],
    }));
    user(
        &mut app,
        UserAction::Report(flaxative_core::ReportAction::Open {
            channel_id: common::GENERAL,
            message_id: Snowflake(common::NEW),
        }),
    );
    let flow = serde_json::from_str(include_str!(
        "../../../fixtures/rest/report_flow_message.json"
    ))
    .expect("report_flow_message.json");
    app.apply(CoreEvent::Api(ApiResult::ReportFlow(Box::new(flow))));
    let local = local_for(&app);
    (app, local)
}

fn report(app: &mut App, action: flaxative_core::ReportAction) {
    user(app, UserAction::Report(action));
}

/// The report's first screen (`ReportFlowModal.tsx`, `ReportFlowScreenView`,
/// `ReportFlowOptionList`): "Report message", the subtitle, ada's message in its box, the
/// four options with their carets, no footer.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn report_root_matches_golden() {
    let (app, local) = report_opened();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("report_root", &image, DEFAULT_TOLERANCE);
}

/// "Sharing someone's private details": the checklist (`ReportFlowChecklist`) with "Phone
/// number" ticked, Back and Next (enabled at `min_checked`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn report_checklist_matches_golden() {
    let (mut app, _) = report_opened();
    report(
        &mut app,
        flaxative_core::ReportAction::Choose("private_info".to_owned()),
    );
    report(
        &mut app,
        flaxative_core::ReportAction::ToggleItem("phone".to_owned()),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("report_checklist", &image, DEFAULT_TOLERANCE);
}

/// "Spam or unwanted ads": the summary (`ReportFlowSummary`): "Check your report", the
/// good-faith statement with the guidelines link, "Message you're reporting", "Your
/// answers", Back and the red "Send report".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn report_review_matches_golden() {
    let (mut app, _) = report_opened();
    report(
        &mut app,
        flaxative_core::ReportAction::Choose("spam".to_owned()),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("report_review", &image, DEFAULT_TOLERANCE);
}

/// The report sent (`ReportFlowThankYou`): "Report sent", the body, "Your options" with
/// "Block ada" and the red Block, Done.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn report_done_matches_golden() {
    let (mut app, _) = report_opened();
    report(
        &mut app,
        flaxative_core::ReportAction::Choose("spam".to_owned()),
    );
    report(&mut app, flaxative_core::ReportAction::Submit);
    app.apply(CoreEvent::Api(ApiResult::ReportSubmitted(
        fluxer_proto::models::ReportResponse {
            report_id: Snowflake(1_554_260_000_000_000_001),
            status: "pending".to_owned(),
            reported_at: "2026-11-11T14:05:00.000Z".to_owned(),
        },
    )));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("report_done", &image, DEFAULT_TOLERANCE);
}

/// The store's clock for the status goldens: Saturday 14 November 2026, 18:00 UTC (the
/// "Clear after" ends are counted from it).
fn status_clock(app: &mut App) {
    let at = OffsetDateTime::parse("2026-11-14T18:00:00Z", &Rfc3339).expect("fixed time");
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            fluxer_proto::Timestamp::from_offset_date_time(at).expect("in range"),
        ));
}

/// A `PRESENCE_UPDATE` in Forked for `user` with a custom status that does not end, shaped as
/// `fixtures/gateway/presence_update_custom_status.json`.
fn custom_presence(app: &mut App, user: u64, username: &str, status: &str, custom: Value) {
    let frame = json!({
        "op": 0,
        "t": "PRESENCE_UPDATE",
        "s": 9,
        "d": {
            "user": {"id": user.to_string(), "username": username, "discriminator": "0000"},
            "status": status,
            "afk": false,
            "mobile": false,
            "custom_status": custom,
            "guild_id": common::GUILD.to_string(),
        },
    });
    app.apply(CoreEvent::Gateway(common::dispatch(&frame.to_string())));
}

/// Where the user area's avatar and name are in the 1280 × 720 window.
const USER_INFO: iced::Rectangle = iced::Rectangle {
    x: 88.0,
    y: 674.0,
    width: 150.0,
    height: 36.0,
};

/// The `dailyuse` READY with the status popout open above the user area (Daily use 32;
/// `UserAreaPopout.{tsx,module.css}`): the profile card with "Set a custom status", the
/// status button hovered so the status menu is beside it (Online, Idle, Do not disturb and
/// Invisible with their descriptions), and "Do not disturb"'s expiry submenu open.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn status_popout_matches_golden() {
    use flaxative_ui::screens::main::{self, status_popout};
    let mut app = common::dailyuse_app();
    status_clock(&mut app);
    let mut local = local_for(&app);
    for message in [
        status_popout::Message::Open(USER_INFO),
        status_popout::Message::StatusMenu(true),
        status_popout::Message::Expiry(Some(2)),
        // Its 200 ms are up (#598).
        status_popout::Message::ExpiryDue,
    ] {
        for action in main::update(&mut local, main::Message::StatusPopout(message), &app) {
            user(&mut app, action);
        }
    }
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("status_popout", &image, DEFAULT_TOLERANCE);
}

/// The same with "Set a custom status" picked: "Set your status" with "Writing Rust" typed
/// and ☕ chosen, the counter, the X, "Clear after" on its default "24 hours (tomorrow at
/// 6:00 PM)" and "Update my status" (`CustomStatusModal.{tsx,module.css}`; the profile
/// preview is left out).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn custom_status_modal_matches_golden() {
    use flaxative_ui::screens::main::modals::custom_status;
    use flaxative_ui::screens::main::{self, status_popout};
    let mut app = common::dailyuse_app();
    status_clock(&mut app);
    let mut local = local_for(&app);
    let messages = [
        main::Message::StatusPopout(status_popout::Message::Open(USER_INFO)),
        main::Message::StatusPopout(status_popout::Message::CustomStatus),
        main::Message::CustomStatus(custom_status::Message::Input("Writing Rust".to_owned())),
    ];
    for message in messages {
        for action in main::update(&mut local, message, &app) {
            user(&mut app, action);
        }
    }
    custom_status::pick(
        &mut local.account.status.custom_status,
        flaxative_core::chat::EmojiRef::Unicode("☕".to_owned()),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("custom_status_modal", &image, DEFAULT_TOLERANCE);
}

/// Forked's #general with custom statuses (Daily use 32): grace's "☕ Coffee break" and
/// ada's long one cut with an ellipsis under their names in the member list
/// (`.memberCustomStatus`), and the user's own "Writing Rust" under their name in the user
/// area (`.userStatus`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_custom_status_matches_golden() {
    let (app, local) = member_list_custom_status_scene();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_custom_status", &image, DEFAULT_TOLERANCE);
}

/// The scene of `member_list_custom_status_matches_golden`, also drawn in the light theme.
fn member_list_custom_status_scene() -> (App, Local) {
    let mut app = common::dailyuse_app();
    status_clock(&mut app);
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(common::GENERAL));
    custom_presence(
        &mut app,
        common::GRACE,
        "grace",
        "online",
        json!({"text": "Coffee break", "expires_at": null, "emoji_id": null, "emoji_name": "☕"}),
    );
    custom_presence(
        &mut app,
        common::ADA,
        "ada",
        "idle",
        json!({
            "text": "Reading the whole Fluxer source to clone the status picker",
            "expires_at": null,
            "emoji_id": null,
            "emoji_name": null,
        }),
    );
    user(
        &mut app,
        UserAction::SetCustomStatus(Some(flaxative_core::CustomStatusDraft {
            text: "Writing Rust".to_owned(),
            emoji: None,
            clear_after: None,
        })),
    );
    let local = local_for(&app);
    (app, local)
}

/// The DM with mallory, whom the user blocked, added to the `dailyuse` READY and open (Daily
/// use 37b): the blocked-user barrier in the composer's place (`BlockedUserBarrier`,
/// `BarrierComponents.{tsx,module.css}`): the Prohibit icon, "You have blocked mallory.
/// Unblock them to send messages." and "Unblock".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn composer_blocked_barrier_matches_golden() {
    let mut app = common::dailyuse_app();
    let dm = Snowflake(1_554_246_065_299_914_900);
    let channel: fluxer_proto::Channel = serde_json::from_value(json!({
        "id": dm.to_string(),
        "type": 1,
        "last_message_id": null,
        "recipients": [{
            "id": common::MALLORY.to_string(),
            "username": "mallory",
            "discriminator": "0000",
            "global_name": null,
            "avatar": null,
            "avatar_color": null,
            "flags": 0
        }],
    }))
    .expect("a DM");
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::ChannelCreate(Box::new(channel)),
    ));
    user(&mut app, UserAction::SelectChannel(dm));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: dm,
        before: None,
        items: Vec::new(),
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("composer_blocked_barrier", &image, DEFAULT_TOLERANCE);
}

/// Forked's #announcements of the `dailyuse` scenario, where @everyone may not send (Daily
/// use 37b): the composer stays, disabled, with "You can't send messages in this channel."
/// (`ChannelTextarea.tsx`, `LexicalChannelTextareaContent.tsx:988-999`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn composer_no_permission_matches_golden() {
    let mut app = common::dailyuse_app();
    let announcements = Snowflake(1_554_245_923_565_993_987);
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(announcements));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: announcements,
        before: None,
        items: Vec::new(),
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("composer_no_permission", &image, DEFAULT_TOLERANCE);
}

/// Forked's #general with the `dailyuse` scenario's history (`fixtures/dailyuse/history.json`;
/// Daily use 37b): mallory's messages, whom the user blocked, collapsed into "2 blocked
/// messages" and "1 blocked message" around linus's (`BlockedMessageGroups.{tsx,module.css}`),
/// the first group revealed by a click.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn message_list_blocked_group_matches_golden() {
    let mut app = dailyuse_general();
    let history: Value =
        serde_json::from_str(include_str!("../../../fixtures/dailyuse/history.json"))
            .expect("the dailyuse history");
    let items: Vec<Message> =
        serde_json::from_value(history["messages"].clone()).expect("messages");
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: common::GENERAL,
        before: None,
        items: items.into_iter().rev().collect(),
    }));
    // The second group stays collapsed; the first is revealed.
    user(
        &mut app,
        UserAction::RevealBlockedGroup {
            channel_id: common::GENERAL,
            message_id: Some(Snowflake(1_554_264_344_517_148_672)),
        },
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("message_list_blocked_group", &image, DEFAULT_TOLERANCE);
}

/// The devserver's `dailyuse` scenario with #general showing only its messages whose content
/// has one of `needles`, every invite code of them answered as the devserver answers it.
fn dailyuse_invites(needles: &[&str]) -> App {
    use common::dailyuse;
    let history: Vec<Message> = needles
        .iter()
        .flat_map(|needle| dailyuse::history_with(needle))
        .collect();
    let mut app = dailyuse::dailyuse_app(history);
    for action in flaxative_ui::widgets::message_content::invite::unresolved(&app) {
        let effects = app.apply(CoreEvent::User(action));
        dailyuse::answer_fetches(&mut app, &effects);
    }
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn invite_card_guild_matches_golden() {
    let app = dailyuse_invites(&["/invite/forked", "/invite/w33kend"]);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("invite_card_guild", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn invite_card_unknown_matches_golden() {
    let app = dailyuse_invites(&["/invite/oldparty"]);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("invite_card_unknown", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn invite_accept_modal_matches_golden() {
    let mut app = dailyuse_invites(&["/invite/forked"]);
    let effects = app.apply(CoreEvent::User(UserAction::Invite(
        flaxative_core::InviteAction::OpenModal("lounge".to_owned()),
    )));
    common::dailyuse::answer_fetches(&mut app, &effects);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("invite_accept_modal", &image, DEFAULT_TOLERANCE);
}

// Daily use 36: the user-limit badge, the refusal modal and the single tile (spec §3.8).

/// "Small room" of the devserver `dailyuse` scenario: `user_limit` 2, grace and linus in it.
const SMALL_ROOM: Snowflake = Snowflake(1_554_245_923_565_993_997);

/// "Forked" of the `dailyuse` scenario, its channels in the sidebar.
fn dailyuse_forked() -> App {
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    app
}

/// The badge of "Small room" (`VoiceChannelUserCount.{tsx,module.css}`): "02" on
/// `--background-secondary`, "02" on `--background-modifier-selected` with the notch.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_user_limit_badge_matches_golden() {
    let app = dailyuse_forked();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_user_limit_badge", &image, DEFAULT_TOLERANCE);
}

/// A click on the full "Small room": "Voice channel full" (`VoiceChannelFullModal.tsx`, a
/// `GenericErrorModal`), no request sent.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_channel_full_matches_golden() {
    let mut app = dailyuse_forked();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(common::GUILD),
            channel_id: SMALL_ROOM,
        },
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_channel_full", &image, DEFAULT_TOLERANCE);
}

/// Alone in #Hangout in a tall window (#428): the one tile 16:9, as wide as the stage less
/// its sides, centred in the space above the control bar (`VoiceGridLayout.module.css:81-97`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_view_single_matches_golden() {
    let mut app = joining_hangout();
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, "amber-kestrel"));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    let local = local_for(&app);
    let image = render(view(&app, &local), (1280, 1024));
    assert_matches_golden("call_view_single", &image, DEFAULT_TOLERANCE);
}

// #1539: "Voice connection confirmation", a join while the user is in the channel on another
// device (`VoiceConnectionConfirmModal.tsx`).

/// The basic scenario in #general with ada in Hangout and charlie there on `devices` other
/// devices (their own gateway sessions), after a click on Hangout.
fn asking_about_other_devices(devices: &[&str]) -> App {
    let mut app = basic_scenario();
    voice_update(&mut app, voice_state(ADA, "amber-kestrel"));
    for (n, device) in devices.iter().enumerate() {
        let mut state = voice_state(CHARLIE, device);
        state["session_id"] = json!(format!("device-session-{n}"));
        voice_update(&mut app, state);
    }
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(common::GUILD),
            channel_id: HANGOUT,
        },
    );
    app
}

/// One other device: the title and its X, "from 1 other device", the three buttons one
/// under the other, "Switch to this device" primary (`Modal.Footer stretchButtons`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_connection_confirm_matches_golden() {
    let app = asking_about_other_devices(&["quiet-otter"]);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_connection_confirm", &image, DEFAULT_TOLERANCE);
}

/// The same with the light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_voice_connection_confirm_matches_golden() {
    let app = asking_about_other_devices(&["quiet-otter"]);
    let local = local_for(&app);
    let image = render_light(&app, &local);
    assert_matches_golden("light_voice_connection_confirm", &image, DEFAULT_TOLERANCE);
}

/// Two other devices: "from 2 other devices".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_connection_confirm_devices_matches_golden() {
    let app = asking_about_other_devices(&["quiet-otter", "brave-heron"]);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "voice_connection_confirm_devices",
        &image,
        DEFAULT_TOLERANCE,
    );
}

// Daily use 38: the full profile modal and the popout's details (spec §3.10, #216, #217).

/// The `dailyuse` READY in #general of Forked at 18:00 UTC, Grace (in "Small room", with
/// "Friday voice night" 🎙 as her custom status) answered with her profile
/// (`fixtures/dailyuse/profile_grace.json`: two badges, a time zone an hour east, a Bluesky
/// and a domain connection, two mutual friends, Forked and "Weekend plans" in common).
fn grace_in_forked() -> App {
    let mut app = common::dailyuse_app();
    status_clock(&mut app);
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    custom_presence(
        &mut app,
        common::GRACE,
        "grace",
        "online",
        json!({"text": "Friday voice night", "emoji_name": "🎙"}),
    );
    app
}

/// The `dailyuse` scenario after a visit to the DM with ada, the group "Weekend plans" open,
/// the quick switcher open (Daily use 35).
fn switcher_open() -> App {
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    user(&mut app, UserAction::SelectChannel(common::GROUP_DM));
    user(
        &mut app,
        UserAction::Switcher(flaxative_core::SwitcherAction::Open),
    );
    app
}

/// `local_for` with the profile badges loaded too: the devserver has no badge assets, so each
/// badge is one of its generated pictures; the Twemoji of the custom statuses are
/// [`twemoji_stand_in`]s.
fn local_with_badges(app: &App) -> Local {
    let mut local = local_for(app);
    let model = flaxative_ui::screens::main::model_with(app, &local.member_list);
    let (still, _) = flaxative_ui::screens::main::media::wanted(&model, app, &local);
    for url in still.into_iter().filter(|url| url.path().ends_with(".svg")) {
        let picture = twemoji_stand_in(&url);
        local.media.images.insert(url, picture);
    }
    let header = flaxative_core::selectors::profile::profile_modal(app)
        .map(|modal| modal.header)
        .or_else(|| flaxative_core::selectors::profile::popout(app));
    for url in header
        .as_ref()
        .map(flaxative_ui::screens::main::profile_modal::badge_urls)
        .unwrap_or_default()
    {
        let picture = fluxer_devserver::images::picture(url.as_str(), 48, 48);
        local
            .media
            .images
            .insert(url, flaxative_ui::images::LoadedImage::Still(picture));
    }
    local
}

fn answer_grace(app: &mut App) {
    let profile: fluxer_proto::UserProfileResponse = serde_json::from_str(include_str!(
        "../../../fixtures/dailyuse/profile_grace.json"
    ))
    .expect("profile_grace.json");
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(common::GRACE),
        guild_id: Some(common::GUILD),
        profile: Box::new(profile),
    }));
}

/// Grace's popout from her member list row (`UserProfilePopout.tsx:261-420`,
/// `UserProfileBadges.module.css` `.containerPopout`, `UserProfileShared.module.css`,
/// `VoiceActivityCard.module.css`): the badges over the banner's lower right, the custom
/// status, the "In voice" card, the bio, "Local time" (7:00 PM, 1 hour ahead of you), both
/// membership dates and the compact connections.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_popout_full_matches_golden() {
    let mut app = grace_in_forked();
    let anchor = flaxative_core::ProfileAnchor {
        x: 1024.0,
        y: 100.0,
        width: 248.0,
        height: 40.0,
    };
    with_profile(&mut app, common::GRACE, anchor, {
        serde_json::from_str(include_str!(
            "../../../fixtures/dailyuse/profile_grace.json"
        ))
        .expect("profile_grace.json")
    });
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("profile_popout_full", &image, DEFAULT_TOLERANCE);
}

/// Grace's full profile on "Overview" (`UserProfileModal.module.css`, `ProfileContent.tsx`,
/// `UserNoteEditor.tsx`): the 120 px avatar over the banner's edge, "Message", the name, the
/// username with the badges, the pronouns and the custom status, the three tabs, then the
/// voice card, the bio, the local time, the membership, the connection cards and "Note" with
/// "Click to add a note", in a 1280 × 1024 window.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_modal_overview_matches_golden() {
    let mut app = grace_in_forked();
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(common::GUILD),
            tab: flaxative_core::ProfileTab::Overview,
        },
    );
    answer_grace(&mut app);
    let local = local_with_badges(&app);
    // Taller than the other screens, so the whole overview shows down to the note.
    let image = render(view(&app, &local), (1280, 1024));
    assert_matches_golden("profile_modal_overview", &image, DEFAULT_TOLERANCE);
}

/// Grace's full profile with its "More" menu open under the button (#629,
/// `openMoreOptionsMenu`): "Copy username", "Copy user ID" and "Block", over the modal.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_modal_more_menu_matches_golden() {
    let mut app = grace_in_forked();
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(common::GUILD),
            tab: flaxative_core::ProfileTab::Overview,
        },
    );
    answer_grace(&mut app);
    let mut local = local_with_badges(&app);
    // About where the modal's "More" button is at 1280 × 1024.
    let opened = flaxative_ui::screens::main::update(
        &mut local,
        flaxative_ui::screens::main::Message::ProfileModal(
            flaxative_ui::screens::main::profile_modal::Message::More {
                user_id: Snowflake(common::GRACE),
                bounds: iced::Rectangle::new(
                    iced::Point::new(910.0, 373.0),
                    iced::Size::new(34.0, 34.0),
                ),
            },
        ),
        &app,
    );
    assert!(opened.is_empty());
    let image = render(view(&app, &local), (1280, 1024));
    assert_matches_golden("profile_modal_more_menu", &image, DEFAULT_TOLERANCE);
}

/// The same on "Mutual places (2)" (`ProfileBody.tsx` `renderMutualCommunitiesGroupsList`):
/// the group "Weekend plans", the divider, then Forked with its icon.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_modal_mutuals_matches_golden() {
    let mut app = grace_in_forked();
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(common::GUILD),
            tab: flaxative_core::ProfileTab::MutualPlaces,
        },
    );
    answer_grace(&mut app);
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("profile_modal_mutuals", &image, DEFAULT_TOLERANCE);
}

/// The quick switcher with nothing typed (`QuickSwitcherModal.{tsx,module.css}`): "Previous
/// channels" (the DM with ada; the open group left out) and "Mentions" (Forked's #general
/// with its two), the first row highlighted, the footer's prefix tokens.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn quick_switcher_default_matches_golden() {
    let app = switcher_open();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("quick_switcher_default", &image, DEFAULT_TOLERANCE);
}

/// The quick switcher searching "a": users, groups, text and voice channels and communities
/// matched, at most five of each.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn quick_switcher_query_matches_golden() {
    let mut app = switcher_open();
    user(
        &mut app,
        UserAction::Switcher(flaxative_core::SwitcherAction::Edit("a".to_owned())),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("quick_switcher_query", &image, DEFAULT_TOLERANCE);
}

/// The quick switcher when nothing matches: "No matches found" and the prefix hint.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn quick_switcher_empty_matches_golden() {
    let mut app = switcher_open();
    user(
        &mut app,
        UserAction::Switcher(flaxative_core::SwitcherAction::Edit("zzqqxx".to_owned())),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("quick_switcher_empty", &image, DEFAULT_TOLERANCE);
}

/// A panel on the settings page's `--background-secondary`, 32 px in, for the form widget
/// goldens (Server administration 8).
fn form_panel<'a>(
    content: impl Into<flaxative_ui::Element<'a, UiMessage>>,
) -> flaxative_ui::Element<'a, UiMessage> {
    iced::widget::container(content)
        .width(iced::Fill)
        .height(iced::Fill)
        .padding(32)
        .style(flaxative_ui::theme::palette::container::secondary)
        .into()
}

/// What the form widget goldens send: nothing the test reads.
fn ignored<T>(_: T) -> UiMessage {
    UiMessage::ToastDue
}

/// The role editor's colour field (`ColorPickerField`, Server administration 8): "Role color"
/// with a colour, the same with no colour (the swatch in `--text-chat`), a disabled one, and
/// the picker popover for the first (`ColorPickerPopover`: the saturation/brightness area,
/// the hue slider, "Reset").
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn color_field_matches_golden() {
    use flaxative_ui::widgets::color_field::{self, Hsb, ROLE_COLOR};
    use iced::widget::{column, row};

    let fields = column![
        flaxative_ui::Element::from(color_field::view(0x34_98DB, ignored).label(ROLE_COLOR)),
        flaxative_ui::Element::from(color_field::view(0, ignored).label(ROLE_COLOR)),
        flaxative_ui::Element::from(
            color_field::view(0xE9_1E63, ignored)
                .label(ROLE_COLOR)
                .disabled(true)
        ),
    ]
    .spacing(24)
    .width(420);
    let picker = color_field::picker(
        0x34_98DB,
        Hsb::of(0x34_98DB, 0.0),
        ignored,
        UiMessage::ToastDue,
    );
    let image = render(form_panel(row![fields, picker].spacing(48)), SIZE);
    assert_matches_golden("color_field", &image, DEFAULT_TOLERANCE);
}

/// A permission's Deny / Neutral / Allow buttons (`PermissionStateButtons`, Server
/// administration 8): each state active, then a disabled one at half opacity.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn tri_state_buttons_matches_golden() {
    use flaxative_ui::widgets::tri_state::{self, TriState};
    use iced::widget::{column, row, text};

    let line = |label: &str, state: TriState, disabled: Option<&str>| {
        row![
            text(label.to_owned()).size(16).width(iced::Fill),
            tri_state::view(state, disabled, ignored),
        ]
        .align_y(iced::Center)
        .width(480)
    };
    let rows = column![
        line("View Channels", TriState::Deny, None),
        line("Send Messages", TriState::Neutral, None),
        line("Attach Files", TriState::Allow, None),
        line(
            "Manage Roles",
            TriState::Allow,
            Some("You can't change a permission you don't have.")
        ),
    ]
    .spacing(12);
    let image = render(form_panel(rows), SIZE);
    assert_matches_golden("tri_state_buttons", &image, DEFAULT_TOLERANCE);
}

/// The slider over stops (Server administration 8): slowmode at 5 minutes over its 14 stops
/// (`SlowmodeControl.tsx`), and a voice bitrate at 64 kbps over 8 to 96.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn stop_slider_matches_golden() {
    use flaxative_ui::screens::main::threads::settings::{SLOWMODE_STOPS, slowmode_label};
    use flaxative_ui::widgets::slider;
    use iced::widget::column;

    let bitrates: Vec<u32> = (8..=96).collect();
    let sliders = column![
        slider::stops(300, &SLOWMODE_STOPS, slowmode_label, ignored),
        slider::stops(64, &bitrates, |kbps| format!("{kbps} kbps"), ignored),
    ]
    .spacing(32)
    .width(560);
    let image = render(form_panel(sliders), SIZE);
    assert_matches_golden("stop_slider", &image, DEFAULT_TOLERANCE);
}

/// The rows of `widgets::form` (Server administration 8) in a section: a switch, a labelled
/// value, radios with descriptions, the dropdown, the searchable select (closed), and the
/// multi-line field with its counter.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn form_rows_matches_golden() {
    use flaxative_ui::widgets::form::{self, Choice};
    use flaxative_ui::widgets::text_input;
    use iced::widget::{column, text};

    let channels = vec![
        Choice::new(1u8, "general"),
        Choice::new(2, "announcements"),
        Choice::new(3, "off-topic"),
    ];
    let content = column![
        form::switch_row("Show join messages", true, ignored),
        form::labelled("Region", text("Automatic").size(14).into()),
        form::radio_group(
            &[
                (
                    0u8,
                    "Low",
                    Some("Must have a verified email on their account.")
                ),
                (
                    1,
                    "Medium",
                    Some("Must also be registered for longer than 5 minutes.")
                ),
                (2, "High", None),
            ],
            Some(1),
            ignored,
        ),
        form::dropdown(&channels, &2, 240.0, ignored),
        form::select(&channels, Some(&1), ignored),
        flaxative_ui::Element::from(
            text_input::multiline("Talk about anything here.\nBe nice.", 1024, ignored)
                .label("Channel topic"),
        ),
    ]
    .spacing(20)
    .width(560);
    let image = render(
        form_panel(form::section(
            "Overview",
            Some("The rows the community and channel settings share."),
            Some(content.into()),
        )),
        SIZE,
    );
    assert_matches_golden("form_rows", &image, DEFAULT_TOLERANCE);
}

/// The channel list of the reorder goldens (Server administration Task 6): two categories
/// that take a channel onto them, their channels taking the gaps around them, in a 240 px
/// sidebar with 8 px padding and 34 px rows, beside an empty chat area.
fn reorder_view() -> flaxative_ui::Element<'static, flaxative_ui::UiMessage> {
    use flaxative_ui::theme::Theme;
    use flaxative_ui::widgets::reorder::{self, Accepts, Row};
    use iced::widget::{container, row, text};
    use iced::{Fill, Padding};

    let colors = Theme::DARK.colors();
    let category = |label: &'static str| -> flaxative_ui::Element<'static, ()> {
        container(text(label).size(12).color(colors.text_tertiary))
            .padding(Padding::from([0, 8]))
            .width(Fill)
            .height(34)
            .align_y(iced::alignment::Vertical::Bottom)
            .into()
    };
    let channel = |label: &'static str| -> flaxative_ui::Element<'static, ()> {
        container(text(label).size(16).color(colors.text_secondary))
            .padding(Padding::from([0, 8]))
            .width(Fill)
            .height(34)
            .center_y(34)
            .into()
    };
    let rows = vec![
        Row::new(0_u32, category("TEXT CHANNELS"))
            .draggable(true)
            .accepts(Accepts::Onto),
        Row::new(1, channel("# general"))
            .draggable(true)
            .accepts(Accepts::Gap)
            .depth(1),
        Row::new(2, channel("# random"))
            .draggable(true)
            .accepts(Accepts::Gap)
            .depth(1),
        Row::new(3, channel("# announcements"))
            .draggable(true)
            .accepts(Accepts::Gap)
            .depth(1),
        Row::new(4, channel("# off-topic"))
            .draggable(true)
            .accepts(Accepts::Gap)
            .depth(1),
        Row::new(5, category("VOICE CHANNELS"))
            .draggable(true)
            .accepts(Accepts::Onto),
        Row::new(6, channel("Hangout"))
            .draggable(true)
            .accepts(Accepts::Gap)
            .depth(1),
        Row::new(7, channel("Music"))
            .draggable(true)
            .accepts(Accepts::Gap)
            .depth(1),
    ];
    let list = reorder::List::new(rows, |_| ()).padding(8);
    let sidebar = container(flaxative_ui::Element::from(list))
        .width(240)
        .height(Fill)
        .style(move |_: &Theme| container::Style {
            background: Some(colors.background_secondary.into()),
            ..container::Style::default()
        });
    let chat = container(text(""))
        .width(Fill)
        .height(Fill)
        .style(move |_: &Theme| container::Style {
            background: Some(colors.background_primary.into()),
            ..container::Style::default()
        });
    flaxative_ui::Element::from(row![sidebar, chat]).map(|()| flaxative_ui::UiMessage::ToastDue)
}

/// Presses on `from`, moves past the threshold and on to `to` in [`reorder_view`], and draws
/// the frame with the row still held at `to`.
fn reorder_dragging(from: iced::Point, to: iced::Point) -> image::RgbaImage {
    use iced::{Event, Point, mouse};

    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    offscreen.event(reorder_view(), SIZE, from, &press);
    for point in [Point::new(from.x, from.y + 12.0), to] {
        let moved = Event::Mouse(mouse::Event::CursorMoved { position: point });
        offscreen.event(reorder_view(), SIZE, point, &moved);
    }
    offscreen.render_at(reorder_view(), SIZE, mouse::Cursor::Available(to))
}

/// `widgets::reorder` (Server administration Task 6) while "# off-topic" is dragged into the
/// upper half of "# random": the 2 px `--brand-primary-light` line in the gap above it,
/// indented 8 px for the channel's depth (`DropIndicator.module.css`), the ghost of the row
/// held near its top-left corner, below and right of the pointer.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn reorder_dragging_gap_matches_golden() {
    // Row i spans 8 + 34 i .. 8 + 34 (i + 1).
    let image = reorder_dragging(
        iced::Point::new(20.0, 8.0 + 34.0 * 4.0 + 4.0),
        iced::Point::new(150.0, 8.0 + 34.0 * 2.0 + 6.0),
    );
    assert_matches_golden("reorder_dragging_gap", &image, DEFAULT_TOLERANCE);
}

/// `widgets::reorder` while "Music" is dragged onto the "TEXT CHANNELS" category: the
/// category highlighted with `--background-modifier-hover` on the row's 0.375 rem radius
/// (`ChannelItem.module.css`, `.channelItemOver`), the ghost under the pointer.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn reorder_dragging_onto_matches_golden() {
    let image = reorder_dragging(
        iced::Point::new(20.0, 8.0 + 34.0 * 7.0 + 4.0),
        iced::Point::new(160.0, 8.0 + 22.0),
    );
    assert_matches_golden("reorder_dragging_onto", &image, DEFAULT_TOLERANCE);
}

/// The community settings of an owner in the entity settings shell (Server administration,
/// Task 7), with no app state: the community's name, the unnamed first group (Overview open,
/// Roles, Moderation), "People" with the Members link row (its arrow-out icon), Invites and
/// Bans, "Delete community" in the danger colour; the header's title and close button over
/// a stand-in page (`DesktopEntitySettingsView.tsx`, `SettingsModalLayout.module.css`,
/// `GuildSettingsModal.module.css`).
fn entity_settings_shell(
    bar: Option<flaxative_ui::screens::entity_settings::BarModel>,
) -> flaxative_ui::Element<'static, flaxative_ui::UiMessage> {
    use flaxative_ui::screens::entity_settings::{NavGroup, NavItem, ShellModel, shell};
    use flaxative_ui::theme::icons::IconName;
    use iced::widget::{column, text, text_input};

    #[derive(Clone)]
    struct Pressed;
    impl From<shell::Message> for Pressed {
        fn from(_: shell::Message) -> Self {
            Self
        }
    }
    let item = |label: &str, icon, selected, external| NavItem {
        label: label.to_owned(),
        icon: Some(icon),
        selected,
        external,
        on_press: Pressed,
    };
    let model = ShellModel {
        title: "Overview".to_owned(),
        sidebar_title: "Forked".to_owned(),
        nav: vec![
            NavGroup {
                label: None,
                items: vec![
                    item("Overview", IconName::Gear, true, false),
                    item("Roles", IconName::Shield, false, false),
                    item("Moderation", IconName::Hammer, false, false),
                ],
            },
            NavGroup {
                label: Some("People".to_owned()),
                items: vec![
                    item("Members", IconName::User, false, true),
                    item("Invites", IconName::Ticket, false, false),
                    item("Bans", IconName::Prohibit, false, false),
                ],
            },
        ],
        danger: Some(item("Delete community", IconName::Trash, false, false)),
        sidebar_override: None,
    };
    let page = column![
        text("Community name").size(14),
        text_input("", "Forked").on_input(|_| Pressed),
    ]
    .spacing(8)
    .padding(iced::Padding {
        top: 24.0,
        ..iced::Padding::ZERO
    });
    shell::view(model, page.into(), bar, true).map(|Pressed| flaxative_ui::UiMessage::ToastDue)
}

fn unsaved_bar(error: Option<&str>) -> flaxative_ui::screens::entity_settings::BarModel {
    flaxative_ui::screens::entity_settings::BarModel {
        text: "You have unsaved changes.".to_owned(),
        reset_label: "Reset".to_owned(),
        save_label: "Save changes".to_owned(),
        saving: false,
        error: error.map(str::to_owned),
        flash: 0,
    }
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn entity_settings_shell_matches_golden() {
    let image = render(entity_settings_shell(None), SIZE);
    assert_matches_golden("entity_settings_shell", &image, DEFAULT_TOLERANCE);
}

/// The same with unsaved changes: the bar in the header's place on `--background-primary`,
/// "You have unsaved changes." with "Reset" and "Save changes" (`SettingsModalHeader.tsx`,
/// `UnsavedChangesBannerContent.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn entity_settings_bar_matches_golden() {
    let image = render(entity_settings_shell(Some(unsaved_bar(None))), SIZE);
    assert_matches_golden("entity_settings_bar", &image, DEFAULT_TOLERANCE);
}

/// The same after a save failed: the message under the bar's text, in the danger colour.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn entity_settings_bar_error_matches_golden() {
    let image = render(
        entity_settings_shell(Some(unsaved_bar(Some(
            "Something went wrong. Please try again.",
        )))),
        SIZE,
    );
    assert_matches_golden("entity_settings_bar_error", &image, DEFAULT_TOLERANCE);
}

/// The devserver `serveradmin` scenario's READY (`fixtures/gateway/serveradmin_ready.json`,
/// or its moderator variant), logged in with "Forked" selected and its community settings
/// open on the Overview (Server administration 23).
fn serveradmin_guild_settings(ready: &str, manage_guild: bool) -> App {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::guild::GuildTab;
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(ready)));
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    if manage_guild {
        // The Moderators role (the user's in the moderator variant) with MANAGE_GUILD too:
        // a member who may open the Overview without owning the community.
        let frame: Value = serde_json::from_str(ready).expect("READY");
        let mut role = frame["d"]["guilds"][0]["roles"]
            .as_array()
            .expect("roles")
            .iter()
            .find(|role| role["id"] == "1554245932155928576")
            .cloned()
            .expect("the Moderators role");
        let permissions: u64 = role["permissions"]
            .as_str()
            .and_then(|value| value.parse().ok())
            .expect("permissions");
        role["permissions"] = json!((permissions | (1 << 5)).to_string());
        let update = json!({
            "op": 0,
            "t": "GUILD_ROLE_UPDATE",
            "d": {"guild_id": common::GUILD.to_string(), "role": role},
        });
        app.apply(CoreEvent::Gateway(dispatch(&update.to_string())));
    }
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: common::GUILD,
            tab: Some(GuildTab::Overview),
        }),
    );
    app
}

const SERVERADMIN_READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");

/// Community settings → Overview as the owner of "Forked" (Server administration 23;
/// `DesktopGuildSettingsView.tsx`, `GT/guild_overview_tab/*`, `GuildOverviewTab.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_overview_matches_golden() {
    let app = serveradmin_guild_settings(SERVERADMIN_READY, false);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_overview", &image, DEFAULT_TOLERANCE);
}

/// The same with the name edited: the unsaved-changes bar in the header's place.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_overview_dirty_matches_golden() {
    use flaxative_core::admin::{AdminAction, FieldEdit, FormAction};
    let mut app = serveradmin_guild_settings(SERVERADMIN_READY, false);
    user(
        &mut app,
        UserAction::Admin(AdminAction::Form(FormAction::Edit(FieldEdit::Name(
            "Forked HQ".to_owned(),
        )))),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_overview_dirty", &image, DEFAULT_TOLERANCE);
}

/// The moderator of `serveradmin_moderator` whose role also has MANAGE_GUILD: the same
/// page, and no "Delete community" (owner only).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_overview_moderator_matches_golden() {
    let app = serveradmin_guild_settings(
        include_str!("../../../fixtures/gateway/serveradmin_moderator_ready.json"),
        true,
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    // The golden's name stays on the call's line: `screenshot_suite.rs` reads it there.
    #[rustfmt::skip]
    assert_matches_golden("guild_settings_overview_moderator", &image, DEFAULT_TOLERANCE);
}

/// A still banner picked on the Overview (#747): "Crop banner" over the page, the 16:9
/// rectangle with its white border, "Zoom" and "Height", "Save banner"; the picture is a
/// generated pattern, not 16:9, so "Skip cropping" is not offered (`AssetCropModal.tsx` for
/// `AssetType.GUILD_BANNER`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_banner_crop_matches_golden() {
    use flaxative_core::chat::port::{FileRef, FileSource};
    use flaxative_ui::screens::entity_settings::guild::overview::{self, Message, Slot};

    let app = serveradmin_guild_settings(SERVERADMIN_READY, false);
    let mut local = local_for(&app);
    let bytes = pattern_png(800, 600);
    let file = FileRef {
        id: 902,
        source: FileSource::Path("/tmp/banner.png".into()),
        name: "banner.png".to_owned(),
        size: bytes.len() as u64,
        content_type: "image/png".to_owned(),
    };
    let state = &mut local.account.guild_settings.overview;
    for message in [
        Message::Picked(Slot::Banner, Some(file.clone())),
        Message::Read {
            slot: Slot::Banner,
            file,
            bytes: Some(std::sync::Arc::new(bytes)),
        },
    ] {
        assert!(overview::update(state, message, &app).is_empty());
    }
    assert!(state.crop.is_some(), "the crop step");
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_banner_crop", &image, DEFAULT_TOLERANCE);
}

/// "Upload icon" pressed on the Overview (#748): "Change icon" over the page, its one card
/// "Upload a file" with the formats (GIF and APNG with ANIMATED_ICON), the size limit and
/// "Recommended: 512×512px" (`AssetSourceModal.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_icon_source_matches_golden() {
    use flaxative_ui::screens::entity_settings::guild::overview::{self, Message, Slot};

    let app = serveradmin_guild_settings(SERVERADMIN_READY, false);
    let mut local = local_for(&app);
    let state = &mut local.account.guild_settings.overview;
    assert!(overview::update(state, Message::Upload(Slot::Icon), &app).is_empty());
    assert_eq!(state.source, Some(Slot::Icon));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_icon_source", &image, DEFAULT_TOLERANCE);
}

/// A GIF picked as the icon of a community with ANIMATED_ICON (#748): the confirmation
/// that it cannot be cropped ("Cropping animated GIF files isn't supported yet. The
/// original image will be used."), "Cancel" and "Continue".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_animated_icon_matches_golden() {
    use flaxative_core::chat::port::{FileRef, FileSource};
    use flaxative_ui::screens::entity_settings::guild::overview::{self, Message, Slot};

    let app = serveradmin_guild_settings(SERVERADMIN_READY, false);
    let mut local = local_for(&app);
    let bytes = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec();
    let file = FileRef {
        id: 903,
        source: FileSource::Path("/tmp/icon.gif".into()),
        name: "icon.gif".to_owned(),
        size: bytes.len() as u64,
        content_type: "image/gif".to_owned(),
    };
    let state = &mut local.account.guild_settings.overview;
    for message in [
        Message::Picked(Slot::Icon, Some(file.clone())),
        Message::Read {
            slot: Slot::Icon,
            file,
            bytes: Some(std::sync::Arc::new(bytes)),
        },
    ] {
        assert!(overview::update(state, message, &app).is_empty());
    }
    assert!(state.animated.is_some(), "the confirmation");
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_animated_icon", &image, DEFAULT_TOLERANCE);
}

/// `serveradmin_guild_settings` on the Roles tab with `role` selected (Server
/// administration 25).
fn serveradmin_roles(ready: &str, role: Option<u64>) -> App {
    use flaxative_core::admin::guild::GuildTab;
    use flaxative_core::admin::roles::RoleAction;
    use flaxative_core::admin::{AdminAction, SettingsTabRef};
    let mut app = serveradmin_guild_settings(ready, false);
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Roles,
        ))),
    );
    if let Some(role) = role {
        user(
            &mut app,
            UserAction::Admin(AdminAction::Role(RoleAction::Select(Snowflake(role)))),
        );
    }
    app
}

/// The "Helpers" role of "Forked".
const HELPERS_ROLE: u64 = 1_554_245_932_155_928_580;
const SERVERADMIN_MODERATOR_READY: &str =
    include_str!("../../../fixtures/gateway/serveradmin_moderator_ready.json");

/// Community settings → Roles as the owner of "Forked", Helpers selected (Server
/// administration 25; `GT/GuildRolesTab.tsx`, `GT/guild_roles_tab/{RoleSidebar,RoleItem,
/// RoleEditor}.tsx`, `GuildRolesTab.module.css`): "Back to settings", the role list in the
/// sidebar (colour dots, Helpers selected, "Create role"), the editor's title, "Delete role",
/// the name, the colour field and the two switches.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn roles_tab_matches_golden() {
    let app = serveradmin_roles(SERVERADMIN_READY, Some(HELPERS_ROLE));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("roles_tab", &image, DEFAULT_TOLERANCE);
}

/// The same with @everyone selected: its colour only, no name, switches or "Delete role".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn roles_tab_everyone_matches_golden() {
    let app = serveradmin_roles(SERVERADMIN_READY, Some(common::GUILD.0));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("roles_tab_everyone", &image, DEFAULT_TOLERANCE);
}

/// The moderator of `serveradmin_moderator` (highest role Moderators, with MANAGE_ROLES) on
/// Roles with Admins selected: Admins and Moderators carry the lock, the editor's fields
/// and "Delete role" are disabled.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn roles_tab_moderator_locked_matches_golden() {
    let app = serveradmin_roles(SERVERADMIN_MODERATOR_READY, Some(1_554_245_932_155_928_570));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("roles_tab_moderator_locked", &image, DEFAULT_TOLERANCE);
}

/// `roles_tab` while "Members" is dragged into the upper half of "Moderators": the 2 px line
/// in the gap above it, the ghost of the row under the pointer (`widgets::reorder`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn roles_tab_dragging_matches_golden() {
    use iced::{Event, Point, mouse};
    let app = serveradmin_roles(SERVERADMIN_READY, Some(HELPERS_ROLE));
    let local = local_for(&app);
    let (from, to) = (ROLES_MEMBERS_ROW, ROLES_MODERATORS_TOP);
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    offscreen.event(view(&app, &local), SIZE, from, &press);
    for point in [Point::new(from.x, from.y + 12.0), to] {
        let moved = Event::Mouse(mouse::Event::CursorMoved { position: point });
        offscreen.event(view(&app, &local), SIZE, point, &moved);
    }
    let image = offscreen.render_at(view(&app, &local), SIZE, mouse::Cursor::Available(to));
    assert_matches_golden("roles_tab_dragging", &image, DEFAULT_TOLERANCE);
}

/// Where `roles_tab` draws the "Members" row (its name) and the top quarter of "Moderators".
const ROLES_MEMBERS_ROW: iced::Point =
    iced::Point::new(ROLES_ROW_X, ROLES_FIRST_ROW_Y + 3.0 * 32.0);
const ROLES_MODERATORS_TOP: iced::Point =
    iced::Point::new(ROLES_ROW_X + 40.0, ROLES_FIRST_ROW_Y + 32.0 - 10.0);
const ROLES_ROW_X: f32 = 80.0;
/// The middle of the first role row ("Admins").
const ROLES_FIRST_ROW_Y: f32 = 207.7;

/// `roles_tab` with the Helpers row's menu open from a right press on it
/// (`AM/RoleContextMenu.tsx`): "Copy role ID", "Duplicate role", then "Delete role" in red.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn role_context_menu_matches_golden() {
    let app = serveradmin_roles(SERVERADMIN_READY, Some(HELPERS_ROLE));
    let mut local = local_for(&app);
    local.account.guild_settings.roles.menu = Some((
        Snowflake(HELPERS_ROLE),
        iced::Point::new(ROLES_ROW_X, ROLES_FIRST_ROW_Y + 2.0 * 32.0),
    ));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("role_context_menu", &image, DEFAULT_TOLERANCE);
}

/// `app`'s screen with the settings page scrolled down by `pixels` (the wheel over the
/// page), as the role editor's permission list sits below its display fields.
fn render_scrolled(app: &App, pixels: f32) -> image::RgbaImage {
    use iced::{Event, Point, mouse};
    let local = local_for(app);
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let at = Point::new(800.0, 400.0);
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -pixels },
    });
    offscreen.event(view(app, &local), SIZE, at, &wheel);
    offscreen.render_at(view(app, &local), SIZE, mouse::Cursor::Unavailable)
}

/// How far the role permission goldens scroll the editor: past its display fields, so
/// "Clear permissions", the search and the first groups show (Server administration 26).
const ROLE_PERMISSIONS_SCROLL: f32 = 300.0;

/// Community settings → Roles as the owner of "Forked", Helpers selected and the editor
/// scrolled to its permission list (Server administration 26;
/// `DLG/shared/PermissionComponents.tsx` `PermissionRoleCategory`, `RoleEditor.tsx`,
/// `PermissionComponents.module.css`, `FormSwitch.module.css`): "Clear permissions", the
/// search, the group headings with their dividers, each permission's title, description
/// and switch.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn role_permissions_matches_golden() {
    let app = serveradmin_roles(SERVERADMIN_READY, Some(HELPERS_ROLE));
    let image = render_scrolled(&app, ROLE_PERMISSIONS_SCROLL);
    assert_matches_golden("role_permissions", &image, DEFAULT_TOLERANCE);
}

/// The same with "ban" in the search: the matching rows only, best first.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn role_permissions_search_matches_golden() {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::roles::RoleAction;
    let mut app = serveradmin_roles(SERVERADMIN_READY, Some(HELPERS_ROLE));
    user(
        &mut app,
        UserAction::Admin(AdminAction::Role(RoleAction::Search("ban".to_owned()))),
    );
    let image = render_scrolled(&app, ROLE_PERMISSIONS_SCROLL);
    assert_matches_golden("role_permissions_search", &image, DEFAULT_TOLERANCE);
}

/// The moderator of `serveradmin_moderator` (highest role Moderators) on Helpers: the
/// permissions the moderator lacks are disabled, the others can be flipped.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn role_permissions_moderator_disabled_matches_golden() {
    let app = serveradmin_roles(SERVERADMIN_MODERATOR_READY, Some(HELPERS_ROLE));
    let image = render_scrolled(&app, ROLE_PERMISSIONS_SCROLL);
    // The golden's name stays on the call's line: `screenshot_suite.rs` reads it there.
    #[rustfmt::skip]
    assert_matches_golden("role_permissions_moderator_disabled", &image, DEFAULT_TOLERANCE);
}

/// The owner's community settings of "Forked" on `tab` (Server administration 24), the
/// store's clock on 15 November 2026 at noon (the invites' countdowns and ages).
fn serveradmin_guild_tab(tab: flaxative_core::admin::guild::GuildTab) -> App {
    use flaxative_core::admin::{AdminAction, SettingsTabRef};
    let mut app = serveradmin_guild_settings(SERVERADMIN_READY, false);
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(tab))),
    );
    app
}

/// The devserver's bans (`fixtures/serveradmin/bans.json`) answered.
fn serveradmin_bans(app: &mut App) {
    let bans = fluxer_proto::models::GuildBan::list_from_value(
        serde_json::from_str(include_str!("../../../fixtures/serveradmin/bans.json"))
            .expect("bans fixture"),
    );
    app.apply(CoreEvent::Api(ApiResult::Bans {
        guild_id: common::GUILD,
        bans,
    }));
}

/// The devserver's invites (`fixtures/serveradmin/invites.json`) answered.
fn serveradmin_invites(app: &mut App) {
    let invites: Vec<fluxer_proto::models::InviteMetadata> =
        serde_json::from_str(include_str!("../../../fixtures/serveradmin/invites.json"))
            .expect("invites fixture");
    app.apply(CoreEvent::Api(ApiResult::GuildInvites {
        guild_id: common::GUILD,
        invites,
    }));
}

/// Community settings → Moderation as the owner (`GT/GuildModerationTab.tsx`,
/// `GuildModerationTab.module.css`, `RadioGroup.module.css`): the verification and content
/// filter radios, the 2FA requirement disabled (the owner has no authenticator).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_moderation_matches_golden() {
    let app = serveradmin_guild_tab(flaxative_core::admin::guild::GuildTab::Moderation);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_moderation", &image, DEFAULT_TOLERANCE);
}

/// Community settings → Invites (`GT/GuildInvitesTab.tsx`, `InviteListItem.module.css`):
/// "Pause invites", the date toggle, the three invites of the devserver with their channel,
/// uses and countdown.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_invites_matches_golden() {
    let mut app = serveradmin_guild_tab(flaxative_core::admin::guild::GuildTab::Invites);
    serveradmin_invites(&mut app);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_invites", &image, DEFAULT_TOLERANCE);
}

/// The same with invites paused: "Enable invites" in the danger colour and the notice.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_invites_paused_matches_golden() {
    let mut app = serveradmin_guild_tab(flaxative_core::admin::guild::GuildTab::Invites);
    serveradmin_invites(&mut app);
    app.guilds
        .by_id
        .get_mut(&common::GUILD)
        .expect("Forked")
        .guild
        .features
        .push("INVITES_DISABLED".to_owned());
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_invites_paused", &image, DEFAULT_TOLERANCE);
}

/// Community settings → Bans (`GT/GuildBansTab.tsx`, `MemberListStyles.module.css`): the
/// search and the devserver's three banned users.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_bans_matches_golden() {
    let mut app = serveradmin_guild_tab(flaxative_core::admin::guild::GuildTab::Bans);
    serveradmin_bans(&mut app);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_bans", &image, DEFAULT_TOLERANCE);
}

/// Community settings' Soundboard tab of Forked (#1573) with `sounds` answered, its
/// emoji images loaded.
fn guild_settings_soundboard_scene(sounds: Vec<SoundboardSound>) -> (App, Local) {
    use flaxative_core::admin::guild::GuildTab;
    let mut app = serveradmin_guild_tab(GuildTab::Soundboard);
    assert_eq!(
        app.admin.guild_settings.as_ref().map(|open| open.tab),
        Some(GuildTab::Soundboard),
        "the scene's instance has the soundboard"
    );
    app.apply(CoreEvent::Api(ApiResult::GuildSounds {
        guild_id: common::GUILD,
        sounds,
    }));
    let mut local = local_for(&app);
    let _ = local.account.guild_settings.sync(&app);
    common::load_fixture_images(&app, &mut local);
    (app, local)
}

/// Forked's sounds for the Soundboard tab: the fixture's airhorn (by ada, 80 %) and sad
/// trombone (by charlie), and an applause and a drumroll by charlie.
fn guild_settings_soundboard_sounds() -> Vec<SoundboardSound> {
    let sounds: Value = serde_json::from_str(include_str!(
        "../../../fixtures/rest/soundboard_sounds.json"
    ))
    .expect("the soundboard_sounds fixture");
    let mut forked: Vec<SoundboardSound> =
        serde_json::from_value(sounds["items"].clone()).expect("sounds");
    for (id, name, emoji, duration) in [
        (1_554_260_000_000_000_103_u64, "applause", "👏", 2500),
        (1_554_260_000_000_000_104, "drumroll", "🥁", 6000),
    ] {
        forked.push(
            serde_json::from_value(json!({
                "sound_id": id.to_string(),
                "guild_id": common::GUILD.to_string(),
                "name": name,
                "volume": 1.0,
                "emoji_name": emoji,
                "user_id": CHARLIE.to_string(),
                "available": true,
                "duration_ms": duration,
                "content_type": "audio/ogg",
                "url": format!(
                    "https://media.fluxer.test/soundboard-sounds/{}/{id}.ogg",
                    common::GUILD.0
                ),
            }))
            .expect("a sound"),
        );
    }
    forked
}

/// Community settings' Soundboard tab (#1573; `GuildSoundboardTab.tsx`): the search, "Sound
/// slots" with "4 / 200" and "Upload sound", the limits, the drop zone, and Forked's four
/// sounds, each with its emoji, its length and volume, who uploaded it, and "Preview",
/// "Edit" and "Delete" (the owner may manage every sound).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_soundboard_matches_golden() {
    let (app, local) = guild_settings_soundboard_scene(guild_settings_soundboard_sounds());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_soundboard", &image, DEFAULT_TOLERANCE);
}

/// [`guild_settings_soundboard_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_guild_settings_soundboard_matches_golden() {
    let (app, local) = guild_settings_soundboard_scene(guild_settings_soundboard_sounds());
    assert_matches_golden(
        "light_guild_settings_soundboard",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The Soundboard tab of a community without sounds: "No sounds yet" under the drop zone.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_soundboard_empty_matches_golden() {
    let (app, local) = guild_settings_soundboard_scene(Vec::new());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_soundboard_empty", &image, DEFAULT_TOLERANCE);
}

/// The Soundboard tab's delete confirmation of the airhorn over the page, the popout's own
/// dialog (`Delete airhorn? Members will no longer be able to play it.`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_soundboard_delete_matches_golden() {
    use flaxative_ui::screens::entity_settings::guild::{self as guild_settings, soundboard};
    let (app, mut local) = guild_settings_soundboard_scene(guild_settings_soundboard_sounds());
    let _ = guild_settings::update(
        &mut local.account.guild_settings,
        guild_settings::Message::Soundboard(soundboard::Message::Delete(Snowflake(
            1_554_260_000_000_000_101,
        ))),
        &app,
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "guild_settings_soundboard_delete",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// "Ban details" of the temporary ban (`BanDetailsModal.{tsx,module.css}`): the user, the
/// reason, the dates, the moderator, "Close" and "Revoke ban".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn ban_details_modal_matches_golden() {
    use flaxative_core::admin::{AdminAction, BanListAction};
    let mut app = serveradmin_guild_tab(flaxative_core::admin::guild::GuildTab::Bans);
    serveradmin_bans(&mut app);
    user(
        &mut app,
        UserAction::Admin(AdminAction::Bans(BanListAction::Details(Snowflake(
            1_554_240_000_000_000_202,
        )))),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("ban_details_modal", &image, DEFAULT_TOLERANCE);
}

/// The devserver `serveradmin` scenario's READY as the owner of "Forked", with the settings of
/// `channel_id` open on the Overview (Server administration 29).
fn serveradmin_channel_settings(channel_id: u64) -> App {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::channel::ChannelTab;
    let mut app = serveradmin_scenario();
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenChannelSettings {
            channel_id: Snowflake(channel_id),
            tab: Some(ChannelTab::Overview),
        }),
    );
    app
}

/// Channel settings → Overview of #general (Server administration 29;
/// `DesktopChannelSettingsView.tsx`, `CT/ChannelOverviewTab.{tsx,module.css}`,
/// `SlowmodeControl.tsx`, `ChannelOverviewTopicEditor.tsx`): the name, the topic with its
/// counter, slowmode "Off", the announcement switch; Overview, Permissions, Invites and
/// "Delete channel" in the sidebar.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_settings_overview_text_matches_golden() {
    let app = serveradmin_channel_settings(1_554_245_923_565_993_984);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("channel_settings_overview_text", &image, DEFAULT_TOLERANCE);
}

/// The settings of the "Lobby" category: "Category name" alone, Overview and Permissions,
/// "Delete category".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_settings_overview_category_matches_golden() {
    let app = serveradmin_channel_settings(1_554_245_919_271_026_688);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    // The golden's name stays on the call's line: `screenshot_suite.rs` reads it there.
    #[rustfmt::skip]
    assert_matches_golden("channel_settings_overview_category", &image, DEFAULT_TOLERANCE);
}

/// The settings of the link channel "Docs": its name and URL.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_settings_overview_link_matches_golden() {
    let app = serveradmin_channel_settings(1_554_245_923_565_993_993);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("channel_settings_overview_link", &image, DEFAULT_TOLERANCE);
}

/// The settings of the voice channel "Hangout" (Server administration 30;
/// `CT/channel_overview_tab/{VoiceSettings,RtcRegionSelect}.tsx`, `Slider.module.css`):
/// the name, topic and slowmode, then "Voice quality" at 64 kbps (markers 8, 64, 96),
/// "Participant limit" at "∞ No limit", "Voice region" on "Automatic" with the devserver's
/// regions, and the folded "Advanced" section.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_settings_overview_voice_matches_golden() {
    let hangout = Snowflake(1_554_245_923_565_993_994);
    let mut app = serveradmin_channel_settings(hangout.0);
    app.apply(CoreEvent::Api(ApiResult::RtcRegions {
        channel_id: hangout,
        regions: serde_json::from_str(include_str!("../../../fixtures/rest/rtc_regions.json"))
            .expect("regions fixture"),
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("channel_settings_overview_voice", &image, DEFAULT_TOLERANCE);
}

/// The same for the scenario's moderator whose role has UPDATE_RTC_REGION and not
/// MANAGE_CHANNELS: "Voice region" alone (`ChannelOverviewTab.tsx` `showVoiceSection`),
/// Overview and Permissions in the sidebar, no "Delete channel".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_settings_voice_region_only_matches_golden() {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::channel::ChannelTab;
    const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_moderator_ready.json");
    let hangout = Snowflake(1_554_245_923_565_993_994);
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    let frame: Value = serde_json::from_str(READY).expect("READY");
    let mut role = frame["d"]["guilds"][0]["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .find(|role| role["id"] == "1554245932155928576")
        .cloned()
        .expect("the Moderators role");
    let permissions: u64 = role["permissions"]
        .as_str()
        .and_then(|value| value.parse().ok())
        .expect("permissions");
    // Without MANAGE_CHANNELS (1 << 4), with UPDATE_RTC_REGION (1 << 53).
    role["permissions"] = json!(((permissions & !(1 << 4)) | (1 << 53)).to_string());
    let update = json!({
        "op": 0,
        "t": "GUILD_ROLE_UPDATE",
        "d": {"guild_id": common::GUILD.to_string(), "role": role},
    });
    app.apply(CoreEvent::Gateway(dispatch(&update.to_string())));
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenChannelSettings {
            channel_id: hangout,
            tab: Some(ChannelTab::Overview),
        }),
    );
    app.apply(CoreEvent::Api(ApiResult::RtcRegions {
        channel_id: hangout,
        regions: serde_json::from_str(include_str!("../../../fixtures/rest/rtc_regions.json"))
            .expect("regions fixture"),
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    // The golden's name stays on the call's line: `screenshot_suite.rs` reads it there.
    #[rustfmt::skip]
    assert_matches_golden("channel_settings_voice_region_only", &image, DEFAULT_TOLERANCE);
}

/// Channel settings → Invites of #general (Server administration 30;
/// `CT/ChannelInvitesTab.{tsx,module.css}`, `InviteListItem.module.css`), the store's clock
/// on 15 November 2026 at noon: "Create invite" and "Pause invites", the date toggle, the
/// headings without the channel column and the channel's two invites.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_settings_invites_matches_golden() {
    use flaxative_core::admin::channel::ChannelTab;
    use flaxative_core::admin::{AdminAction, SettingsTabRef};
    let general = Snowflake(1_554_245_923_565_993_984);
    let mut app = serveradmin_channel_settings(general.0);
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Channel(
            ChannelTab::Invites,
        ))),
    );
    let invites: Vec<fluxer_proto::models::InviteMetadata> =
        serde_json::from_str(include_str!("../../../fixtures/serveradmin/invites.json"))
            .expect("invites fixture");
    app.apply(CoreEvent::Api(ApiResult::ChannelInvites {
        channel_id: general,
        invites: invites
            .into_iter()
            .filter(|invite| invite.invite.channel.id == general)
            .collect(),
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("channel_settings_invites", &image, DEFAULT_TOLERANCE);
}

/// `ready` logged in with "Forked" selected and the settings of `channel_id` open on
/// Permissions (Server administration 31); with `overwrites`, a `CHANNEL_UPDATE` gives the
/// channel those overrides first (shaped as `ChannelOverwriteResponse` of
/// `packages/schema/src/domains/channel/ChannelSchemas.ts:13`: `{id, type, allow, deny}`,
/// the bits as decimal strings).
fn serveradmin_channel_permissions(ready: &str, channel_id: u64, overwrites: Option<Value>) -> App {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::channel::ChannelTab;
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(ready)));
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    if let Some(overwrites) = overwrites {
        let frame: Value = serde_json::from_str(ready).expect("READY");
        let mut channel = frame["d"]["guilds"][0]["channels"]
            .as_array()
            .expect("channels")
            .iter()
            .find(|channel| channel["id"].as_str() == Some(channel_id.to_string().as_str()))
            .cloned()
            .expect("the channel");
        channel["permission_overwrites"] = overwrites;
        let update = json!({"op": 0, "t": "CHANNEL_UPDATE", "d": channel});
        app.apply(CoreEvent::Gateway(dispatch(&update.to_string())));
    }
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenChannelSettings {
            channel_id: Snowflake(channel_id),
            tab: Some(ChannelTab::Permissions),
        }),
    );
    app
}

/// #announcements of the scenario.
const ANNOUNCEMENTS_CHANNEL: u64 = 1_554_245_923_565_993_987;

/// #announcements with overrides for @everyone (as READY has it), Moderators (Send
/// messages allowed), Helpers (Add reactions and Embed links allowed) and ada (Add
/// reactions denied).
fn announcements_overrides() -> Value {
    json!([
        {"id": common::GUILD.to_string(), "type": 0, "allow": "0", "deny": "34880"},
        {"id": "1554245932155928576", "type": 0, "allow": "2048", "deny": "0"},
        {"id": "1554245932155928580", "type": 0, "allow": "16448", "deny": "0"},
        {"id": "1554240000000000002", "type": 1, "allow": "0", "deny": "64"},
    ])
}

/// Channel settings → Permissions of #announcements as the owner of "Forked" (Server
/// administration 31; `CT/ChannelPermissionsTab.{tsx,module.css}`,
/// `CT/channel_permissions_tab/{ChannelPermissionsSidebar,OverwriteItem,PermissionEditorPanel,
/// SyncWithParentBanner}.tsx`, `PermissionComponents.module.css`): the overrides in the
/// sidebar (the roles' colour dots, ada's avatar, @everyone last), the amber banner with "Sync
/// with category", Moderators' editor with "Remove override", the set-all row, the search and
/// the first groups of Deny / Neutral / Allow buttons.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_permissions_matches_golden() {
    let app = serveradmin_channel_permissions(
        SERVERADMIN_READY,
        ANNOUNCEMENTS_CHANNEL,
        Some(announcements_overrides()),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("channel_permissions", &image, DEFAULT_TOLERANCE);
}

/// The same with "Add override" pressed: the popout under the button, as wide, with the
/// roles that have no override yet and the members (`DLG/shared/AddOverridePopout.{tsx,
/// module.css}`, `SearchableListPopout.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_permissions_add_override_matches_golden() {
    use flaxative_core::admin::{AdminAction, OverwriteAction};
    use flaxative_ui::screens::entity_settings::channel::{Message, permissions};
    use iced::{Event, Point, mouse};
    let mut app = serveradmin_channel_permissions(
        SERVERADMIN_READY,
        ANNOUNCEMENTS_CHANNEL,
        Some(announcements_overrides()),
    );
    user(
        &mut app,
        UserAction::Admin(AdminAction::Overwrite(OverwriteAction::SearchTargets(
            String::new(),
        ))),
    );
    let mut local = local_for(&app);
    // Where the button is: a press down the sidebar until it answers with its place.
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let mut anchor = None;
    let mut y = 60.0;
    while anchor.is_none() && y < 400.0 {
        let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
        let at = Point::new(120.0, y);
        anchor = offscreen
            .event(view(&app, &local), SIZE, at, &press)
            .into_iter()
            .find_map(|message| match message {
                UiMessage::ChannelSettings(Message::Permissions(
                    permissions::Message::OpenAdd(bounds),
                )) => Some(bounds),
                _ => None,
            });
        y += 4.0;
    }
    local.account.channel_settings.permissions.add_anchor = Some(anchor.expect("Add override"));
    let image = render(view(&app, &local), SIZE);
    // The golden's name stays on the call's line: `screenshot_suite.rs` reads it there.
    #[rustfmt::skip]
    assert_matches_golden("channel_permissions_add_override", &image, DEFAULT_TOLERANCE);
}

/// The Permissions of #general, which has its category's overrides (none): the green
/// "synced" banner without its button, @everyone alone and selected, every button on
/// Neutral.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_permissions_synced_matches_golden() {
    let app = serveradmin_channel_permissions(SERVERADMIN_READY, 1_554_245_923_565_993_984, None);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("channel_permissions_synced", &image, DEFAULT_TOLERANCE);
}

/// The Permissions of #announcements as READY has it: @everyone denied Send messages, Add
/// reactions and Create public threads, so not synced with Lobby; the set-all row with no
/// state active.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_permissions_not_synced_matches_golden() {
    let app = serveradmin_channel_permissions(SERVERADMIN_READY, ANNOUNCEMENTS_CHANNEL, None);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    // The golden's name stays on the call's line: `screenshot_suite.rs` reads it there.
    #[rustfmt::skip]
    assert_matches_golden("channel_permissions_not_synced", &image, DEFAULT_TOLERANCE);
}

/// How far `channel_permissions_moderator_disabled` scrolls #general's editor: to the end
/// of "Messages & media", where "Bypass slowmode" and "Create private threads" are.
const CHANNEL_PERMISSIONS_MESSAGES_SCROLL: f32 = 900.0;

/// The Permissions of #general for the scenario's moderator (Moderators: Manage channels and
/// Manage roles, not every permission): the buttons of what the moderator lacks are
/// disabled (half opacity; the reason is the tooltip), the others can be pressed; scrolled
/// to the end of "Messages & media".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_permissions_moderator_disabled_matches_golden() {
    const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_moderator_ready.json");
    let app = serveradmin_channel_permissions(READY, 1_554_245_923_565_993_984, None);
    let image = render_scrolled(&app, CHANNEL_PERMISSIONS_MESSAGES_SCROLL);
    // The golden's name stays on the call's line: `screenshot_suite.rs` reads it there.
    #[rustfmt::skip]
    assert_matches_golden("channel_permissions_moderator_disabled", &image, DEFAULT_TOLERANCE);
}

/// The Permissions of the voice channel "Hangout", scrolled to its voice group: Connect,
/// Speak, Stream and the other audio and video permissions (`generateChannelPermissionSpecs`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_permissions_voice_matches_golden() {
    let app = serveradmin_channel_permissions(SERVERADMIN_READY, 1_554_245_923_565_993_994, None);
    let image = render_scrolled(&app, 1500.0);
    assert_matches_golden("channel_permissions_voice", &image, DEFAULT_TOLERANCE);
}

/// The settings of the announcement channel #releases after the switch was turned off and
/// saved, three channels following it: "Stop being an announcement channel?" with
/// "Convert" over the screen (`ChannelOverviewTab.tsx`, `ConfirmModal.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn announcement_off_confirm_matches_golden() {
    use flaxative_core::admin::{AdminAction, ChannelAdminAction};
    let releases = Snowflake(1_554_245_923_565_993_990);
    let mut app = serveradmin_channel_settings(releases.0);
    user(
        &mut app,
        UserAction::Admin(AdminAction::Channel(ChannelAdminAction::SetAnnouncement {
            on: false,
            confirmed: false,
        })),
    );
    app.chat.confirm = Some(flaxative_core::chat::Confirm::AnnouncementOff {
        channel_id: releases,
        followers: 3,
    });
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("announcement_off_confirm", &image, DEFAULT_TOLERANCE);
}

/// The `serveradmin` scenario's main screen with "Duplicate channel" open for #general:
/// the name prefilled, the helper naming #general, Cancel and "Create channel"
/// (`ChannelDuplicateModal.{tsx,module.css}`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn duplicate_channel_modal_matches_golden() {
    use flaxative_core::admin::{AdminAction, ChannelAdminAction};
    let mut app = serveradmin_scenario();
    user(
        &mut app,
        UserAction::Admin(AdminAction::Channel(ChannelAdminAction::OpenDuplicate {
            channel_id: Snowflake(1_554_245_923_565_993_984),
        })),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("duplicate_channel_modal", &image, DEFAULT_TOLERANCE);
}

/// The devserver `serveradmin` scenario (`fixtures/gateway/serveradmin_ready.json`): the user
/// owns "Forked" (Lobby, Quiet corner, Archive), #general open.
fn serveradmin_scenario() -> App {
    const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

/// Presses on `from` in the `serveradmin` scenario's main screen, moves past the drag
/// threshold and on to `to`, and draws the frame with the row still held at `to`.
fn sidebar_dragging(from: iced::Point, to: iced::Point) -> image::RgbaImage {
    use iced::{Event, Point, mouse};

    let app = serveradmin_scenario();
    let local = local_for(&app);
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    offscreen.event(view(&app, &local), SIZE, from, &press);
    for point in [Point::new(from.x + 2.0, from.y + 12.0), to] {
        let moved = Event::Mouse(mouse::Event::CursorMoved { position: point });
        offscreen.event(view(&app, &local), SIZE, point, &moved);
    }
    offscreen.render_at(view(&app, &local), SIZE, mouse::Cursor::Available(to))
}

/// Drag to reorder in the sidebar (Server administration Task 32): "Docs" dragged into the
/// upper half of "announcements" in the Lobby, the 2 px line above it indented for its depth
/// (`DropIndicator.module.css`), the ghost of the row beside the pointer.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sidebar_dragging_channel_matches_golden() {
    let image = sidebar_dragging(
        iced::Point::new(SIDEBAR_DRAG_X, SIDEBAR_DOCS_Y),
        iced::Point::new(SIDEBAR_DRAG_X + 40.0, SIDEBAR_ANNOUNCEMENTS_Y - 8.0),
    );
    assert_matches_golden("sidebar_dragging_channel", &image, DEFAULT_TOLERANCE);
}

/// The same with the "Quiet corner" category dragged into the top quarter of "Lobby": the
/// line above that header (a category only goes among categories).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sidebar_dragging_category_matches_golden() {
    let image = sidebar_dragging(
        iced::Point::new(SIDEBAR_DRAG_X, SIDEBAR_QUIET_CORNER_Y),
        iced::Point::new(SIDEBAR_DRAG_X + 40.0, SIDEBAR_LOBBY_Y - 20.0),
    );
    assert_matches_golden("sidebar_dragging_category", &image, DEFAULT_TOLERANCE);
}

/// A voice participant dragged onto another voice channel (#1555): Grace, from "Small
/// room", held over "Hangout", whose row is highlighted as a channel taking a drop onto it
/// (`.channelItemOver`), the ghost of her row beside the pointer.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sidebar_dragging_participant_matches_golden() {
    let image = sidebar_dragging(
        iced::Point::new(SIDEBAR_DRAG_X, SIDEBAR_GRACE_Y),
        iced::Point::new(SIDEBAR_DRAG_X + 40.0, SIDEBAR_HANGOUT_Y),
    );
    assert_matches_golden("sidebar_dragging_participant", &image, DEFAULT_TOLERANCE);
}

/// Where the pointer presses across the sidebar of [`serveradmin_scenario`], and the middle
/// of the labels it drags from and to (measured on its main screen, under the guild's
/// banner).
const SIDEBAR_DRAG_X: f32 = 140.0;
const SIDEBAR_LOBBY_Y: f32 = 214.0;
const SIDEBAR_ANNOUNCEMENTS_Y: f32 = 315.0;
const SIDEBAR_DOCS_Y: f32 = 447.0;
const SIDEBAR_HANGOUT_Y: f32 = 480.0;
/// Grace's row under "Small room".
const SIDEBAR_GRACE_Y: f32 = 550.0;
const SIDEBAR_QUIET_CORNER_Y: f32 = 627.0;

/// The `serveradmin` scenario's main screen (the user owns "Forked", #general open) with the
/// menu of `target` open at `position`, its `submenu`th row's submenu open (Server
/// administration 27).
fn serveradmin_menu(
    target: flaxative_ui::screens::main::menus::Target,
    position: iced::Point,
    submenu: Option<usize>,
) -> image::RgbaImage {
    use flaxative_ui::screens::main::menus;

    let app = serveradmin_scenario();
    let mut local = local_for(&app);
    menus::update(
        &mut local.account.menus,
        menus::Message::Open { target, position },
        &app,
        false,
    );
    if let Some(open) = &mut local.account.menus.open {
        open.submenu = submenu;
    }
    render(view(&app, &local), SIZE)
}

/// The index of the row `label` in the menu of `target` of the `serveradmin` scenario.
fn serveradmin_menu_row(target: flaxative_ui::screens::main::menus::Target, label: &str) -> usize {
    use flaxative_core::menus::MenuRow;

    let app = serveradmin_scenario();
    flaxative_ui::screens::main::menus::model(&app, target)
        .flatten()
        .iter()
        .position(|row| matches!(row, MenuRow::Item(item) if item.label == label))
        .unwrap_or_else(|| panic!("no row {label:?}"))
}

/// mallory (Members) in "Forked", as her member list row opens her menu.
fn serveradmin_mallory() -> flaxative_ui::screens::main::menus::Target {
    flaxative_ui::screens::main::menus::Target::User(flaxative_core::menus::UserMenuContext {
        user_id: Snowflake(1_554_240_000_000_000_006),
        guild_id: Some(common::GUILD),
        channel_id: Some(GENERAL),
        message: None,
    })
}

/// mallory's member menu as the owner sees it (Server administration 27;
/// `GuildMemberContextMenu.tsx`, `ContextMenuIcons.tsx`): "Change nickname" leading the
/// second group, "Transfer ownership", "Timeout", "Kick member" and "Ban member" in red with
/// their icons, "Roles ▸".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_menu_moderation_matches_golden() {
    let image = serveradmin_menu(serveradmin_mallory(), iced::Point::new(900.0, 90.0), None);
    assert_matches_golden("member_menu_moderation", &image, DEFAULT_TOLERANCE);
}

/// The same with "Roles ▸" open (#640): every role but @everyone, a checkbox each with its
/// colour dot, Members ticked (`ManageRolesMenuItem`, `GuildMemberMenuItems.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_menu_roles_checkboxes_matches_golden() {
    let row = serveradmin_menu_row(serveradmin_mallory(), "Roles");
    let image = serveradmin_menu(
        serveradmin_mallory(),
        iced::Point::new(700.0, 90.0),
        Some(row),
    );
    assert_matches_golden("member_menu_roles_checkboxes", &image, DEFAULT_TOLERANCE);
}

/// The guild menu of "Forked" with "Community settings ▸" open: a row per tab
/// (`GuildMenuData.tsx:355-385`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_menu_settings_submenu_matches_golden() {
    use flaxative_ui::screens::main::menus::Target;
    let target = Target::Guild(common::GUILD);
    let row = serveradmin_menu_row(target, "Community settings");
    let image = serveradmin_menu(target, iced::Point::new(40.0, 80.0), Some(row));
    assert_matches_golden("guild_menu_settings_submenu", &image, DEFAULT_TOLERANCE);
}

/// #general's menu as the owner sees it: "Edit channel" and "Duplicate channel" after the
/// notification rows, "Delete channel" in red last (`ChannelMenuData.tsx:561-617`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn channel_menu_admin_matches_golden() {
    use flaxative_ui::screens::main::menus::Target;
    let image = serveradmin_menu(
        Target::Channel(GENERAL),
        iced::Point::new(150.0, 150.0),
        None,
    );
    assert_matches_golden("channel_menu_admin", &image, DEFAULT_TOLERANCE);
}

/// The "Lobby" category's menu: "Edit category" and the red "Delete category" before
/// "Copy category ID" (`CategoryMenuData.tsx:291-310`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn category_menu_admin_matches_golden() {
    use flaxative_ui::screens::main::menus::Target;
    let image = serveradmin_menu(
        Target::Category(fluxer_proto::Snowflake(1_554_245_919_271_026_688)),
        iced::Point::new(150.0, 120.0),
        None,
    );
    assert_matches_golden("category_menu_admin", &image, DEFAULT_TOLERANCE);
}

/// The `serveradmin` scenario's main screen after `action`.
fn serveradmin_after(action: flaxative_core::admin::AdminAction) -> image::RgbaImage {
    let mut app = serveradmin_scenario();
    user(&mut app, UserAction::Admin(action));
    let local = local_for(&app);
    render(view(&app, &local), SIZE)
}

fn serveradmin_member(
    action: impl Fn(Snowflake, Snowflake) -> flaxative_core::admin::MemberAction,
) -> flaxative_core::admin::AdminAction {
    flaxative_core::admin::AdminAction::Member(action(
        common::GUILD,
        Snowflake(1_554_240_000_000_000_006),
    ))
}

/// "Change nickname" for mallory (`BaseChangeNicknameModal.tsx`): the empty "Nickname" field
/// with her name as its placeholder, "Save".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn nickname_modal_matches_golden() {
    use flaxative_core::admin::MemberAction;
    let image = serveradmin_after(serveradmin_member(|guild_id, user_id| {
        MemberAction::OpenNickname { guild_id, user_id }
    }));
    assert_matches_golden("nickname_modal", &image, DEFAULT_TOLERANCE);
}

/// "Time out mallory" (`TimeoutMemberModal.tsx`): the description with her tag in bold,
/// "Timeout duration" on 1 hour, "Reason (optional)", the activity log hint, Cancel and the
/// red "Timeout".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn timeout_modal_matches_golden() {
    use flaxative_core::admin::MemberAction;
    let image = serveradmin_after(serveradmin_member(|guild_id, user_id| {
        MemberAction::OpenTimeout { guild_id, user_id }
    }));
    assert_matches_golden("timeout_modal", &image, DEFAULT_TOLERANCE);
}

/// "Ban mallory" (`BanMemberModal.tsx`): "Ban duration" on Permanent, "Delete message
/// history" on "Previous 24 hours", the reason, Cancel and the red "Ban member".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn ban_modal_matches_golden() {
    use flaxative_core::admin::MemberAction;
    let image = serveradmin_after(serveradmin_member(|guild_id, user_id| {
        MemberAction::OpenBan { guild_id, user_id }
    }));
    assert_matches_golden("ban_modal", &image, DEFAULT_TOLERANCE);
}

/// "Kick member" for mallory (`KickMemberModal.tsx`): the generic confirm, no reason, the
/// red "Kick".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn kick_confirm_matches_golden() {
    use flaxative_core::admin::MemberAction;
    let image = serveradmin_after(serveradmin_member(|guild_id, user_id| MemberAction::Kick {
        guild_id,
        user_id,
        confirmed: false,
    }));
    assert_matches_golden("kick_confirm", &image, DEFAULT_TOLERANCE);
}

/// "Delete channel" for #general (`ChannelDeleteModal.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn delete_channel_confirm_matches_golden() {
    use flaxative_core::admin::{AdminAction, ChannelAdminAction};
    let image = serveradmin_after(AdminAction::Channel(ChannelAdminAction::Delete {
        channel_id: GENERAL,
        confirmed: false,
    }));
    assert_matches_golden("delete_channel_confirm", &image, DEFAULT_TOLERANCE);
}

/// "Delete category" for "Lobby" (`CategoryMenuData.tsx`): the count of the channels that
/// move to the top of the list.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn delete_category_confirm_matches_golden() {
    use flaxative_core::admin::{AdminAction, ChannelAdminAction};
    let image = serveradmin_after(AdminAction::Channel(ChannelAdminAction::Delete {
        channel_id: Snowflake(1_554_245_919_271_026_688),
        confirmed: false,
    }));
    assert_matches_golden("delete_category_confirm", &image, DEFAULT_TOLERANCE);
}

/// The `serveradmin` scenario with the members page of "Forked" open (Server
/// administration 28), the store's clock on 15 November 2026 at noon, its first search
/// answered with `response`.
fn serveradmin_members_page(response: fluxer_proto::models::MemberSearchResponse) -> App {
    let mut app = serveradmin_scenario();
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    common::members::open_page(&mut app, response);
    app
}

/// The members page as the owner (`GuildMembersPage.{tsx,module.css}`,
/// `guild_members_page/*`, `Pagination.module.css`): the "Members" header, "Recent members"
/// with its count, the search and "Sort", the table of the devserver's 25 newest members
/// and the footer with its two pages.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn members_page_matches_golden() {
    let app = serveradmin_members_page(common::members::search_page(25, 0));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("members_page", &image, DEFAULT_TOLERANCE);
}

/// The same filtered by the Members role and "Past 4 weeks": both funnels set, the roles
/// filter open with Members ticked, the matching members on one page.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn members_page_filtered_matches_golden() {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::members::{DateFilter, MembersFilter, MembersPageAction};
    let members_role = Snowflake(1_554_245_932_155_928_590);
    let mut app = serveradmin_members_page(common::members::search_page(25, 0));
    let mut last = Vec::new();
    for action in [
        MembersPageAction::SetRoles(vec![members_role]),
        MembersPageAction::SetJoined(DateFilter::Past4w),
    ] {
        last = app.apply(CoreEvent::User(UserAction::Admin(
            AdminAction::MembersPage(action),
        )));
    }
    // Since 2026-10-18T12:00:00Z, with the role.
    let since = 1_792_324_800;
    let mut response = common::members::search_page(100, 0);
    response
        .members
        .retain(|member| member.role_ids.contains(&members_role) && member.joined_at >= since);
    response.total_result_count = u32::try_from(response.members.len()).expect("count");
    response.page_result_count = response.total_result_count;
    common::members::answer(
        &mut app,
        common::members::search_seq(&last).expect("the filtered search"),
        response,
    );
    let mut local = local_for(&app);
    // The roles funnel's bottom-right corner (its 16 px button around the 12 px icon): the
    // menu's top-right corner goes 4 px under it.
    local.account.members_page.popup =
        Some(flaxative_ui::screens::main::members_page::Popup::Filter(
            MembersFilter::Roles,
            iced::Point::new(1098.0, 145.0),
        ));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("members_page_filtered", &image, DEFAULT_TOLERANCE);
}

/// The first answer says the server is indexing: the progress bar under the headers, no
/// rows, no count, the search and "Sort" disabled.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn members_page_indexing_matches_golden() {
    let mut response = common::members::search_page(25, 0);
    response.members.clear();
    response.page_result_count = 0;
    response.total_result_count = 0;
    response.indexing = true;
    let app = serveradmin_members_page(response);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("members_page_indexing", &image, DEFAULT_TOLERANCE);
}

/// A search that matches nobody: "Nobody matches that search." in the table.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn members_page_empty_matches_golden() {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::members::MembersPageAction;
    let mut app = serveradmin_scenario();
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    let effects = app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::MembersPage(MembersPageAction::Open {
            guild_id: common::GUILD,
        }),
    )));
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::MembersPage(MembersPageAction::Query("zebra".to_owned())),
    )));
    let mut response = common::members::search_page(25, 0);
    response.members.clear();
    response.page_result_count = 0;
    response.total_result_count = 0;
    common::members::answer(
        &mut app,
        common::members::search_seq(&effects).expect("the first search"),
        response,
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("members_page_empty", &image, DEFAULT_TOLERANCE);
}

/// "Custom range..." of the "Member since" filter (`GuildMembersDateRangeModal.tsx`): "Custom
/// date range", "After date" on 1 October 2026, "Before date" empty, each a date and time
/// picker (#1548), "Clear" and "Apply".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn members_date_range_modal_matches_golden() {
    use flaxative_core::admin::members::DateFilter;
    use flaxative_ui::screens::main::members_page::date_range;
    let app = serveradmin_members_page(common::members::search_page(25, 0));
    let mut local = local_for(&app);
    local.account.members_page.date_range = Some(date_range::Form::open(
        DateFilter::Custom {
            from: Some(1_790_812_800),
            to: None,
        },
        time::UtcOffset::UTC,
        1_790_812_800,
    ));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("members_date_range_modal", &image, DEFAULT_TOLERANCE);
}

/// The same with the calendar of "After date" open (#1548, `DateTimePickerField.tsx`,
/// `react-day-picker`): "October 2026" between its arrows, the weekdays, the weeks from
/// 27 September to 31 October with the 1st filled (the value, also today) and the other
/// months' days muted, then "Time" with "00:00".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn members_date_range_calendar_matches_golden() {
    use flaxative_core::admin::members::DateFilter;
    use flaxative_ui::screens::main::members_page::date_range;
    let app = serveradmin_members_page(common::members::search_page(25, 0));
    let mut local = local_for(&app);
    let mut form = Some(date_range::Form::open(
        DateFilter::Custom {
            from: Some(1_790_812_800),
            to: None,
        },
        time::UtcOffset::UTC,
        1_790_812_800,
    ));
    date_range::update(
        &mut form,
        date_range::Message::After(flaxative_ui::widgets::date_time_picker::Event::Toggle),
        time::UtcOffset::UTC,
    );
    assert!(form.as_ref().is_some_and(|form| form.after_picker.open));
    local.account.members_page.date_range = form;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("members_date_range_calendar", &image, DEFAULT_TOLERANCE);
}

/// The owner's community settings of "Forked" with "Delete community" confirmed and refused
/// with `SUDO_MODE_REQUIRED` (`fixtures/rest/error_sudo_required.json`): the identity check
/// open over the settings (Server administration 33).
fn serveradmin_sudo() -> App {
    use flaxative_core::admin::AdminAction;
    let mut app = serveradmin_guild_settings(SERVERADMIN_READY, false);
    let effects = app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::DeleteGuild {
            guild_id: common::GUILD,
            confirmed: true,
        },
    )));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            flaxative_core::Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the delete request");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: flaxative_core::CoreError::Http {
            status: 403,
            code: Some("SUDO_MODE_REQUIRED".to_owned()),
            message: "Sudo mode is required.".to_owned(),
        },
    });
    app
}

/// "Verify it's you" for an account without 2FA (`SudoVerificationModal.tsx`): the
/// description, the masked "Password" field with three characters typed, Cancel and Verify,
/// over the community settings.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sudo_modal_password_matches_golden() {
    use flaxative_ui::screens::main::modals::sudo;
    let app = serveradmin_sudo();
    let mut local = local_for(&app);
    sudo::update(
        &mut local.sudo,
        sudo::Message::Input(secrecy::SecretString::from("abc")),
        &app,
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("sudo_modal_password", &image, DEFAULT_TOLERANCE);
}

/// The same for an account with an authenticator: the "Authenticator code" field with its
/// "6-digit code" placeholder.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sudo_modal_totp_matches_golden() {
    use flaxative_core::admin::SudoMethod;
    let mut app = serveradmin_sudo();
    if let Some(prompt) = app.admin.sudo.prompt.as_mut() {
        prompt.methods = vec![SudoMethod::Totp];
    }
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("sudo_modal_totp", &image, DEFAULT_TOLERANCE);
}

/// A wrong password (`fixtures/rest/error_sudo_invalid.json`): the server's message under
/// the emptied field, in red.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn sudo_modal_error_matches_golden() {
    use flaxative_ui::screens::main::modals::sudo;
    let mut app = serveradmin_sudo();
    let mut local = local_for(&app);
    sudo::update(
        &mut local.sudo,
        sudo::Message::Input(secrecy::SecretString::from("wrong")),
        &app,
    );
    let mut id = None;
    for action in sudo::update(&mut local.sudo, sudo::Message::Submit, &app) {
        for effect in app.apply(CoreEvent::User(action)) {
            if let flaxative_core::Effect::Api { id: sent, .. } = effect {
                id = Some(sent);
            }
        }
    }
    app.apply(CoreEvent::EffectFailed {
        id: id.expect("the answer"),
        error: flaxative_core::CoreError::Http {
            status: 400,
            code: Some("INVALID_PASSWORD".to_owned()),
            message: "Check your email and password. If you usually sign in with an email code, use Forgot password to set a password, or update the app.".to_owned(),
        },
    });
    local.sudo.sync(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("sudo_modal_error", &image, DEFAULT_TOLERANCE);
}

/// "Delete community" from the community settings' sidebar (`GuildDeleteModal.tsx`): the
/// question, "I changed my mind" and the red "Delete community".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn delete_community_modal_matches_golden() {
    use flaxative_core::admin::AdminAction;
    let mut app = serveradmin_guild_settings(SERVERADMIN_READY, false);
    user(
        &mut app,
        UserAction::Admin(AdminAction::DeleteGuild {
            guild_id: common::GUILD,
            confirmed: false,
        }),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("delete_community_modal", &image, DEFAULT_TOLERANCE);
}

/// "Transfer community ownership" to mallory from her member menu
/// (`TransferOwnershipModal.tsx`): the warning box with her name and "irreversible" in bold,
/// Cancel and the red "Transfer ownership".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn transfer_ownership_modal_matches_golden() {
    use flaxative_core::admin::MemberAction;
    let image = serveradmin_after(serveradmin_member(|guild_id, user_id| {
        MemberAction::OpenTransfer { guild_id, user_id }
    }));
    assert_matches_golden("transfer_ownership_modal", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario with Settings → Desktop open (`DesktopSettingsTab.tsx`), the tray
/// availability and the autostart entry as the platform reports them, "Launch Flaxative at
/// login" as `launch_at_login` (Desktop shell 38).
fn desktop_settings(
    tray: flaxative_core::shell::TrayAvailability,
    autostart: flaxative_core::shell::AutostartState,
    launch_at_login: bool,
) -> App {
    use flaxative_core::shell::{ShellAction, ShellEvent, ShellSettingChange};
    let mut app = basic_scenario();
    // The machine's settings, which the scenario does not load: the page's switches and the
    // companion apps section show them.
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings: flaxative_core::LocalSettings::new(uuid::Uuid::nil(), "token".to_owned()),
            cached_ready: None,
        },
    ));
    user(
        &mut app,
        UserAction::Shell(ShellAction::SetSetting(ShellSettingChange::Autostart(
            launch_at_login,
        ))),
    );
    app.apply(CoreEvent::Shell(ShellEvent::TrayAvailability(tray)));
    app.apply(CoreEvent::Shell(ShellEvent::Autostart(autostart)));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::DesktopSettings)),
    );
    app
}

/// Settings → Desktop on Linux (Desktop shell 38): "Desktop window" with launch at login on
/// and a tray host, so every switch can be flipped, then Companion apps.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_desktop_matches_golden() {
    use flaxative_core::shell::{AutostartState, TrayAvailability};
    let app = desktop_settings(TrayAvailability::Available, AutostartState::On, true);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_desktop", &image, DEFAULT_TOLERANCE);
}

/// The same on a desktop without a tray host (GNOME without the AppIndicator extension):
/// the tray's switches disabled with "Your desktop has no system tray. …" (spec §6).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_desktop_no_tray_matches_golden() {
    use flaxative_core::shell::{AutostartState, TrayAvailability};
    let app = desktop_settings(TrayAvailability::NoHost, AutostartState::Off, false);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_desktop_no_tray", &image, DEFAULT_TOLERANCE);
}

/// "Desktop window" as Windows shows it, next to the navigation (the goldens are drawn on
/// Linux's lavapipe): "Use dark taskbar badge" after the colored icon, and launch at login
/// turned off in Windows' Startup apps ("Turned off in Windows settings.", spec §7.3).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_desktop_windows_matches_golden() {
    use flaxative_core::shell::autostart::{DesktopOs, desktop_model_for};
    use flaxative_core::shell::{AutostartState, TrayAvailability};
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, desktop, nav};
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row};
    use iced::{Fill, Padding};

    let app = desktop_settings(
        TrayAvailability::Available,
        AutostartState::DisabledBySystem,
        true,
    );
    let model = settings::model(&app);
    let section =
        desktop::view(&desktop_model_for(&app, DesktopOs::Windows)).map(SettingsMessage::Desktop);
    let page = container(container(section).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    let image = render(view.map(flaxative_ui::UiMessage::Settings), SIZE);
    assert_matches_golden("settings_desktop_windows", &image, DEFAULT_TOLERANCE);
}

/// Desktop app with the local settings loaded and the status API on (Desktop shell Task 40),
/// Settings → Desktop open: "Desktop window" (Task 38) and then Companion apps, as the
/// original's `DesktopSettingsTab.tsx`.
fn settings_companion(control: bool, port_in_use: Option<u16>) -> App {
    use flaxative_core::shell::ShellSettingChange;
    use flaxative_core::{LocalSettings, PersistResult, ShellAction, ShellEvent};
    let mut app = basic_scenario();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(uuid::Uuid::nil(), "a-token".to_owned()),
        cached_ready: None,
    }));
    user(&mut app, UserAction::SetStatusApiEnabled(true));
    user(
        &mut app,
        UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::StatusApiControl(control),
        )),
    );
    app.apply(CoreEvent::Shell(ShellEvent::StatusApiPortInUse(
        port_in_use,
    )));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::DesktopSettings)),
    );
    app
}

/// How far the companion goldens wheel Settings → Desktop: past its end, so the page stops at
/// its bottom with Companion apps whole (the section is under "Desktop window", below the
/// fold of the 720 px window).
const COMPANION_APPS_SCROLL: f32 = 1500.0;

/// Companion apps with "Let companion apps control your voice" on (spec §11, §18 Q7), the
/// page scrolled to it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_companion_control_matches_golden() {
    let app = settings_companion(true, None);
    let image = render_scrolled(&app, COMPANION_APPS_SCROLL);
    assert_matches_golden("settings_companion_control", &image, DEFAULT_TOLERANCE);
}

/// Companion apps while another program holds port 21863: the original's warning first under
/// the switch, in `--status-warning` (`DesktopStatusApiSection.tsx`, `PORT_IN_USE_DESCRIPTOR`),
/// the page scrolled to it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_companion_port_in_use_matches_golden() {
    let app = settings_companion(false, Some(21863));
    let image = render_scrolled(&app, COMPANION_APPS_SCROLL);
    assert_matches_golden("settings_companion_port_in_use", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario with the local settings loaded and Settings → Keybinds open (Desktop
/// shell 36; `KeybindsTab.tsx`), after `edit` changed the bindings.
fn keybinds_settings(edit: impl FnOnce(&mut App)) -> App {
    let mut app = basic_scenario();
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings: flaxative_core::LocalSettings::new(uuid::Uuid::nil(), "token".to_owned()),
            cached_ready: None,
        },
    ));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Keybinds)),
    );
    edit(&mut app);
    app
}

/// A key combo of the recorder: the key by DOM code and name, global.
fn recorded(code: &str, key: &str) -> flaxative_core::shell::KeyCombo {
    flaxative_core::shell::KeyCombo {
        code: Some(code.to_owned()),
        key: key.to_owned(),
        global: true,
        ..flaxative_core::shell::KeyCombo::default()
    }
}

/// Records `combo` for `action` through the page's messages.
fn record(
    app: &mut App,
    action: flaxative_core::shell::ShortcutAction,
    combo: flaxative_core::shell::KeyCombo,
) {
    use flaxative_core::shell::{KeybindAction, ShellAction};
    user(
        app,
        UserAction::Shell(ShellAction::Keybind(KeybindAction::Record(action))),
    );
    user(
        app,
        UserAction::Shell(ShellAction::Keybind(KeybindAction::Captured(combo))),
    );
}

/// Settings → Keybinds with the defaults (Desktop shell 36): "Custom shortcuts", a card per
/// action with its key caps, the "Global shortcut" switch of the global-capable ones, "Add
/// shortcut"; push-to-talk bound to F8 (so "Reset to defaults" shows).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_keybinds_matches_golden() {
    let app = keybinds_settings(|app| {
        record(
            app,
            flaxative_core::shell::ShortcutAction::PushToTalk,
            recorded("F8", "F8"),
        );
    });
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_keybinds", &image, DEFAULT_TOLERANCE);
}

/// The recorder open for "Push to talk" (`KeybindEditorPopout`): "Edit shortcut", "Press a
/// key or mouse button to bind. Escape cancels.", the red "Press a shortcut…" box, "Done".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_keybinds_recording_matches_golden() {
    use flaxative_core::shell::{KeybindAction, ShellAction, ShortcutAction};
    let app = keybinds_settings(|app| {
        user(
            app,
            UserAction::Shell(ShellAction::Keybind(KeybindAction::Record(
                ShortcutAction::PushToTalk,
            ))),
        );
    });
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_keybinds_recording", &image, DEFAULT_TOLERANCE);
}

/// F9 bound to "Toggle mute" next to its Ctrl+Shift+M and to "Toggle deafen": both rows say
/// "Conflicts with …" in `--accent-warning` (`CustomKeybindsList.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_keybinds_conflict_matches_golden() {
    use flaxative_core::shell::ShortcutAction;
    let app = keybinds_settings(|app| {
        record(app, ShortcutAction::ToggleMute, recorded("F9", "F9"));
        record(app, ShortcutAction::ToggleDeafen, recorded("F9", "F9"));
    });
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_keybinds_conflict", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario with the machine's settings loaded and Settings → Notifications open
/// (Desktop shell 39), after `actions`.
fn notifications_settings(
    actions: impl IntoIterator<Item = flaxative_core::shell::NotificationPrefsAction>,
) -> App {
    use flaxative_core::{LocalSettings, PersistResult, ShellAction};
    let mut app = basic_scenario();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(uuid::Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    for action in actions {
        user(
            &mut app,
            UserAction::Shell(ShellAction::NotificationPrefs(action)),
        );
    }
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Notifications)),
    );
    app
}

/// Settings → Notifications (Desktop shell 39; `notifications_tab/*.tsx`): General with the
/// desktop notifications and unread badge switches and the inactive timeout at 10 minutes,
/// Mention preference's five radios, the top of Sounds with the master volume at 150 % and
/// its reset button.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_notifications_matches_golden() {
    use flaxative_core::shell::NotificationPrefsAction;
    let app = notifications_settings([NotificationPrefsAction::SetMasterVolume(150)]);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_notifications", &image, DEFAULT_TOLERANCE);
}

/// The same page scrolled to its end with "Disable all notification sounds" on: the slider,
/// the common sounds' switches off and disabled with their "Preview sound" links greyed,
/// "Show more sound effects" under the list (`NotificationsTabSounds.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_notifications_sounds_disabled_matches_golden() {
    use flaxative_core::shell::NotificationPrefsAction;
    let app = notifications_settings([NotificationPrefsAction::SetAllSoundsDisabled(true)]);
    let image = render_scrolled(&app, COMPANION_APPS_SCROLL);
    // The golden's name stays on the call's line: `screenshot_suite.rs` reads it there.
    #[rustfmt::skip]
    assert_matches_golden("settings_notifications_sounds_disabled", &image, DEFAULT_TOLERANCE);
}

/// How far the "System-wide shortcuts" goldens scroll Settings → Keybinds: past most of
/// "Custom shortcuts" (longer where the rows carry the system-wide hints), so the section
/// shows whole. The short sections stop before the default shortcuts with arrow keys: their
/// ▲▼◀▶ caps fall back to the machine's fonts, which differ from the CI image's.
const SYSTEM_SHORTCUTS_SCROLL_BOUND: f32 = 1250.0;
const SYSTEM_SHORTCUTS_SCROLL_HYPRLAND: f32 = 1100.0;
const SYSTEM_SHORTCUTS_SCROLL_NOT_SET_UP: f32 = 800.0;
const SYSTEM_SHORTCUTS_SCROLL_NO_HINTS: f32 = 600.0;

/// Settings → Keybinds with the shortcut back end's environment `env` reported, then the
/// portal's answers `updates` (Desktop shell 37; `SystemShortcutsSection.tsx`).
fn system_shortcuts_settings(
    consent: flaxative_core::shell::PortalConsent,
    env: flaxative_core::shell::Env,
    updates: Vec<flaxative_core::shell::PortalUpdate>,
) -> App {
    use flaxative_core::shell::ShellEvent;
    let mut app = keybinds_settings(|_| {});
    if let Some(settings) = std::sync::Arc::make_mut(&mut app.machine).settings.as_mut() {
        settings.shell.portal_consent = consent;
    }
    app.apply(CoreEvent::Shell(ShellEvent::Environment(env)));
    for update in updates {
        app.apply(CoreEvent::Shell(ShellEvent::Portal(update)));
    }
    app
}

/// A Wayland session on `desktop` with the `GlobalShortcuts` portal, version 2.
fn wayland_env(desktop: flaxative_core::shell::Desktop) -> flaxative_core::shell::Env {
    use flaxative_core::shell::{Env, PortalSupport, SessionType};
    Env {
        portal: PortalSupport::V2,
        ..Env::linux(SessionType::Wayland, desktop)
    }
}

/// The portal's session opened, the app id registered, nothing listed.
fn portal_opened_update() -> flaxative_core::shell::PortalUpdate {
    flaxative_core::shell::PortalUpdate::Opened {
        version: 2,
        registered: true,
        listed: Vec::new(),
    }
}

/// The desktop bound push-to-talk to F8 and toggle mute to Ctrl+Alt+M.
fn portal_bound_update() -> flaxative_core::shell::PortalUpdate {
    use flaxative_core::shell::{PortalBindOutcome, PortalShortcut, PortalUpdate, ShortcutAction};
    PortalUpdate::Bind(PortalBindOutcome::Bound(vec![
        PortalShortcut {
            action: ShortcutAction::PushToTalk,
            trigger: Some("F8".to_owned()),
        },
        PortalShortcut {
            action: ShortcutAction::ToggleMute,
            trigger: Some("Ctrl+Alt+M".to_owned()),
        },
    ]))
}

/// KDE Plasma 6 on Wayland, the portal open and not set up: the `WarningAlert` "System-wide
/// shortcuts" with the original's text and "Set up", between "Custom shortcuts" and "Default
/// shortcuts" (Desktop shell 37).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn system_shortcuts_not_set_up_matches_golden() {
    use flaxative_core::shell::{Desktop, PortalConsent};
    let app = system_shortcuts_settings(
        PortalConsent::Unset,
        wayland_env(Desktop::Kde { major: 6 }),
        vec![portal_opened_update()],
    );
    let image = render_scrolled(&app, SYSTEM_SHORTCUTS_SCROLL_NOT_SET_UP);
    assert_matches_golden("system_shortcuts_not_set_up", &image, DEFAULT_TOLERANCE);
}

/// KDE Plasma 6 bound with a readable keyboard: the bound shortcuts with "F8" and
/// "Ctrl+Alt+M" as key caps and "Not assigned" for the rest, "Change in system settings",
/// where to change the keys, the notes with the KDE push-to-talk recommendation, "Use direct
/// input device access" (Desktop shell 37).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn system_shortcuts_bound_kde_matches_golden() {
    use flaxative_core::shell::{Desktop, Env, PortalConsent};
    let app = system_shortcuts_settings(
        PortalConsent::Granted,
        Env {
            keyboard_readable: true,
            ..wayland_env(Desktop::Kde { major: 6 })
        },
        vec![portal_opened_update(), portal_bound_update()],
    );
    let image = render_scrolled(&app, SYSTEM_SHORTCUTS_SCROLL_BOUND);
    assert_matches_golden("system_shortcuts_bound_kde", &image, DEFAULT_TOLERANCE);
}

/// Hyprland bound: the Hyprland text, where to bind the keys, the `hyprland.lua` and
/// `hyprland.conf` lines with "Copy lines" (Desktop shell 37).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn system_shortcuts_hyprland_matches_golden() {
    use flaxative_core::shell::{Desktop, PortalConsent};
    let app = system_shortcuts_settings(
        PortalConsent::Granted,
        wayland_env(Desktop::Hyprland),
        vec![portal_opened_update(), portal_bound_update()],
    );
    let image = render_scrolled(&app, SYSTEM_SHORTCUTS_SCROLL_HYPRLAND);
    assert_matches_golden("system_shortcuts_hyprland", &image, DEFAULT_TOLERANCE);
}

/// A desktop whose portal refused the bind: "This desktop doesn't offer system-wide
/// shortcuts. …" with "Check again" (Desktop shell 37).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn system_shortcuts_unsupported_matches_golden() {
    use flaxative_core::shell::{Desktop, PortalBindOutcome, PortalConsent, PortalUpdate};
    let app = system_shortcuts_settings(
        PortalConsent::Granted,
        wayland_env(Desktop::Other),
        vec![
            portal_opened_update(),
            PortalUpdate::Bind(PortalBindOutcome::Denied),
        ],
    );
    let image = render_scrolled(&app, SYSTEM_SHORTCUTS_SCROLL_NO_HINTS);
    assert_matches_golden("system_shortcuts_unsupported", &image, DEFAULT_TOLERANCE);
}

/// GNOME on Wayland with a readable keyboard and direct input on: the keyboard is read
/// directly, so no portal state shows, only "Use direct input device access" on with "Lets
/// Flaxative read your keyboard directly. Turn this off to set up shortcuts through your
/// desktop instead." (Desktop shell 37).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn system_shortcuts_direct_input_matches_golden() {
    use flaxative_core::shell::{Desktop, Env, PortalConsent, SessionType};
    let mut app = system_shortcuts_settings(
        PortalConsent::Unset,
        Env {
            keyboard_readable: true,
            ..Env::linux(SessionType::Wayland, Desktop::Gnome)
        },
        Vec::new(),
    );
    if let Some(settings) = std::sync::Arc::make_mut(&mut app.machine).settings.as_mut() {
        settings.shell.direct_input = true;
    }
    let image = render_scrolled(&app, SYSTEM_SHORTCUTS_SCROLL_NO_HINTS);
    assert_matches_golden("system_shortcuts_direct_input", &image, DEFAULT_TOLERANCE);
}

/// Settings → Voice & video with push-to-talk on, a key recorded, on GNOME with the portal
/// not set up: the hint under the key ("This key works while Flaxative is focused. …") and the
/// `WarningAlert` "Push-to-talk only works while Flaxative is focused until you set up
/// system-wide shortcuts." with "Set up" under the controls (Desktop shell 37;
/// `SystemShortcutsPushToTalkAlert`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_ptt_notice_matches_golden() {
    use flaxative_core::shell::{Desktop, PortalConsent};
    use flaxative_core::voice::{TransmitMode, VoiceSettingChange};
    let mut app = system_shortcuts_settings(
        PortalConsent::Unset,
        wayland_env(Desktop::Gnome),
        vec![portal_opened_update()],
    );
    for change in [
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
        VoiceSettingChange::PttKey(Some("KeyF".to_owned())),
    ] {
        user(&mut app, UserAction::SetVoiceSetting(change));
    }
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    let image = render_scrolled(&app, VOICE_PTT_NOTICE_SCROLL);
    assert_matches_golden("voice_ptt_notice", &image, DEFAULT_TOLERANCE);
}

/// How far `voice_ptt_notice` scrolls Voice & video: to the push-to-talk controls.
const VOICE_PTT_NOTICE_SCROLL: f32 = 300.0;

// --- Camera tiles (Camera plan, Task 13; spec §10.2) ------------------------------------

/// The call of `call_view_4` with the cameras of `cameras` on (each `(user, connection,
/// receiving)`: published, shown and, when `receiving`, its first frame of the camera test
/// pattern on the `FrameBus`). Never a real camera: `TestPattern::camera` frames.
fn hangout_with_cameras(cameras: &[(u64, &str, bool)]) -> (App, Local) {
    use flaxative_core::voice::camera::CameraAction;
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;

    let mut app = in_hangout_call();
    let mut frames = Vec::new();
    for &(user_id, connection, receiving) in cameras {
        let mut state = voice_state(user_id, connection);
        if user_id == BOB {
            state["self_mute"] = true.into();
            state["self_deaf"] = true.into();
        }
        state["self_video"] = true.into();
        voice_update(&mut app, state);
        let identity = format!("user_{user_id}_{connection}");
        let sid = format!("TR_cam_{connection}");
        app.apply(CoreEvent::Voice(VoiceEvent::ParticipantJoined {
            identity: identity.clone(),
        }));
        app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
            identity: identity.clone(),
            sid: sid.clone(),
            source: TrackSource::Camera,
        }));
        if receiving {
            frames.push((identity, sid));
        }
    }
    user(
        &mut app,
        UserAction::Camera(CameraAction::SetShown(
            cameras
                .iter()
                .map(|&(_, connection, _)| connection.to_owned())
                .collect(),
        )),
    );
    // The frames arrive once the cameras are received.
    for (identity, sid) in &frames {
        app.apply(CoreEvent::Voice(VoiceEvent::VideoFrameInfo {
            identity: identity.clone(),
            sid: sid.clone(),
            width: 1280,
            height: 720,
        }));
    }
    let local = local_for(&app);
    for ((_, sid), n) in frames.into_iter().zip(11..) {
        local.media.frames.publish(
            VideoKey::Remote { sid },
            TestPattern::camera(1280, 720).frame(n),
        );
    }
    (app, local)
}

/// The own camera on: the voice state says so, and its pictures are on the `FrameBus`.
fn own_camera_on(app: &mut App, local: &Local) {
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;

    let mut me = voice_state(CHARLIE, "amber-kestrel");
    me["self_video"] = true.into();
    voice_update(app, me);
    local.media.frames.publish(
        VideoKey::LocalCamera,
        TestPattern::camera(1280, 720).frame(4),
    );
}

/// Ada's desktop with its camera on and received: the camera test pattern (frame 11, its
/// marker on the left as sent) fills her tile under her name plate and the "⋯" button.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn camera_tile_video_matches_golden() {
    let (app, local) = hangout_with_cameras(&[(ADA, "brisk-marten", true)]);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("camera_tile_video", &image, DEFAULT_TOLERANCE);
}

/// The own camera on with "Mirror camera" on (the default): the test pattern's marker on the
/// right, as in a mirror; no "⋯" on the own tile.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn camera_tile_own_mirrored_matches_golden() {
    let mut app = in_hangout_call();
    let local = local_for(&app);
    own_camera_on(&mut app, &local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("camera_tile_own_mirrored", &image, DEFAULT_TOLERANCE);
}

/// Relay's camera published and shown, no frame yet: the "Camera loading" frame.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn camera_tile_loading_matches_golden() {
    let (app, local) = hangout_with_cameras(&[(BOB, "quiet-otter", false)]);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("camera_tile_loading", &image, DEFAULT_TOLERANCE);
}

/// The own camera on with "Show my own camera" off: "Camera hidden" and "Show camera".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn camera_tile_hidden_matches_golden() {
    use flaxative_core::voice::VoiceSettingChange;

    let mut app = in_hangout_call();
    let local = local_for(&app);
    own_camera_on(&mut app, &local);
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShowMyOwnCamera(false)),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("camera_tile_hidden", &image, DEFAULT_TOLERANCE);
}

/// Ada's camera with "Disable video locally": the slashed camera in `--status-danger` over
/// her avatar, dimmed.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn camera_tile_disabled_locally_matches_golden() {
    use flaxative_core::voice::camera::CameraAction;

    let (mut app, local) = hangout_with_cameras(&[(ADA, "brisk-marten", true)]);
    user(
        &mut app,
        UserAction::Camera(CameraAction::SetDisabledLocally {
            connection_id: "brisk-marten".to_owned(),
            disabled: true,
        }),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("camera_tile_disabled_locally", &image, DEFAULT_TOLERANCE);
}

/// The grid with cameras: the own camera mirrored, ada's desktop and relay received (frames
/// 11 and 12), ada's phone without a camera; the plates and the speaking ring over the video.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_grid_cameras_matches_golden() {
    let (mut app, local) =
        hangout_with_cameras(&[(ADA, "brisk-marten", true), (BOB, "quiet-otter", true)]);
    own_camera_on(&mut app, &local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("call_grid_cameras", &image, DEFAULT_TOLERANCE);
}

// --- Camera layout and menus (Camera plan, Task 16; spec §10.3) -------------------------

/// The cameras of `call_grid_cameras` (the own one mirrored, ada's desktop and relay
/// received) with ada's desktop pinned by "Focus this person".
fn camera_focus() -> (App, Local) {
    use flaxative_core::voice::camera::{CameraAction, ConnectionRef};

    let (mut app, mut local) =
        hangout_with_cameras(&[(ADA, "brisk-marten", true), (BOB, "quiet-otter", true)]);
    own_camera_on(&mut app, &local);
    user(
        &mut app,
        UserAction::Camera(CameraAction::Focus(ConnectionRef {
            user_id: Snowflake(ADA),
            connection_id: "brisk-marten".to_owned(),
        })),
    );
    local.call.sync(&app);
    (app, local)
}

/// "Focus this person" on ada's desktop: her camera (frame 11 of the camera test pattern)
/// in the 16:9 focus area with square corners and no stream header, the others in the mini
/// grid under the participants toggle, "Enter fullscreen" alone in the corner.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_focus_camera_matches_golden() {
    let (app, local) = camera_focus();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("call_focus_camera", &image, DEFAULT_TOLERANCE);
}

/// `call_focus_camera` in fullscreen: the camera over the members row and the bar, "Exit
/// fullscreen" without a volume control (a camera has none).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_focus_camera_fullscreen_matches_golden() {
    let (app, mut local) = camera_focus();
    local.call.fullscreen = true;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("call_focus_camera_fullscreen", &image, DEFAULT_TOLERANCE);
}

/// `call_focus_camera_fullscreen` with ten more cameras: the members row is wider than the
/// window and scrolls (scrollbar hidden), its first tiles from its start with the row's
/// inline padding (#998).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_focus_members_row_scrolls_matches_golden() {
    use flaxative_core::voice::camera::{CameraAction, ConnectionRef};

    let devices: Vec<String> = (0..10).map(|n| format!("bob-device-{n}")).collect();
    let mut cameras = vec![(ADA, "brisk-marten", true)];
    cameras.extend(devices.iter().map(|device| (BOB, device.as_str(), true)));
    let (mut app, mut local) = hangout_with_cameras(&cameras);
    user(
        &mut app,
        UserAction::Camera(CameraAction::Focus(ConnectionRef {
            user_id: Snowflake(ADA),
            connection_id: "brisk-marten".to_owned(),
        })),
    );
    local.call.sync(&app);
    local.call.fullscreen = true;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("call_focus_members_row_scrolls", &image, DEFAULT_TOLERANCE);
}

/// "Show non-video participants" off with the cameras of `call_grid_cameras`: the own
/// camera, ada's desktop and relay; ada's phone, without a camera, is left out.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_grid_video_only_matches_golden() {
    use flaxative_core::voice::VoiceSettingChange;

    let (mut app, local) =
        hangout_with_cameras(&[(ADA, "brisk-marten", true), (BOB, "quiet-otter", true)]);
    own_camera_on(&mut app, &local);
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::ShowNonVideoParticipants(false)),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("call_grid_video_only", &image, DEFAULT_TOLERANCE);
}

/// The bar's "More options" open over the cameras of `call_grid_cameras`: "Grid view",
/// "Show my own camera" (checked) and "Show non-video participants" (checked)
/// (`VoiceSettingsMenus.tsx:757-819`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn more_options_camera_matches_golden() {
    let (mut app, mut local) =
        hangout_with_cameras(&[(ADA, "brisk-marten", true), (BOB, "quiet-otter", true)]);
    own_camera_on(&mut app, &local);
    local.call.sync(&app);
    local.call.more_options = Some(iced::Point::new(820.0, 560.0));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("more_options_camera", &image, DEFAULT_TOLERANCE);
}

/// "Show my own camera" turned off: "Hide your own camera?" with its description, "Don't
/// ask me again", "Cancel" and "Hide" over the call (`HideOwnCameraConfirmModal`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn hide_own_camera_modal_matches_golden() {
    let mut app = in_hangout_call();
    let mut local = local_for(&app);
    own_camera_on(&mut app, &local);
    local.call.sync(&app);
    local.call.hide_own_camera =
        Some(flaxative_ui::screens::main::modals::hide_own_camera::State::default());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("hide_own_camera_modal", &image, DEFAULT_TOLERANCE);
}

/// Ada's participant menu opened from her camera tile: after her local controls "Focus this
/// device" (she is in from two devices) and "Disable video locally", then "Show non-video participants" before the
/// moderation (`VoiceParticipantMenuData.tsx:480-528,895-929,1365-1379`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn participant_menu_camera_matches_golden() {
    let (app, mut local) = hangout_with_cameras(&[(ADA, "brisk-marten", true)]);
    local.call.sync(&app);
    local.participant_menu = Some(flaxative_ui::screens::main::participant_menu::State {
        user_id: Snowflake(ADA),
        connection_id: Some("brisk-marten".to_owned()),
        position: iced::Point::new(420.0, 120.0),
        submenu: None,
        surface: flaxative_ui::screens::main::participant_menu::Surface::CallTile,
    });
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("participant_menu_camera", &image, DEFAULT_TOLERANCE);
}

// --- Camera buttons, menu and preview (Camera plan, Task 14; spec §10.1, §11) ------------

/// The camera's capture backend answers as the fake would: the first frame of the capture
/// that was asked for.
fn camera_started(app: &mut App) -> Vec<flaxative_core::Effect> {
    use flaxative_core::voice::camera::CameraEvent;
    app.apply(CoreEvent::Camera(CameraEvent::Started {
        width: 1280,
        height: 720,
        fps: 30,
    }))
}

/// The call of `call_view_4` with the own camera turned on through the store: previewed,
/// its first frame, "Turn on camera", the room's confirmation and the gateway's echo; the
/// camera test pattern on the `FrameBus` (never a camera).
fn hangout_camera_on() -> (App, Local) {
    use flaxative_core::Effect;
    use flaxative_core::voice::VoiceCommand;
    use flaxative_core::voice::camera::CameraAction;
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;

    let mut app = in_hangout_call();
    user(&mut app, UserAction::Camera(CameraAction::OpenPreview));
    camera_started(&mut app);
    let effects = app.apply(CoreEvent::User(UserAction::Camera(CameraAction::TurnOn)));
    user(&mut app, UserAction::Camera(CameraAction::ClosePreview));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Voice(VoiceCommand::PublishCamera { id, .. }) => Some(*id),
            _ => None,
        })
        .expect("the camera is published");
    app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
        sid: "TR_my_camera".to_owned(),
        source: TrackSource::Camera,
        publication: LocalPublication::Camera(id),
    }));
    let mut me = voice_state(CHARLIE, "amber-kestrel");
    me["self_video"] = true.into();
    voice_update(&mut app, me);
    assert!(app.voice.camera.is_published());
    let local = local_for(&app);
    local.media.frames.publish(
        VideoKey::LocalCamera,
        TestPattern::camera(1280, 720).frame(4),
    );
    (app, local)
}

/// The control bar with the camera off: the slashed camera, neutral, with its caret.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn control_bar_camera_off_matches_golden() {
    let app = in_hangout_call();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("control_bar_camera_off", &image, DEFAULT_TOLERANCE);
}

/// The control bar with the camera on: the camera in `--vc-success` on its green
/// background (`.buttonCameraOn`), the own tile mirrored.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn control_bar_camera_on_matches_golden() {
    let (app, local) = hangout_camera_on();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("control_bar_camera_on", &image, DEFAULT_TOLERANCE);
}

/// The control bar with the camera refused: no STREAM in #Hangout (ada owns "Forked"), the
/// button at 45 %.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn control_bar_camera_disabled_matches_golden() {
    let mut app = in_hangout_call();
    let ready: Value = serde_json::from_str(READY).expect("the READY fixture");
    let mut guild = ready["d"]["guilds"][0]["properties"].clone();
    guild["owner_id"] = json!(ADA.to_string());
    app.apply(CoreEvent::Gateway(dispatch_update(guild)));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("control_bar_camera_disabled", &image, DEFAULT_TOLERANCE);
}

fn dispatch_update(guild: Value) -> fluxer_proto::GatewayEvent {
    fluxer_proto::GatewayEvent::from_dispatch("GUILD_UPDATE", guild).expect("a guild update")
}

/// The camera menu of the control bar's caret: two cameras listed, the "Camera" submenu open
/// with "Default" chosen (its hint the first camera), "Mirror camera" checked, "Preview
/// camera", "Video settings".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn camera_menu_matches_golden() {
    use flaxative_core::voice::DeviceId;
    use flaxative_core::voice::camera::{CameraDeviceInfo, CameraEvent};
    use flaxative_ui::screens::main::call::camera_menu::{MenuOrigin, MenuState};

    let mut app = in_hangout_call();
    app.apply(CoreEvent::Camera(CameraEvent::Devices(vec![
        CameraDeviceInfo {
            id: DeviceId("/dev/v4l/by-id/usb-Acme_Webcam-video-index0".to_owned()),
            name: "Acme Webcam".to_owned(),
        },
        CameraDeviceInfo {
            id: DeviceId("/dev/v4l/by-id/usb-Elgato_Cam_Link_4K-video-index0".to_owned()),
            name: "Cam Link 4K".to_owned(),
        },
    ])));
    let mut local = local_for(&app);
    local.camera.menu = Some(MenuState {
        origin: MenuOrigin::ControlBar,
        anchor: iced::Point::new(611.0, 480.0),
        submenu: Some(0),
    });
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("camera_menu", &image, DEFAULT_TOLERANCE);
}

/// "Camera preview" with the picture: the camera test pattern mirrored ("Mirror camera"
/// on), "Turn on camera" enabled.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn camera_preview_matches_golden() {
    use flaxative_core::voice::camera::CameraAction;
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;

    let mut app = in_hangout_call();
    user(&mut app, UserAction::Camera(CameraAction::OpenPreview));
    camera_started(&mut app);
    let local = local_for(&app);
    local.media.frames.publish(
        VideoKey::LocalCamera,
        TestPattern::camera(1280, 720).frame(2),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("camera_preview", &image, DEFAULT_TOLERANCE);
}

/// "Camera preview" before the first frame: "Initializing camera..." over black.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn camera_preview_initializing_matches_golden() {
    use flaxative_core::voice::camera::CameraAction;

    let mut app = in_hangout_call();
    user(&mut app, UserAction::Camera(CameraAction::OpenPreview));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("camera_preview_initializing", &image, DEFAULT_TOLERANCE);
}

/// "Camera preview" when the camera is held by another program: "Camera error" and the "in
/// use" line in the picture's place.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn camera_preview_error_matches_golden() {
    use flaxative_core::voice::camera::{CameraAction, CameraEvent, CameraFailure};

    let mut app = in_hangout_call();
    user(&mut app, UserAction::Camera(CameraAction::OpenPreview));
    app.apply(CoreEvent::Camera(CameraEvent::Failed(CameraFailure::Busy)));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("camera_preview_error", &image, DEFAULT_TOLERANCE);
}

/// The voice panel away from the call (#general shown) with the camera on: the camera
/// button first in the media row, in `--status-online`.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_panel_camera_on_matches_golden() {
    let (mut app, _) = hangout_camera_on();
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_panel_camera_on", &image, DEFAULT_TOLERANCE);
}

/// The system refused the camera: "Camera permission required" over the call.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn camera_permission_modal_matches_golden() {
    use flaxative_core::voice::camera::{CameraAction, CameraEvent, CameraFailure};

    let mut app = in_hangout_call();
    user(&mut app, UserAction::Camera(CameraAction::Toggle));
    app.apply(CoreEvent::Camera(CameraEvent::Failed(
        CameraFailure::NotAllowed,
    )));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("camera_permission_modal", &image, DEFAULT_TOLERANCE);
}

// --- Settings → Voice & video, the camera group (Camera plan, Task 15; spec §10.4) --------

/// The basic scenario with Settings → Voice & video open and the backend's camera list
/// `devices` (names only; never a real camera).
fn video_settings(devices: &[(&str, &str)]) -> App {
    use flaxative_core::voice::DeviceId;
    use flaxative_core::voice::camera::{CameraDeviceInfo, CameraEvent};

    let mut app = basic_scenario();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    app.apply(CoreEvent::Camera(CameraEvent::Devices(
        devices
            .iter()
            .map(|(id, name)| CameraDeviceInfo {
                id: DeviceId((*id).to_owned()),
                name: (*name).to_owned(),
            })
            .collect(),
    )));
    app
}

/// Two cameras, as a laptop with a USB webcam lists them.
const TWO_CAMERAS: [(&str, &str); 2] = [
    (
        "/dev/v4l/by-id/usb-Logi-video-index0",
        "Logitech Webcam C920",
    ),
    ("/dev/v4l/by-id/usb-Int-video-index0", "Integrated Camera"),
];

/// The video section alone next to the navigation, laid out as the page lays out a panel
/// (it is far down the page), as `settings_screenshare`.
fn render_video_section(app: &App) -> image::RgbaImage {
    use flaxative_ui::screens::settings::voice_video::screenshare;
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, nav};
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row};
    use iced::{Fill, Padding};

    let model = settings::model(app);
    let section = screenshare::view(&screenshare::model(app)).map(SettingsMessage::ScreenShare);
    let page = container(container(section).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    render(view.map(flaxative_ui::UiMessage::Settings), SIZE)
}

/// Settings → Voice & video's video section with two cameras listed: the camera group above
/// the screen sharing group — "Camera" on "Default", "Mirror camera" on beside "Start camera
/// test and configure effects", "Camera quality" at 720p (`UserVideoTab.tsx:282-318`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_video_camera_matches_golden() {
    let app = video_settings(&TWO_CAMERAS);
    let image = render_video_section(&app);
    assert_matches_golden("settings_video_camera", &image, DEFAULT_TOLERANCE);
}

/// The same with no camera listed: "No camera found" and "Connect a camera and try again."
/// in place of the dropdown and the test button (`UserVideoTab.tsx:233-276`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_video_no_camera_matches_golden() {
    let app = video_settings(&[]);
    let image = render_video_section(&app);
    assert_matches_golden("settings_video_no_camera", &image, DEFAULT_TOLERANCE);
}

/// "Start camera test and configure effects" pressed: the "Camera preview" modal over the
/// settings, the camera test pattern (frame 4, `TestPattern::camera`) mirrored with "Mirror
/// camera" (its marker on the right), "Cancel" and no "Turn on camera"
/// (`CameraPreviewModal.tsx`, `showEnableCameraButton={false}`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_camera_test_matches_golden() {
    use flaxative_core::voice::camera::{CameraAction, CameraEvent};
    use flaxative_video::VideoKey;
    use flaxative_video::pattern::TestPattern;

    let mut app = video_settings(&TWO_CAMERAS);
    user(&mut app, UserAction::Camera(CameraAction::OpenPreview));
    app.apply(CoreEvent::Camera(CameraEvent::Started {
        width: 1280,
        height: 720,
        fps: 30,
    }));
    let local = local_for(&app);
    local.media.frames.publish(
        VideoKey::LocalCamera,
        TestPattern::camera(1280, 720).frame(4),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_camera_test", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario with the machine's settings loaded and Settings → Voice & video open,
/// the overlay's settings, availability and outputs as `setup` leaves them (Overlay plan
/// Task 11).
fn overlay_settings(setup: impl FnOnce(&mut App)) -> App {
    let mut app = basic_scenario();
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings: flaxative_core::LocalSettings::new(uuid::Uuid::nil(), "token".to_owned()),
            cached_ready: None,
        },
    ));
    setup(&mut app);
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    app
}

/// The basic scenario with Settings → Profile open and the profile form dirty (the display
/// name changed), as the store has it after an edit (Profile plan, Task 7). The page itself
/// is Task 9's.
fn settings_unsaved(error: Option<&str>, flash: u32) -> App {
    use flaxative_core::admin::form::Form;
    use flaxative_core::profile_edit::ProfileDraft;

    let mut app = basic_scenario();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let me = app.session.user().expect("logged in").clone();
    let mut form = Form::new(ProfileDraft::from_user(&me));
    form.draft.global_name = "Charlie D.".to_owned();
    form.error = error.map(str::to_owned);
    app.profile_edit.form = Some(form);
    app.profile_edit.flash = flash;
    app
}

/// The user settings with unsaved profile changes: the community settings' bar in the
/// header's place, "You have unsaved changes." with "Reset" and "Save changes"
/// (`SettingsModalHeader.tsx`, `UnsavedChangesBannerContent.tsx`; spec §8).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_unsaved_bar_matches_golden() {
    let app = settings_unsaved(None, 0);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_unsaved_bar", &image, DEFAULT_TOLERANCE);
}

/// The same after leaving was refused: the bar in `--status-danger` with white text for its
/// 300 ms (`useUnsavedChangesFlash.ts`). Drawn as the second frame, the count one higher
/// than in the first.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_unsaved_flash_matches_golden() {
    // With reduced motion the flash's colour is there at once, not 200 ms later (#777).
    flaxative_ui::screens::main::media::set_system_reduced_motion(Some(true));
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let calm = settings_unsaved(None, 0);
    let local = local_for(&calm);
    offscreen.render(view(&calm, &local), SIZE);
    let flashed = settings_unsaved(None, 1);
    let image = offscreen.render(view(&flashed, &local), SIZE);
    flaxative_ui::screens::main::media::set_system_reduced_motion(None);
    assert_matches_golden("settings_unsaved_flash", &image, DEFAULT_TOLERANCE);
}

/// The same after a failed save: the server's message under the bar's text in the danger
/// colour (spec §9).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_unsaved_error_matches_golden() {
    let app = settings_unsaved(
        // `fixtures/errors/profile_avatar_rate.json`'s message.
        Some("You've changed your avatar too often recently. Please try again in 27 minutes."),
        0,
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_unsaved_error", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario with Settings → Profile open (Profile plan, Task 9): this instance's
/// unique usernames, animated avatars granted and banners as `banner` says.
fn settings_profile_app(banner: bool) -> App {
    let mut app = basic_scenario();
    app.session.unique_usernames = true;
    let limits: fluxer_proto::limits::LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "avatar_max_size": 10 * 1024 * 1024,
            "feature_animated_avatar": 1,
            "feature_animated_banner": u8::from(banner),
            "max_bio_length": 320
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(limits));
    let effects = app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    // The badge preview answers as the server would (#1569): the Badges section lists the
    // badges held and the preview card draws the ones shown.
    let preview = effects.iter().find_map(|effect| match effect {
        flaxative_core::Effect::Api {
            id,
            req: flaxative_core::ApiRequest::PreviewProfileBadges(_),
        } => Some(*id),
        _ => None,
    });
    if let Some(id) = preview {
        let answer: fluxer_proto::models::ProfileBadgePreview = serde_json::from_str(include_str!(
            "../../../fixtures/rest/profile_badge_preview.json"
        ))
        .expect("badge preview fixture");
        app.apply(CoreEvent::Api(
            flaxative_core::ApiResult::ProfileBadgePreview {
                id,
                preview: Box::new(answer),
            },
        ));
    }
    app
}

/// The overlay section alone next to the navigation (it is the last of the page), laid out
/// as the page lays out a panel, its notes and descriptions those of `platform`.
fn render_overlay_section(
    app: &App,
    platform: flaxative_ui::screens::settings::voice_video::overlay::Platform,
) -> image::RgbaImage {
    use flaxative_ui::screens::settings::voice_video::overlay;
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, nav};
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row};
    use iced::{Fill, Padding};

    let model = settings::model(app);
    let section = overlay::view(&overlay::model_for(app, platform)).map(SettingsMessage::Overlay);
    let page = container(container(section).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    render(view.map(flaxative_ui::UiMessage::Settings), SIZE)
}

/// `Set` of an overlay setting, as the section sends it.
fn overlay_set(app: &mut App, change: flaxative_core::overlay::OverlaySettingChange) {
    user(
        app,
        UserAction::Overlay(flaxative_core::overlay::OverlayAction::Set(change)),
    );
}

/// What the overlay runtime reports.
fn overlay_event(app: &mut App, event: flaxative_core::overlay::OverlayEvent) {
    app.apply(CoreEvent::Overlay(event));
}

/// Settings → Voice & video → Overlay on Linux, as a fresh profile has it (Overlay plan Task
/// 11, spec §9): the switch off, so every control but the switch and "Show a preview" is
/// disabled; the defaults (top left, medium, 85 %, everyone, only while not focused, the
/// three switches on, "Show in screen captures" off with the Linux description), "Toggle
/// with Ctrl+Shift+O".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_overlay_off_matches_golden() {
    use flaxative_ui::screens::settings::voice_video::overlay::Platform;
    let app = overlay_settings(|_| {});
    let image = render_overlay_section(&app, Platform::Linux);
    assert_matches_golden("settings_overlay_off", &image, DEFAULT_TOLERANCE);
}

/// The same turned on with the layer-shell back end ready and two outputs: every control
/// enabled, "Display" on "Automatic", bottom right at 70 %, only people speaking.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_overlay_on_matches_golden() {
    use flaxative_core::overlay::{
        CaptureExclusion, OverlayAvailability, OverlayBackend, OverlayCorner, OverlayEvent,
        OverlayList, OverlayOutput, OverlaySettingChange,
    };
    use flaxative_ui::screens::settings::voice_video::overlay::Platform;
    let app = overlay_settings(|app| {
        for change in [
            OverlaySettingChange::Enabled(true),
            OverlaySettingChange::Corner(OverlayCorner::BottomRight),
            OverlaySettingChange::Opacity(70),
            OverlaySettingChange::List(OverlayList::SpeakingOnly),
        ] {
            overlay_set(app, change);
        }
        overlay_event(
            app,
            OverlayEvent::Availability(OverlayAvailability::Ready {
                backend: OverlayBackend::LayerShell,
                experimental: false,
                exclusion: CaptureExclusion::NotSupported,
            }),
        );
        let output = |name: &str, x: i32| OverlayOutput {
            name: name.to_owned(),
            x,
            y: 0,
            width: 1920,
            height: 1080,
        };
        overlay_event(
            app,
            OverlayEvent::Outputs(vec![output("DP-1", 0), output("HDMI-A-1", 1920)]),
        );
    });
    let image = render_overlay_section(&app, Platform::Linux);
    assert_matches_golden("settings_overlay_on", &image, DEFAULT_TOLERANCE);
}

/// The same in a gamescope session (Steam Deck Game Mode): the reason under the switch,
/// which cannot be turned on, and "Show a preview" disabled (spec §6.4).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_overlay_unavailable_matches_golden() {
    use flaxative_core::overlay::{OverlayAvailability, OverlayEvent, Unavailable};
    use flaxative_ui::screens::settings::voice_video::overlay::Platform;
    let app = overlay_settings(|app| {
        overlay_event(
            app,
            OverlayEvent::Availability(OverlayAvailability::Unavailable(
                Unavailable::GamescopeSession,
            )),
        );
    });
    let image = render_overlay_section(&app, Platform::Linux);
    assert_matches_golden("settings_overlay_unavailable", &image, DEFAULT_TOLERANCE);
}

/// The same turned on with the X11 back end through XWayland on GNOME: "Experimental on
/// GNOME" under the switch (spec §18 Q11); one output, so no "Display".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_overlay_experimental_matches_golden() {
    use flaxative_core::overlay::{
        CaptureExclusion, OverlayAvailability, OverlayBackend, OverlayEvent, OverlaySettingChange,
    };
    use flaxative_ui::screens::settings::voice_video::overlay::Platform;
    let app = overlay_settings(|app| {
        overlay_set(app, OverlaySettingChange::Enabled(true));
        overlay_event(
            app,
            OverlayEvent::Availability(OverlayAvailability::Ready {
                backend: OverlayBackend::X11,
                experimental: true,
                exclusion: CaptureExclusion::NotSupported,
            }),
        );
    });
    let image = render_overlay_section(&app, Platform::Linux);
    assert_matches_golden("settings_overlay_experimental", &image, DEFAULT_TOLERANCE);
}

/// A generated pattern picture, `width` × `height`, as a PNG file.
fn pattern_png(width: u32, height: u32) -> Vec<u8> {
    let picture = ::image::RgbaImage::from_fn(width, height, |x, y| {
        let red = u8::try_from(x * 255 / width.max(1)).unwrap_or(255);
        let green = u8::try_from(y * 255 / height.max(1)).unwrap_or(255);
        let ring = u8::from((x / 16 + y / 16) % 2 == 1) * 60;
        ::image::Rgba([red, green, 160 + ring, 255])
    });
    let mut bytes = Vec::new();
    ::image::DynamicImage::ImageRgba8(picture)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            ::image::ImageFormat::Png,
        )
        .expect("encode");
    bytes
}

/// Picks `bytes` as the avatar through the page, as the shell answers it (the dialog, the
/// read), then sends `then` to the crop step; the store takes what comes out.
fn pick_avatar(
    app: &mut App,
    local: &mut Local,
    bytes: Vec<u8>,
    then: Option<flaxative_ui::screens::main::dms::group_settings::Message>,
) {
    pick_image(
        app,
        local,
        flaxative_core::profile_edit::ImageSlot::Avatar,
        bytes,
        then,
    );
}

/// Picks `bytes` as the profile's `slot` picture, then sends `then` to its crop step.
fn pick_image(
    app: &mut App,
    local: &mut Local,
    slot: flaxative_core::profile_edit::ImageSlot,
    bytes: Vec<u8>,
    then: Option<flaxative_ui::screens::main::dms::group_settings::Message>,
) {
    use flaxative_core::chat::port::{FileRef, FileSource};
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, Outcome, profile};

    let file = FileRef {
        id: 901,
        source: FileSource::Path("/tmp/avatar.png".into()),
        name: "avatar.png".to_owned(),
        size: bytes.len() as u64,
        content_type: "image/png".to_owned(),
    };
    let mut messages = vec![
        profile::Message::Picked(slot, Some(file.clone())),
        profile::Message::Read {
            slot,
            file,
            bytes: Some(std::sync::Arc::new(bytes)),
        },
    ];
    messages.extend(then.map(profile::Message::Crop));
    for message in messages {
        let message = SettingsMessage::Profile(message);
        settings::apply_local(&mut local.settings, &message);
        if let Outcome::Action(action) = settings::update_with(&mut local.settings, message, app) {
            app.apply(CoreEvent::User(action));
        }
    }
}

/// Settings → Profile, clean: the form beside its preview at 1280 px, the own avatar on the
/// accent colour's banner (`MP/MyProfileTab.tsx:832-976`, `MyProfileTab.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_matches_golden() {
    let app = settings_profile_app(true);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_profile", &image, DEFAULT_TOLERANCE);
}

/// Settings → Profile of an unclaimed account without a password (#1099): the "Unclaimed
/// account" alert above the form, "Set a password to edit your profile." in the section's
/// description, every field and button disabled (`MyProfileTab.tsx:742-786`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_unclaimed_matches_golden() {
    let mut app = settings_profile_app(true);
    let mut me = app.session.user().expect("logged in").clone();
    me.account_tier = Some("unclaimed".to_owned());
    me.verification_need = Some("password".to_owned());
    app.session.username_sign_in = false;
    if me.email.is_none() {
        me.email = Some("charlie@example.com".to_owned());
    }
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::Me(Box::new(me))));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_profile_unclaimed", &image, DEFAULT_TOLERANCE);
}

/// The draft of a session of edits: pronouns, a bio, another accent colour and a picked
/// avatar (generated quadrants, "Skip cropping"): the bar in the header, the preview showing
/// all of it.
fn settings_profile_dirty() -> (App, Local) {
    use flaxative_core::profile_edit::{ProfileAction, ProfileField};
    use flaxative_ui::screens::main::dms::group_settings::Message as Crop;

    let mut app = settings_profile_app(true);
    for field in [
        ProfileField::Pronouns("they/them".to_owned()),
        ProfileField::Bio("Building a native client, one frame at a time.".to_owned()),
        ProfileField::AccentColor(Some(0x003B_A55C)),
    ] {
        app.apply(CoreEvent::User(UserAction::Profile(ProfileAction::Edit(
            field,
        ))));
    }
    let mut local = local_for(&app);
    // Flat quadrants at the avatar's own size: a picture that every renderer scales and
    // samples alike (a fine pattern scaled to 80 px differs from lavapipe on a GPU).
    let quadrants = {
        let picture = ::image::RgbaImage::from_fn(80, 80, |x, y| match (x < 40, y < 40) {
            (true, true) => ::image::Rgba([235, 120, 60, 255]),
            (false, true) => ::image::Rgba([60, 160, 235, 255]),
            (true, false) => ::image::Rgba([90, 200, 120, 255]),
            (false, false) => ::image::Rgba([240, 210, 80, 255]),
        });
        let mut bytes = Vec::new();
        ::image::DynamicImage::ImageRgba8(picture)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                ::image::ImageFormat::Png,
            )
            .expect("encode");
        bytes
    };
    pick_avatar(&mut app, &mut local, quadrants, Some(Crop::CropSkip));
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_dirty_matches_golden() {
    let (app, local) = settings_profile_dirty();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_profile_dirty", &image, DEFAULT_TOLERANCE);
}

/// "Profile local time"'s modal over the page (#1094, `TimezoneProfileSettingsModal`): a zone
/// chosen, shown to friends only.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_local_time_matches_golden() {
    use flaxative_core::profile_edit::{ProfileAction, ProfileField};
    use fluxer_proto::{PROFILE_FIELD_EVERYONE, PROFILE_FIELD_FRIENDS};

    let mut app = settings_profile_app(true);
    for field in [
        ProfileField::Timezone(Some("Europe/Paris".to_owned())),
        ProfileField::TimezonePrivacy {
            flag: PROFILE_FIELD_EVERYONE,
            on: false,
        },
        ProfileField::TimezonePrivacy {
            flag: PROFILE_FIELD_FRIENDS,
            on: true,
        },
    ] {
        app.apply(CoreEvent::User(UserAction::Profile(ProfileAction::Edit(
            field,
        ))));
    }
    let mut local = local_for(&app);
    local.settings.profile.local_time = true;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_profile_local_time", &image, DEFAULT_TOLERANCE);
}

/// Below 1024 px the form and the preview stack, the preview centred under the form; the
/// page scrolls (`MyProfileTab.module.css:11-50`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_narrow_matches_golden() {
    let app = settings_profile_app(true);
    let local = local_for(&app);
    let image = render(view(&app, &local), (960, 720));
    assert_matches_golden("settings_profile_narrow", &image, DEFAULT_TOLERANCE);
}

/// An instance that does not grant banners: no "Change banner", the instance's sentence
/// (`BannerUploader.tsx:369-375`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_no_banner_matches_golden() {
    let app = settings_profile_app(false);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_profile_no_banner", &image, DEFAULT_TOLERANCE);
}

/// A picked avatar over the account's limit: the original's "Couldn't upload avatar" alert
/// over the page (`AvatarUploader.tsx:137-145`; spec §9).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_image_refused_matches_golden() {
    use flaxative_core::profile_edit::{ImageNotice, ImageSlot};

    let mut app = settings_profile_app(true);
    app.profile_edit.notice = Some(ImageNotice::TooLarge {
        slot: ImageSlot::Avatar,
        max: 10 * 1024 * 1024,
    });
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_profile_image_refused", &image, DEFAULT_TOLERANCE);
}

/// The dirty page after leaving was refused: the bar in `--status-danger` for its 300 ms,
/// drawn as the second frame (`useUnsavedChangesFlash.ts`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_flash_matches_golden() {
    // With reduced motion the flash's colour is there at once, not 200 ms later (#777).
    flaxative_ui::screens::main::media::set_system_reduced_motion(Some(true));
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let (mut app, local) = settings_profile_dirty();
    offscreen.render(view(&app, &local), SIZE);
    app.profile_edit.flash += 1;
    let image = offscreen.render(view(&app, &local), SIZE);
    flaxative_ui::screens::main::media::set_system_reduced_motion(None);
    assert_matches_golden("settings_profile_flash", &image, DEFAULT_TOLERANCE);
}

/// "Second Guild" (`guild_create.json`).
const SECOND_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_393);

/// [`settings_profile_app`] where "Second Guild" has no icon: the "Profile type" selector
/// lists Forked with its icon and "Second Guild" with its acronym (Community profiles 10).
fn settings_profile_type_app() -> App {
    let mut app = settings_profile_app(true);
    app.guilds
        .by_id
        .get_mut(&SECOND_GUILD)
        .expect("Second Guild")
        .guild
        .icon = None;
    app
}

/// Settings → Profile with "Profile type" above the section on "Global profile" (Community
/// profiles 10, #1092; `ProfileTypeSelector.tsx`, spec §3.1, §9.2).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_type_matches_golden() {
    let app = settings_profile_type_app();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_profile_type", &image, DEFAULT_TOLERANCE);
}

/// The same with the selector's list open: "Global profile", then the communities in the
/// rail's order, Forked with its icon and "Second Guild" with its acronym on the dark disc,
/// 28 px round, the labels at 14.4 px (`ProfileTypeSelector.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_type_open_matches_golden() {
    use iced::{Event, Point, mouse};
    let app = settings_profile_type_app();
    let local = local_for(&app);
    // The field is under its label (a 20 px line, 8 px above the 40 px field).
    let at = {
        let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 720.0));
        let mut frame = harness.frame(view(&app, &local));
        let label = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == flaxative_ui::screens::settings::profile::PROFILE_TYPE)
            .map(|(_, bounds)| bounds)
            .expect("Profile type is drawn");
        Point::new(label.x + 200.0, label.y + label.height + 8.0 + 20.0)
    };
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    for event in [
        mouse::Event::ButtonPressed(mouse::Button::Left),
        mouse::Event::ButtonReleased(mouse::Button::Left),
    ] {
        offscreen.event(view(&app, &local), SIZE, at, &Event::Mouse(event));
    }
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("settings_profile_type_open", &image, DEFAULT_TOLERANCE);
}

/// Forked chosen: the line under the selector, "Profile customization for Forked" and the
/// spinner in place of the form and the preview while its profile loads (spec §5.2).
fn settings_profile_community_loading() -> (App, Vec<flaxative_core::Effect>) {
    use flaxative_core::profile_edit::ProfileAction;
    use flaxative_core::profile_edit::community::ProfileScope;
    let mut app = settings_profile_type_app();
    let effects = app.apply(CoreEvent::User(UserAction::Profile(
        ProfileAction::SelectScope(ProfileScope::Community(common::GUILD)),
    )));
    (app, effects)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_community_loading_matches_golden() {
    let (app, _) = settings_profile_community_loading();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "settings_profile_community_loading",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The same once the fetch failed: "Your community profile couldn't be loaded." with "Try
/// again" (Flaxative's own words, spec §5.2).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_community_failed_matches_golden() {
    let (mut app, effects) = settings_profile_community_loading();
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            flaxative_core::Effect::Api {
                id,
                req:
                    flaxative_core::ApiRequest::FetchProfile {
                        guild_id: Some(_), ..
                    },
            } => Some(*id),
            _ => None,
        })
        .expect("the community's profile is asked for");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: flaxative_core::CoreError::Http {
            status: 500,
            code: None,
            message: String::new(),
        },
    });
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "settings_profile_community_failed",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`settings_profile_type_app`] with per-community profiles granted (or not), the community
/// `guild` chosen and its profile answered: a nickname, pronouns and a bio, the global
/// avatar and banner (Community profiles 11, #1092).
fn settings_profile_community_app(guild: Snowflake, per_guild: bool) -> App {
    use flaxative_core::profile_edit::ProfileAction;
    use flaxative_core::profile_edit::community::ProfileScope;
    let mut app = settings_profile_type_app();
    let limits: fluxer_proto::limits::LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "avatar_max_size": 10 * 1024 * 1024,
            "feature_animated_avatar": 1,
            "feature_animated_banner": 1,
            "feature_per_guild_profiles": u8::from(per_guild),
            "max_bio_length": 320
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(limits));
    app.apply(CoreEvent::User(UserAction::Profile(
        ProfileAction::SelectScope(ProfileScope::Community(guild)),
    )));
    let me = app.session.user().expect("logged in").id;
    let user = json!({ "id": me.0.to_string(), "username": "charlie", "discriminator": "0001",
                       "flags": 0 });
    let profile: fluxer_proto::models::UserProfileResponse = serde_json::from_value(json!({
        "user": user,
        "user_profile": { "bio": null, "pronouns": null, "banner": null,
                          "banner_color": null, "accent_color": null },
        "profile_badges": [],
        "operator_pass_since": null,
        "timezone_offset": null,
        "guild_member": {
            "user": user,
            "nick": "Charlie of the Fork",
            "roles": [],
            "joined_at": "2026-10-02T18:04:11.000Z",
        },
        "guild_member_profile": { "bio": "Here for the builds.", "pronouns": "they/them",
                                  "banner": null, "accent_color": null },
    }))
    .expect("profile answer");
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: me,
        guild_id: Some(guild),
        profile: Box::new(profile),
    }));
    app
}

/// Forked chosen and loaded (`MyProfileTab.tsx:840-974`): "Community nickname" with its
/// footer, Pronouns, the avatar's three choices on "Use global profile" with their
/// descriptions, and the preview card with the nickname, the pronouns and the community bio.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_community_matches_golden() {
    let app = settings_profile_community_app(common::GUILD, true);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_profile_community", &image, DEFAULT_TOLERANCE);
}

/// The same in the light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_profile_community_matches_golden() {
    let app = settings_profile_community_app(common::GUILD, true);
    let local = local_for(&app);
    assert_matches_golden(
        "light_settings_profile_community",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The community form edited: another nickname and a picked avatar (flat quadrants,
/// "Skip cropping"): the bar in the header, the selector greyed, "Use custom image" checked
/// with "Change avatar" and "Remove avatar" under it, and the preview showing the picture.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_community_dirty_matches_golden() {
    use flaxative_core::profile_edit::ProfileAction;
    use flaxative_core::profile_edit::community::CommunityField;
    use flaxative_ui::screens::main::dms::group_settings::Message as Crop;
    let mut app = settings_profile_community_app(common::GUILD, true);
    app.apply(CoreEvent::User(UserAction::Profile(
        ProfileAction::Community(CommunityField::Nick("Charlie, builder".to_owned())),
    )));
    let mut local = local_for(&app);
    let quadrants = {
        let picture = ::image::RgbaImage::from_fn(80, 80, |x, y| match (x < 40, y < 40) {
            (true, true) => ::image::Rgba([235, 120, 60, 255]),
            (false, true) => ::image::Rgba([60, 160, 235, 255]),
            (true, false) => ::image::Rgba([90, 200, 120, 255]),
            (false, false) => ::image::Rgba([240, 210, 80, 255]),
        });
        let mut bytes = Vec::new();
        ::image::DynamicImage::ImageRgba8(picture)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                ::image::ImageFormat::Png,
            )
            .expect("encode");
        bytes
    };
    pick_avatar(&mut app, &mut local, quadrants, Some(Crop::CropSkip));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "settings_profile_community_dirty",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// Avatar and banner on "Don't show": the preview card with the default avatar and the
/// accent colour alone for a banner (`ProfileAssetCustomizationStateMachine.ts`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_community_unset_matches_golden() {
    use flaxative_core::profile_edit::ProfileAction;
    use flaxative_core::profile_edit::community::{AssetMode, CommunityField};
    let mut app = settings_profile_community_app(common::GUILD, true);
    for field in [
        CommunityField::AvatarMode(AssetMode::Unset),
        CommunityField::BannerMode(AssetMode::Unset),
    ] {
        app.apply(CoreEvent::User(UserAction::Profile(
            ProfileAction::Community(field),
        )));
    }
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "settings_profile_community_unset",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// An instance without per-community profiles: the notice between Pronouns and Avatar
/// (`MyProfileTab.tsx:902-904`), "Use custom image" greyed; in a 1400 px tall window so the
/// banner's greyed choice, the colour and the bio at half opacity show.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_community_not_enabled_matches_golden() {
    let app = settings_profile_community_app(common::GUILD, false);
    let local = local_for(&app);
    let image = render(view(&app, &local), (1280, 1400));
    assert_matches_golden(
        "settings_profile_community_not_enabled",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// "Second Guild", where the user may not change their nickname: the field greyed with
/// "You can't change your nickname here" (`MyProfileTab.tsx:146-153, 855-860`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_community_no_nickname_matches_golden() {
    let app = settings_profile_community_app(SECOND_GUILD, true);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "settings_profile_community_no_nickname",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// Below 1024 px the community form and its preview stack, the preview under the form.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_community_narrow_matches_golden() {
    let app = settings_profile_community_app(common::GUILD, true);
    let local = local_for(&app);
    let image = render(view(&app, &local), (960, 720));
    assert_matches_golden(
        "settings_profile_community_narrow",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// A still avatar picked: "Crop avatar" over the page, round, with "Save avatar"
/// (`AssetCropModal.tsx` for `AssetType.AVATAR`); the picture is a generated pattern, not
/// square, so "Skip cropping" is not offered.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_avatar_crop_matches_golden() {
    let mut app = settings_profile_app(true);
    let mut local = local_for(&app);
    pick_avatar(&mut app, &mut local, pattern_png(400, 300), None);
    assert!(local.settings.profile.crop.is_some(), "the crop step");
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("profile_avatar_crop", &image, DEFAULT_TOLERANCE);
}

/// "Change avatar" pressed (#1097): the source picker over Settings → Profile, "Upload a
/// file" with the formats, the size limit and "Recommended: 512×512px", and the GIF provider's
/// card when the instance has GIFs (`AvatarUploader.tsx:283-315`, `AssetSourceModal.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_avatar_source_matches_golden() {
    use flaxative_core::profile_edit::ImageSlot;
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, profile};

    let app = settings_profile_app(true);
    let mut local = local_for(&app);
    let message = SettingsMessage::Profile(profile::Message::Change(ImageSlot::Avatar));
    settings::apply_local(&mut local.settings, &message);
    let _ = settings::update_with(&mut local.settings, message, &app);
    assert_eq!(local.settings.profile.source, Some(ImageSlot::Avatar));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("profile_avatar_source", &image, DEFAULT_TOLERANCE);
}

/// A banner picked (#1096): "Crop profile banner" over the page, the 17:6 rectangle, "Save
/// banner" (`AssetCropModal.tsx` for `AssetType.PROFILE_BANNER`); the picture is a generated
/// 400×300 pattern, so "Skip cropping" is not offered.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_banner_crop_matches_golden() {
    let mut app = settings_profile_app(true);
    let mut local = local_for(&app);
    pick_image(
        &mut app,
        &mut local,
        flaxative_core::profile_edit::ImageSlot::Banner,
        pattern_png(400, 300),
        None,
    );
    assert!(local.settings.profile.crop.is_some(), "the crop step");
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("profile_banner_crop", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario on an instance with unique usernames, Settings → Profile open and
/// "Change username" pressed, `draft` typed (Profile plan, Task 10).
fn username_modal_app(draft: &str, error: Option<&str>) -> App {
    use flaxative_core::profile_edit::{ProfileAction, UsernameAction};

    let mut app = basic_scenario();
    app.session.unique_usernames = true;
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    for action in [UsernameAction::Open, UsernameAction::Edit(draft.to_owned())] {
        user(
            &mut app,
            UserAction::Profile(ProfileAction::Username(action)),
        );
    }
    app.profile_edit.username.as_mut().expect("open").error = error.map(str::to_owned);
    app
}

/// "Change your username" over the user settings: the description, "Username", the field
/// with a new name, both rules met in `--status-online`, "Cancel" and "Continue"
/// (`FluxerTagChangeModal.{tsx,module.css}`, `UsernameValidationRules.{tsx,module.css}`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn username_modal_matches_golden() {
    let app = username_modal_app("charlie_d", None);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("username_modal", &image, DEFAULT_TOLERANCE);
}

/// An instance with tags (#1093): the tag beside the name, read-only ("#0000"); "Continue"
/// found `marty#0000` taken, and "Username already taken" asks to reroll over the modal.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn username_modal_reroll_matches_golden() {
    let mut app = username_modal_app("marty", None);
    app.session.unique_usernames = false;
    app.profile_edit.username.as_mut().expect("open").reroll = Some("marty#0000".to_owned());
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("username_modal_reroll", &image, DEFAULT_TOLERANCE);
}

/// The same after the server refused the name: its message in the red box above the field
/// (`fixtures/errors/profile_username_taken.json`); the draft has a space, so the second
/// rule is failed (an X in `--text-tertiary`) and "Continue" is disabled.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn username_modal_error_matches_golden() {
    let app = username_modal_app("ada lovelace", Some("This username is already taken."));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("username_modal_error", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario with the machine's settings loaded and Settings → Privacy & safety
/// open, on a server with game activity when `supported`, the games as `setup` leaves them
/// (Game activity plan, Task 13). The clock is stopped at [`NOW`].
fn game_activity_settings(supported: bool, setup: impl FnOnce(&mut App)) -> App {
    let mut app = basic_scenario();
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings: flaxative_core::LocalSettings::new(uuid::Uuid::nil(), "token".to_owned()),
            cached_ready: None,
        },
    ));
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            fluxer_proto::Timestamp::from_unix_millis(now_unix() * 1000).expect("in range"),
        ));
    app.session.presence_activities = supported;
    setup(&mut app);
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::PrivacySafety)),
    );
    app
}

/// What the user does with game activity.
fn games_action(app: &mut App, action: flaxative_core::games::GamesAction) {
    user(app, UserAction::Games(action));
}

/// "Detect the games I run" turned on, and the detector ready.
fn games_detecting(app: &mut App) {
    use flaxative_core::games::{GamesAction, GamesAvailability, GamesEvent, GamesSettingChange};
    games_action(app, GamesAction::Set(GamesSettingChange::Detect(true)));
    app.apply(CoreEvent::Games(GamesEvent::Availability(
        GamesAvailability::Ready,
    )));
}

/// Two scans that see the made-up "Example Quest" (app id 4242420), started 25 minutes 7
/// seconds before [`NOW`].
fn games_playing_quest(app: &mut App) {
    use flaxative_core::games::{GameKey, GamesEvent, SeenGame, Source};
    let now_ms = u64::try_from(now_unix() * 1000).expect("after 1970");
    let quest = SeenGame {
        key: GameKey::Steam(4_242_420),
        name: "Example Quest".to_owned(),
        source: Source::Steam,
        pids: vec![4242],
        started_ms: Some(now_ms - (25 * 60 + 7) * 1000),
    };
    for at_ms in [now_ms - 15_000, now_ms] {
        app.apply(CoreEvent::Games(GamesEvent::Scan {
            at_ms,
            games: vec![quest.clone()],
        }));
    }
}

/// The game activity section alone next to the navigation, laid out as the page lays out a
/// panel.
fn render_game_activity_section(app: &App) -> image::RgbaImage {
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, game_activity, nav};
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row};
    use iced::{Fill, Padding};

    let model = settings::model(app);
    let section = game_activity::view(&game_activity::model(app)).map(SettingsMessage::Games);
    let page = container(container(section).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    render(view.map(flaxative_ui::UiMessage::Settings), SIZE)
}

/// Settings → Privacy & safety → Game activity as a fresh profile has it (Game activity
/// spec §9.2): "Detect the games I run" off, so every other control is disabled; sharing
/// and the time on, no games yet, the stream button on with the gaming preset, the web app
/// help.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_game_activity_off_matches_golden() {
    let app = game_activity_settings(true, |_| {});
    let image = render_game_activity_section(&app);
    assert_matches_golden("settings_game_activity_off", &image, DEFAULT_TOLERANCE);
}

/// The same with detection on and "Example Quest" running for 25:07 ("Now"), the list with
/// it, an added game ("Night Racer", with "Remove") and a hidden Steam game not seen this
/// session (its "Show as activity" off).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_game_activity_on_matches_golden() {
    use flaxative_core::games::{AddedGame, GameKey, GamesAction};
    let app = game_activity_settings(true, |app| {
        games_detecting(app);
        games_playing_quest(app);
        games_action(
            app,
            GamesAction::Add(AddedGame::new("nightracer.exe", "Night Racer").expect("a game")),
        );
        games_action(app, GamesAction::Hide(GameKey::Steam(4_242_421)));
    });
    let image = render_game_activity_section(&app);
    assert_matches_golden("settings_game_activity_on", &image, DEFAULT_TOLERANCE);
}

/// [`settings_game_activity_on_matches_golden`] on a server with game icons (game icons
/// client plan Task 8, spec §7.6): the help of "Show what I'm playing to others" also says
/// that for Steam games Flaxative tells the server which Steam game it is, so its icon can be
/// shown; nothing else changes, there is no new switch.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_game_activity_icons_matches_golden() {
    use flaxative_core::games::{AddedGame, GameKey, GamesAction};
    let app = game_activity_settings(true, |app| {
        app.session.game_icons = true;
        games_detecting(app);
        games_playing_quest(app);
        games_action(
            app,
            GamesAction::Add(AddedGame::new("nightracer.exe", "Night Racer").expect("a game")),
        );
        games_action(app, GamesAction::Hide(GameKey::Steam(4_242_421)));
    });
    let image = render_game_activity_section(&app);
    assert_matches_golden("settings_game_activity_icons", &image, DEFAULT_TOLERANCE);
}

/// The same in a Flatpak: detection was turned on and reported unavailable, so the reason is
/// under the switch and "Add a game" is disabled (spec §6.5).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_game_activity_unavailable_matches_golden() {
    use flaxative_core::games::{GamesAvailability, GamesEvent, Reason};
    let app = game_activity_settings(true, |app| {
        games_detecting(app);
        app.apply(CoreEvent::Games(GamesEvent::Availability(
            GamesAvailability::Unavailable(Reason::Sandboxed),
        )));
    });
    let image = render_game_activity_section(&app);
    assert_matches_golden(
        "settings_game_activity_unavailable",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The same on a server without game activity: detection on with "Example Quest" running,
/// "Show what I'm playing to others" and "Show how long I've been playing" disabled under
/// "This server does not support game activity. …" (spec §5.3).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_game_activity_server_unsupported_matches_golden() {
    let app = game_activity_settings(false, |app| {
        games_detecting(app);
        games_playing_quest(app);
    });
    let image = render_game_activity_section(&app);
    assert_matches_golden(
        "settings_game_activity_server_unsupported",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// "Add a game" over Settings → Privacy & safety (spec §7): the running programs newest
/// first, one picked, its name prefilled without the extension, "Cancel" and "Add".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_game_dialog_matches_golden() {
    use flaxative_core::games::{Candidate, GamesAction, GamesEvent};
    use flaxative_ui::screens::main::modals::add_game;
    let app = game_activity_settings(true, |app| {
        games_detecting(app);
        games_action(app, GamesAction::OpenAddDialog);
        let candidate = |exe: &str| Candidate {
            exe: exe.to_owned(),
            started_ms: None,
        };
        app.apply(CoreEvent::Games(GamesEvent::Candidates(vec![
            candidate("NightRacer.exe"),
            candidate("quest-editor"),
            candidate("terminal"),
            candidate("music-player"),
        ])));
    });
    let mut local = local_for(&app);
    let _ = add_game::update(
        &mut local.settings.add_game,
        add_game::Message::Pick("NightRacer.exe".to_owned()),
        &app,
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("add_game_dialog", &image, DEFAULT_TOLERANCE);
}

/// The status popout of the `dailyuse` READY on a server with game activity, detection off
/// and the notice never answered: "New: show the game you're playing" with "Set up" and "No
/// thanks" over the action group (spec §9.2 "First run").
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn game_activity_notice_matches_golden() {
    use flaxative_ui::screens::main::{self, status_popout};
    let mut app = common::dailyuse_app();
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings: flaxative_core::LocalSettings::new(uuid::Uuid::nil(), "token".to_owned()),
            cached_ready: None,
        },
    ));
    app.session.presence_activities = true;
    status_clock(&mut app);
    let mut local = local_for(&app);
    let message = main::Message::StatusPopout(status_popout::Message::Open(USER_INFO));
    for action in main::update(&mut local, message, &app) {
        user(&mut app, action);
    }
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("game_activity_notice", &image, DEFAULT_TOLERANCE);
}

// --- Game activity (Game activity plan, Task 12; spec §9.1, §9.3) ---------------------------

const PRESENCE_ACTIVITY: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity.json");
const PRESENCE_ACTIVITY_CUSTOM: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity_and_custom_status.json");
/// The store's clock in the activity screens: 2026-11-21T19:00:00Z, 30 minutes after the
/// fixtures' start (so the time played reads `30:00`).
const ACTIVITY_NOW: i64 = 1_795_287_600_000;

fn activity_clock(app: &mut App, ms: i64) {
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            fluxer_proto::Timestamp::from_unix_millis(ms).expect("a timestamp"),
        ));
}

/// The basic scenario, the clock at [`ACTIVITY_NOW`], with ada's presence of `fixture`:
/// "Example Quest" since 18:30, or (`PRESENCE_ACTIVITY_CUSTOM`) with the custom status
/// "heads down" and no start time.
fn ada_playing(fixture: &str) -> App {
    let mut app = basic_scenario();
    activity_clock(&mut app, ACTIVITY_NOW);
    app.apply(CoreEvent::Gateway(dispatch(fixture)));
    app
}

/// The member list with ada playing "Example Quest" and no custom status: the controller
/// icon and "Playing Example Quest" on her line (Game activity spec §9.1).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_row_matches_golden() {
    let app = ada_playing(PRESENCE_ACTIVITY);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_member_row", &image, DEFAULT_TOLERANCE);
}

/// The same with the custom status "heads down": it keeps the line; the controller icon at
/// the row's end says there is a game.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_row_with_status_matches_golden() {
    let app = ada_playing(PRESENCE_ACTIVITY_CUSTOM);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_member_row_with_status", &image, DEFAULT_TOLERANCE);
}

/// The DM with ada open, ada playing: her DM row says "Playing Example Quest".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_dm_row_matches_golden() {
    let mut app = ada_playing(PRESENCE_ACTIVITY);
    user(&mut app, UserAction::SelectGuild(None));
    user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_dm_row", &image, DEFAULT_TOLERANCE);
}

/// The friends page ("All"), ada with the custom status and a game: her line is the custom
/// status, the controller icon before her buttons; the DM row beside it the same.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_friends_row_matches_golden() {
    let mut app = ada_playing(PRESENCE_ACTIVITY_CUSTOM);
    user(&mut app, UserAction::SelectGuild(None));
    user(
        &mut app,
        UserAction::OpenFriends(flaxative_core::FriendsTab::All),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_friends_row", &image, DEFAULT_TOLERANCE);
}

fn ada_profile(app: &mut App) {
    let profile = serde_json::from_str(include_str!("../../../fixtures/rest/user_profile.json"))
        .expect("user_profile.json");
    let anchor = flaxative_core::ProfileAnchor {
        x: 1024.0,
        y: 132.0,
        width: 248.0,
        height: 40.0,
    };
    with_profile(app, ADA, anchor, profile);
}

/// Ada's profile popout while she plays: the "Playing" card (controller icon, "Example
/// Quest", `30:00`) before the rest.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_profile_card_matches_golden() {
    let mut app = ada_playing(PRESENCE_ACTIVITY);
    ada_profile(&mut app);
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_profile_card", &image, DEFAULT_TOLERANCE);
}

/// The same with the custom status and no start time: both, the card with the name only.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_profile_card_with_status_matches_golden() {
    let mut app = ada_playing(PRESENCE_ACTIVITY_CUSTOM);
    ada_profile(&mut app);
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), SIZE);
    // One line, for `screenshot_suite`'s reading of the golden's name.
    let tolerance = DEFAULT_TOLERANCE;
    assert_matches_golden("activity_profile_card_with_status", &image, tolerance);
}

// Game icons client plan Task 7 (spec §7.3, §11 D2; the larger tile of #1523, §7.7): the
// "Playing" card of the profile popout and modal with the game's picture, on a server that
// advertises game icons: a 64 px tile (the cover picture, else the 32 px icon enlarged),
// radius 8, 12 px from a column of the name and the time on two 16 px lines.

const PRESENCE_ACTIVITY_ICON: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity_icon.json");

/// [`ada_playing`] with the presence of `presence_update_activity_icon.json` ("Example
/// Quest" since 18:30 with its icon, the blue Q) on a server with game icons; without the
/// icon when `icon` is false (a game whose presence has none: the glyph).
fn ada_playing_with_icon(icon: bool) -> App {
    let mut app = basic_scenario();
    app.session.game_icons = true;
    activity_clock(&mut app, ACTIVITY_NOW);
    let mut frame: Value = serde_json::from_str(PRESENCE_ACTIVITY_ICON).expect("fixture");
    if !icon {
        frame["d"]["activities"][0]
            .as_object_mut()
            .expect("an activity")
            .remove("icon");
    }
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    app
}

/// [`ada_playing_with_icon`] with the icon's cover picture too (#1523).
fn ada_playing_with_cover() -> App {
    let mut app = basic_scenario();
    app.session.game_icons = true;
    activity_clock(&mut app, ACTIVITY_NOW);
    let mut frame: Value = serde_json::from_str(PRESENCE_ACTIVITY_ICON).expect("fixture");
    frame["d"]["activities"][0]["icon"]["cover"] = json!(common::QUEST_COVER_HASH);
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    app
}

/// #1523: ada's profile popout while she plays a game with a cover picture: "PLAYING" over
/// the 64 px cover (a large Q on blue, darker towards the bottom), radius 8, and beside it
/// "Example Quest" over `30:00`, centred on it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_profile_card_cover_matches_golden() {
    let mut app = ada_playing_with_cover();
    ada_profile(&mut app);
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_profile_card_cover", &image, DEFAULT_TOLERANCE);
}

/// [`activity_profile_card_cover_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_activity_profile_card_cover_matches_golden() {
    let mut app = ada_playing_with_cover();
    ada_profile(&mut app);
    let local = local_with_badges(&app);
    assert_matches_golden(
        "light_activity_profile_card_cover",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Ada's profile popout while she plays with an icon and no cover (an older server):
/// "PLAYING" over the 32 px blue Q drawn at 64 px, and beside it "Example Quest" over `30:00`.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_profile_card_icon_matches_golden() {
    let mut app = ada_playing_with_icon(true);
    ada_profile(&mut app);
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_profile_card_icon", &image, DEFAULT_TOLERANCE);
}

/// [`activity_profile_card_icon_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_activity_profile_card_icon_matches_golden() {
    let mut app = ada_playing_with_icon(true);
    ada_profile(&mut app);
    let local = local_with_badges(&app);
    assert_matches_golden(
        "light_activity_profile_card_icon",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The same card for a game without an icon: the 64 px glyph tile (a 34 px controller on
/// `background-tertiary`), the same size.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_profile_card_icon_glyph_matches_golden() {
    let mut app = ada_playing_with_icon(false);
    ada_profile(&mut app);
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "activity_profile_card_icon_glyph",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// Ada's full profile on "Overview" while she plays with an icon: the modal draws the same
/// card, before the rest, in a 1280 × 1024 window.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_profile_modal_icon_matches_golden() {
    let mut app = ada_playing_with_icon(true);
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(ADA),
            guild_id: Some(common::GUILD),
            tab: flaxative_core::ProfileTab::Overview,
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(ADA),
        guild_id: Some(common::GUILD),
        profile: Box::new(
            serde_json::from_str(include_str!("../../../fixtures/rest/user_profile.json"))
                .expect("user_profile.json"),
        ),
    }));
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), (1280, 1024));
    assert_matches_golden("activity_profile_modal_icon", &image, DEFAULT_TOLERANCE);
}

/// The scene of [`activity_profile_card_matches_golden`] with an icon in ada's presence, on
/// a server **without** game icons: the icon is ignored and the screen is today's, pixel for
/// pixel (it compares with the same golden).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_profile_card_icon_absent_without_capability_matches_golden() {
    let mut app = ada_playing_with_icon(true);
    app.session.game_icons = false;
    ada_profile(&mut app);
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_profile_card", &image, DEFAULT_TOLERANCE);
}

/// The sidebar with ada (playing) and relay (not) in #Hangout: ada's row is as tall as
/// relay's and ends with the game's tile (game icons spec §7.9, Charles 2026-11-29), here the
/// bare controller (a server without game icons); its tooltip names the game.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_voice_rows_matches_golden() {
    let mut app = ada_playing(PRESENCE_ACTIVITY);
    voice_update(&mut app, voice_state(ADA, "amber-kestrel"));
    voice_update(&mut app, voice_state(BOB, "quiet-otter"));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_voice_rows", &image, DEFAULT_TOLERANCE);
}

/// [`activity_voice_rows_matches_golden`] on a server with game icons, ada self-muted: her
/// row ends with the game's icon as an 18 px circle (the blue Q), left of the muted
/// microphone (game icons spec §7.9).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_voice_rows_icon_matches_golden() {
    let mut app = ada_playing_with_icon(true);
    let mut ada = voice_state(ADA, "amber-kestrel");
    ada["self_mute"] = json!(true);
    voice_update(&mut app, ada);
    voice_update(&mut app, voice_state(BOB, "quiet-otter"));
    flaxative_ui::testing::load_fonts();
    let mut local = Local::default();
    // The row's sensor said it is in view, as the first frame does.
    let _ = flaxative_ui::screens::main::update(
        &mut local,
        flaxative_ui::screens::main::Message::VoiceGameInView {
            channel_id: common::HANGOUT,
            user_id: Snowflake(ADA),
            in_view: true,
        },
        &app,
    );
    local.login.sync(&app);
    local.account.messages.now_unix = now_unix();
    local.account.messages.sync(&app);
    local.account.threads.sync(&app, &local.account.messages);
    common::load_fixture_images(&app, &mut local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_voice_rows_icon", &image, DEFAULT_TOLERANCE);
}

/// The call view of `call_view_4` with ada playing: her tiles' plates have the game under
/// the name.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_call_tile_matches_golden() {
    let mut app = in_hangout_call();
    activity_clock(&mut app, ACTIVITY_NOW);
    app.apply(CoreEvent::Gateway(dispatch(PRESENCE_ACTIVITY)));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_call_tile", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario with the settings loaded and "Example Quest" detected for 25 minutes 7
/// seconds; `supported`: the server takes `activities`.
fn playing_myself(supported: bool) -> App {
    use flaxative_core::games::{GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame};
    let mut app = common::app_with_history_in_zone(0, history());
    for frame in [GUILD_CREATE, MEMBER_LIST, MESSAGE_CREATE, PRESENCE_UPDATE] {
        app.apply(CoreEvent::Gateway(dispatch(frame)));
    }
    app.session.presence_activities = supported;
    activity_clock(&mut app, ACTIVITY_NOW);
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
    );
    let start = u64::try_from(ACTIVITY_NOW - 1_507_000).expect("after 1970");
    let game = SeenGame {
        key: GameKey::Steam(4_242_420),
        name: "Example Quest".to_owned(),
        source: flaxative_core::games::Source::Steam,
        pids: vec![7],
        started_ms: Some(start),
    };
    for at in [ACTIVITY_NOW - 15_000, ACTIVITY_NOW] {
        app.apply(CoreEvent::Games(GamesEvent::Scan {
            at_ms: u64::try_from(at).expect("after 1970"),
            games: vec![game.clone()],
        }));
    }
    app
}

/// The user area while the user plays "Example Quest" and others see it: the controller
/// icon, the game and `25:07` in place of the custom status line (Game activity spec §9.3).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_own_line_matches_golden() {
    let app = playing_myself(true);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_own_line", &image, DEFAULT_TOLERANCE);
}

/// The same with "Show what I'm playing to others" off: "Only you can see this" under the
/// line, muted.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_own_line_not_shown_matches_golden() {
    use flaxative_core::games::{GamesAction, GamesSettingChange};
    let mut app = playing_myself(true);
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Share(false))),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_own_line_not_shown", &image, DEFAULT_TOLERANCE);
}

/// The same on a server without the capability: "Only you can see this — this server does
/// not support game activity".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_own_line_unsupported_matches_golden() {
    let app = playing_myself(false);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_own_line_unsupported", &image, DEFAULT_TOLERANCE);
}

/// [`playing_myself`] in #Hangout with ada, the room up and looked at, the ping steady:
/// quick share offers "Stream Example Quest" (Game activity plan, Task 16).
fn playing_in_hangout() -> App {
    let mut app = playing_myself(true);
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(common::GUILD),
            channel_id: HANGOUT,
        },
    );
    app.apply(CoreEvent::Gateway(dispatch(VOICE_SERVER_UPDATE)));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, "amber-kestrel"));
    voice_update(&mut app, voice_state(ADA, "brisk-marten"));
    app.apply(CoreEvent::Voice(VoiceEvent::Rtt(Duration::from_millis(40))));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    assert!(flaxative_core::games::rules::quick_share(&app).is_some());
    app
}

/// The voice connection panel with "Stream Example Quest" under its media section (Game
/// activity spec §10).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_panel_stream_game_matches_golden() {
    let app = playing_in_hangout();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_panel_stream_game", &image, DEFAULT_TOLERANCE);
}

/// The call view's share menu (the control bar's caret) before sharing, "Stream Example
/// Quest" its first row (Game activity spec §10).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_share_menu_stream_game_matches_golden() {
    use flaxative_ui::screens::main::screenshare::{MenuOrigin, MenuState};
    let app = playing_in_hangout();
    let mut local = local_for(&app);
    local.screenshare.menu = Some(MenuState {
        origin: MenuOrigin::ControlBar,
        anchor: iced::Point::new(711.0, 300.0),
        submenu: None,
        premium_notice: false,
    });
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("call_share_menu_stream_game", &image, DEFAULT_TOLERANCE);
}

/// The size of a theme swatch: one small screen.
const SWATCH_SIZE: (u32, u32) = (720, 480);

/// One small screen of every widget kind the theme styles, drawn with `theme` (Settings plan
/// Task 8): the five surfaces with the text styles on each, the buttons (and a disabled one),
/// a text input with a value and one with its placeholder, a dropdown, a text editor, the
/// checkbox, switch and radio both ways, a slider, a progress bar, a divider, an icon, and
/// a scrollable with its scrollbar. Nothing here is a screen of the client: the screens are
/// swept to the theme by Task 9.
fn theme_swatch(theme: flaxative_ui::theme::Theme) -> image::RgbaImage {
    use flaxative_ui::Element;
    use flaxative_ui::testing::Offscreen;
    use flaxative_ui::theme::icons::{self, IconName};
    use flaxative_ui::theme::palette::{button as button_style, container as surface, svg, text};
    use iced::Length;
    use iced::widget::{
        Column, button, checkbox, column, container, pick_list, progress_bar, radio, row, rule,
        scrollable, slider, text as label, text_editor, text_input, toggler,
    };

    const NOTHING: UiMessage = UiMessage::ImagesDue;
    const OPTIONS: [&str; 2] = ["Option A", "Option B"];

    let editor = text_editor::Content::with_text("A text editor\nwith two lines");
    let surfaces = row([
        ("Primary", surface::primary as fn(&_) -> _),
        ("Secondary", surface::secondary),
        ("Secondary alt", surface::secondary_alt),
        ("Tertiary", surface::tertiary),
        ("Header", surface::header),
    ]
    .into_iter()
    .map(|(name, style)| {
        container(column![
            label(name),
            label("Secondary").style(text::secondary),
            label("Muted").style(text::muted),
            label("Link").style(text::link),
            label("Danger").style(text::danger),
        ])
        .padding(8)
        .width(Length::Fill)
        .style(style)
        .into()
    }))
    .spacing(8);
    let buttons = row![
        button("Primary").on_press(NOTHING),
        button("Secondary")
            .style(button_style::secondary)
            .on_press(NOTHING),
        button("Danger")
            .style(button_style::danger)
            .on_press(NOTHING),
        button("Ghost").style(button_style::ghost).on_press(NOTHING),
        button("Disabled"),
        button("Disabled").style(button_style::secondary),
    ]
    .spacing(8);
    let inputs = row![
        text_input("Placeholder", "A value")
            .on_input(|_| NOTHING)
            .width(Length::Fill),
        text_input("Placeholder", "")
            .on_input(|_| NOTHING)
            .width(Length::Fill),
        text_input("Disabled", "").width(Length::Fill),
        pick_list(OPTIONS, Some("Option A"), |_| NOTHING).width(Length::Fill),
    ]
    .spacing(8);
    let editor: Element<'_, UiMessage> = text_editor(&editor)
        .on_action(|_| NOTHING)
        .height(52)
        .into();
    let controls = row![
        checkbox(true).label("Checked").on_toggle(|_| NOTHING),
        checkbox(false).label("Unchecked").on_toggle(|_| NOTHING),
        toggler(true).label("On").on_toggle(|_| NOTHING),
        toggler(false).label("Off").on_toggle(|_| NOTHING),
        radio("Selected", 1, Some(1), |_| NOTHING),
        radio("Unselected", 2, Some(1), |_| NOTHING),
    ]
    .spacing(16);
    let meters = row![
        slider(0.0..=100.0, 40.0, |_| NOTHING).width(Length::Fill),
        progress_bar(0.0..=100.0, 65.0).length(Length::Fill),
        iced::widget::svg(icons::svg(IconName::Hash))
            .width(20)
            .height(20)
            .style(svg::icon),
        iced::widget::svg(icons::svg(IconName::Hash))
            .width(20)
            .height(20)
            .style(svg::icon_muted),
    ]
    .spacing(16)
    .align_y(iced::Alignment::Center);
    let list = scrollable(Column::with_children(
        (1..=12).map(|line| label(format!("Scrolled line {line}")).into()),
    ))
    .height(72)
    .width(Length::Fill);
    let view: Element<'_, UiMessage> = container(
        column![
            surfaces,
            buttons,
            inputs,
            editor,
            controls,
            meters,
            rule::horizontal(1),
            list
        ]
        .spacing(12),
    )
    .padding(16)
    .width(Length::Fill)
    .height(Length::Fill)
    .style(surface::secondary_alt)
    .into();
    Offscreen::wgpu()
        .with_theme(theme)
        .render(view, SWATCH_SIZE)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn theme_swatch_dark_matches_golden() {
    let image = theme_swatch(flaxative_ui::theme::Theme::DARK);
    assert_matches_golden("theme_swatch_dark", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn theme_swatch_dark_legacy_matches_golden() {
    let image = theme_swatch(flaxative_ui::theme::Theme::DARK_LEGACY);
    assert_matches_golden("theme_swatch_dark_legacy", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn theme_swatch_coal_matches_golden() {
    let image = theme_swatch(flaxative_ui::theme::Theme::COAL);
    assert_matches_golden("theme_swatch_coal", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn theme_swatch_light_matches_golden() {
    let image = theme_swatch(flaxative_ui::theme::Theme::LIGHT);
    assert_matches_golden("theme_swatch_light", &image, DEFAULT_TOLERANCE);
}

// The light theme (Settings plan Task 9, spec §2 item 2): screens of the dark suite drawn
// with Light, to look at text contrast, borders, hover and selection, and disabled controls.

/// `app` and `local` drawn with the light theme. The renderer is made first, so what the
/// view fixes when it is built (rich-text spans, SVG documents, avatar surrounds) takes
/// Light too (`palette::view_theme`).
fn render_light(app: &App, local: &Local) -> image::RgbaImage {
    let mut offscreen =
        flaxative_ui::testing::Offscreen::wgpu().with_theme(flaxative_ui::theme::Theme::LIGHT);
    offscreen.render(view(app, local), SIZE)
}

/// [`render_light`] with the pointer at `(x, y)`, to show a hovered row.
fn render_light_hovering(app: &App, local: &Local, x: f32, y: f32) -> image::RgbaImage {
    let mut offscreen =
        flaxative_ui::testing::Offscreen::wgpu().with_theme(flaxative_ui::theme::Theme::LIGHT);
    offscreen.render_at(
        view(app, local),
        SIZE,
        iced::mouse::Cursor::Available(iced::Point::new(x, y)),
    )
}

/// The login screen of `login_screen_matches_golden`.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_login_matches_golden() {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    let local = local_for(&app);
    assert_matches_golden(
        "light_login",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

// Sign in with your browser (#1534).

/// A fresh store on `fixtures/rest/well_known.json` whose browser sign-in waits for the
/// browser: the code of `fixtures/rest/handoff_initiate.json` shown.
fn browser_waiting_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::BrowserSignIn(
        flaxative_core::browser_signin::BrowserAction::Start { login: None },
    )));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(include_str!("../../../fixtures/rest/well_known.json"))
            .expect("well_known"),
    )));
    app.apply(CoreEvent::Api(ApiResult::BrowserSignInStarted {
        serial: 1,
        answer: serde_json::from_str(include_str!("../../../fixtures/rest/handoff_initiate.json"))
            .expect("initiate"),
    }));
    app
}

/// The waiting card: the code to check in the browser, where to type it, "Open browser
/// again", "Cancel".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn login_browser_waiting_matches_golden() {
    let app = browser_waiting_app();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("login_browser_waiting", &image, DEFAULT_TOLERANCE);
}

/// `login_browser_waiting` in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_login_browser_waiting_matches_golden() {
    let app = browser_waiting_app();
    let local = local_for(&app);
    assert_matches_golden(
        "light_login_browser_waiting",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// A password login of an account whose only second factor is a passkey: the error says to
/// use "Sign in with your browser", the button under the form.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn login_passkey_error_matches_golden() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "ada".to_owned(),
        password: secrecy::SecretString::from("password"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(include_str!("../../../fixtures/rest/well_known.json"))
            .expect("well_known"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(include_str!(
            "../../../fixtures/rest/login_mfa_passkey.json"
        ))
        .expect("passkey"),
    )));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("login_passkey_error", &image, DEFAULT_TOLERANCE);
}

// Registration (#1349): the login screen's registration form. Its goldens are 1280x1000 so
// the whole form shows (at 720 it scrolls).

/// The size of the registration goldens.
const REGISTER_SIZE: (u32, u32) = (1280, 1000);

/// The day of the registration screens' date of birth check.
fn register_today() -> time::Date {
    time::Date::from_calendar_date(2026, time::Month::November, 11).expect("a date")
}

/// A fresh store with the registration form open on `fixtures/rest/well_known.json` with
/// these registration settings, and the form as the shell would hold it, after `typed`.
fn register_screen(
    mode: &str,
    collect_dob: bool,
    typed: &[flaxative_ui::screens::login::register::Message],
) -> (App, Local) {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    register_screen_on(app, mode, collect_dob, typed)
}

/// [`register_screen`] on the store `app`.
fn register_screen_on(
    app: App,
    mode: &str,
    collect_dob: bool,
    typed: &[flaxative_ui::screens::login::register::Message],
) -> (App, Local) {
    register_screen_in(app, mode, collect_dob, false, typed)
}

/// [`register_screen`] on a username instance when `username` (#1351).
fn register_screen_username(
    mode: &str,
    collect_dob: bool,
    username: bool,
    typed: &[flaxative_ui::screens::login::register::Message],
) -> (App, Local) {
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    register_screen_in(app, mode, collect_dob, username, typed)
}

/// The registration form on `app`, a username instance when `username`. What is typed
/// reaches the store too (the username helpers follow the names, #1351).
fn register_screen_in(
    mut app: App,
    mode: &str,
    collect_dob: bool,
    username: bool,
    typed: &[flaxative_ui::screens::login::register::Message],
) -> (App, Local) {
    use flaxative_ui::screens::login;

    app.apply(CoreEvent::User(UserAction::OpenRegistration));
    let mut doc: Value =
        serde_json::from_str(include_str!("../../../fixtures/rest/well_known.json"))
            .expect("well_known");
    doc["registration"]["mode"] = json!(mode);
    doc["app_public"]["registration"]["collect_date_of_birth"] = json!(collect_dob);
    if username {
        doc["features"]["account_identity"] = json!("username");
    }
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(doc).expect("a discovery document"),
    )));
    let mut local = local_for(&app);
    for message in typed {
        let actions = login::update(
            &mut local.login,
            login::Message::Register(message.clone()),
            &app,
            register_today(),
        );
        for action in actions {
            assert!(
                matches!(action, UserAction::RegistrationNames { .. }),
                "{action:?}"
            );
            app.apply(CoreEvent::User(action));
        }
    }
    (app, local)
}

/// What a person signing up types: every field, the date of birth too.
fn register_typed() -> Vec<flaxative_ui::screens::login::register::Message> {
    use flaxative_ui::screens::login::register::Message;
    vec![
        Message::EmailChanged("ada@example.com".to_owned()),
        Message::GlobalNameChanged("Ada".to_owned()),
        Message::UsernameChanged("ada_lovelace".to_owned()),
        Message::PasswordChanged("correct horse battery staple".to_owned()),
        Message::ConfirmPasswordChanged("correct horse battery staple".to_owned()),
        Message::MonthChanged("12".to_owned()),
        Message::DayChanged("10".to_owned()),
        Message::YearChanged("1990".to_owned()),
    ]
}

/// The form of `register_filled` sent and refused: the server's errors under the e-mail and
/// password fields (`fixtures/errors/register_invalid.json`).
fn register_refused() -> (App, Local) {
    use flaxative_ui::screens::login::{self, register::Message};

    let (mut app, mut local) = register_screen("open", true, &register_typed());
    let actions = login::update(
        &mut local.login,
        login::Message::Register(Message::Submit),
        &app,
        register_today(),
    );
    assert!(!actions.is_empty(), "the filled form is sent");
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let body: fluxer_proto::errors::ApiErrorBody = serde_json::from_str(include_str!(
        "../../../fixtures/errors/register_invalid.json"
    ))
    .expect("register_invalid");
    app.apply(CoreEvent::Api(ApiResult::RegistrationRefused(body.errors)));
    local.login.sync(&app);
    (app, local)
}

/// The form of `register_filled` with a date of birth under the minimum age, sent and
/// refused (`fixtures/errors/register_under_age.json`, #1352): the server's words under the
/// date of birth, and the machine's age block above the form, whose button is disabled.
fn register_age_blocked() -> (App, Local) {
    use flaxative_ui::screens::login::{self, register::Message};

    let mut typed = register_typed();
    typed.pop();
    typed.push(Message::YearChanged("2020".to_owned()));
    // The machine's settings loaded (the block is written there), at 2026-11-11T12:00:00Z,
    // the day of `register_today`.
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings: flaxative_core::LocalSettings::new(uuid::Uuid::nil(), String::new()),
            cached_ready: None,
        },
    ));
    std::sync::Arc::make_mut(&mut app.machine).clock = flaxative_core::notif_settings::Clock::Fixed(
        fluxer_proto::Timestamp::from_unix_millis(1_762_862_400_000).expect("an instant"),
    );
    let (mut app, mut local) = register_screen_on(app, "open", true, &typed);
    let actions = login::update(
        &mut local.login,
        login::Message::Register(Message::Submit),
        &app,
        register_today(),
    );
    assert!(!actions.is_empty(), "the filled form is sent");
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let body: fluxer_proto::errors::ApiErrorBody = serde_json::from_str(include_str!(
        "../../../fixtures/errors/register_under_age.json"
    ))
    .expect("register_under_age");
    app.apply(CoreEvent::Api(ApiResult::RegistrationRefused(body.errors)));
    assert!(app.registration_age_blocked());
    local.login.sync(&app);
    (app, local)
}

fn render_register(app: &App, local: &Local, light: bool) -> image::RgbaImage {
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    if light {
        offscreen = offscreen.with_theme(flaxative_ui::theme::Theme::LIGHT);
    }
    offscreen.render(view(app, local), REGISTER_SIZE)
}

/// "Need an account? Register" pressed on an open instance: "Create an account", the
/// instance, Email, Display name (optional), Username (optional), Password, Confirm password,
/// the disabled "Create account", "Already have an account? Sign in".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn register_matches_golden() {
    let (app, local) = register_screen("open", false, &[]);
    let image = render_register(&app, &local, false);
    assert_matches_golden("register", &image, DEFAULT_TOLERANCE);
}

/// `register.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_register_matches_golden() {
    let (app, local) = register_screen("open", false, &[]);
    let image = render_register(&app, &local, true);
    assert_matches_golden("light_register", &image, DEFAULT_TOLERANCE);
}

/// The form filled in on an instance that collects the date of birth: Month, Day and Year,
/// the passwords masked, "Create account" enabled.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn register_filled_matches_golden() {
    let (app, local) = register_screen("open", true, &register_typed());
    let image = render_register(&app, &local, false);
    assert_matches_golden("register_filled", &image, DEFAULT_TOLERANCE);
}

/// The username helpers (#1351): a display name typed and no username, the instance's one
/// suggestion under the field ("How about: ada_lovelace").
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn register_suggestion_matches_golden() {
    use flaxative_ui::screens::login::register::Message;
    let (mut app, local) = register_screen_username(
        "open",
        false,
        false,
        &[
            Message::EmailChanged("ada@example.com".to_owned()),
            Message::GlobalNameChanged("Ada Lovelace".to_owned()),
        ],
    );
    let timers: Vec<_> = app
        .apply(CoreEvent::User(UserAction::RegistrationNames {
            global_name: "Ada Lovelace".to_owned(),
            username: String::new(),
        }))
        .into_iter()
        .filter_map(|effect| match effect {
            flaxative_core::Effect::Schedule { id, .. } => Some(id),
            _ => None,
        })
        .collect();
    for timer in timers {
        app.apply(CoreEvent::Timer(timer));
    }
    app.apply(CoreEvent::Api(ApiResult::UsernameSuggestions {
        global_name: "Ada Lovelace".to_owned(),
        suggestions: vec!["ada_lovelace".to_owned()],
    }));
    let image = render_register(&app, &local, false);
    assert_matches_golden("register_suggestion", &image, DEFAULT_TOLERANCE);
}

/// On a username instance the username typed is checked: "This username is already taken",
/// "Create account" disabled (#1351).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn register_username_taken_matches_golden() {
    use flaxative_ui::screens::login::register::Message;
    let (mut app, local) = register_screen_username(
        "open",
        false,
        true,
        &[
            Message::UsernameChanged("charlie".to_owned()),
            Message::PasswordChanged("correct horse battery staple".to_owned()),
            Message::ConfirmPasswordChanged("correct horse battery staple".to_owned()),
        ],
    );
    // The typing's check started a timer this scene did not keep: start one again.
    app.apply(CoreEvent::User(UserAction::RegistrationNames {
        global_name: String::new(),
        username: String::new(),
    }));
    let timers: Vec<_> = app
        .apply(CoreEvent::User(UserAction::RegistrationNames {
            global_name: String::new(),
            username: "charlie".to_owned(),
        }))
        .into_iter()
        .filter_map(|effect| match effect {
            flaxative_core::Effect::Schedule { id, .. } => Some(id),
            _ => None,
        })
        .collect();
    for timer in timers {
        app.apply(CoreEvent::Timer(timer));
    }
    app.apply(CoreEvent::Api(ApiResult::UsernameAvailability {
        username: "charlie".to_owned(),
        available: false,
    }));
    let image = render_register(&app, &local, false);
    assert_matches_golden("register_username_taken", &image, DEFAULT_TOLERANCE);
}

/// `register_filled.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_register_filled_matches_golden() {
    let (app, local) = register_screen("open", true, &register_typed());
    let image = render_register(&app, &local, true);
    assert_matches_golden("light_register_filled", &image, DEFAULT_TOLERANCE);
}

/// The filled form refused by the server: "Email is already in use." and "Your password is
/// too common. ..." under their fields, with red borders.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn register_errors_matches_golden() {
    let (app, local) = register_refused();
    let image = render_register(&app, &local, false);
    assert_matches_golden("register_errors", &image, DEFAULT_TOLERANCE);
}

/// `register_errors.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_register_errors_matches_golden() {
    let (app, local) = register_refused();
    let image = render_register(&app, &local, true);
    assert_matches_golden("light_register_errors", &image, DEFAULT_TOLERANCE);
}

/// A closed instance with registration links: the instance field and the original's notice
/// instead of the form.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn register_closed_matches_golden() {
    let (app, local) = register_screen("closed", false, &[]);
    let image = render_register(&app, &local, false);
    assert_matches_golden("register_closed", &image, DEFAULT_TOLERANCE);
}

/// `register_closed.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_register_closed_matches_golden() {
    let (app, local) = register_screen("closed", false, &[]);
    let image = render_register(&app, &local, true);
    assert_matches_golden("light_register_closed", &image, DEFAULT_TOLERANCE);
}

/// An under-age date of birth refused (#1352): "You need to be a little older to have an
/// account." above the form, the server's "You must be at least 13 years old to create an
/// account." under the date of birth, "Create account" disabled.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn register_age_blocked_matches_golden() {
    let (app, local) = register_age_blocked();
    let image = render_register(&app, &local, false);
    assert_matches_golden("register_age_blocked", &image, DEFAULT_TOLERANCE);
}

/// `register_age_blocked.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_register_age_blocked_matches_golden() {
    let (app, local) = register_age_blocked();
    let image = render_register(&app, &local, true);
    assert_matches_golden("light_register_age_blocked", &image, DEFAULT_TOLERANCE);
}

/// "Forgot your password?" (#1350): a fresh store on `fixtures/rest/well_known.json` (a
/// username instance when `username`, sending email when `email`) with the recovery open,
/// after `steps` (store events and login messages, in order).
enum ForgotStep {
    Core(Box<CoreEvent>),
    Ui(flaxative_ui::screens::login::Message),
}

fn forgot_screen(username: bool, email: bool, steps: Vec<ForgotStep>) -> (App, Local) {
    use flaxative_ui::screens::login;

    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::Recovery(
        flaxative_core::RecoveryAction::Open,
    )));
    let mut doc: Value =
        serde_json::from_str(include_str!("../../../fixtures/rest/well_known.json"))
            .expect("well_known");
    if username {
        doc["features"]["account_identity"] = json!("username");
    }
    doc["features"]["emails_enabled"] = json!(email);
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(doc).expect("a discovery document"),
    )));
    let mut local = local_for(&app);
    for step in steps {
        match step {
            ForgotStep::Core(event) => {
                app.apply(*event);
            }
            ForgotStep::Ui(message) => {
                for action in login::update(&mut local.login, message, &app, register_today()) {
                    app.apply(CoreEvent::User(action));
                }
            }
        }
        local.login.sync(&app);
    }
    (app, local)
}

fn forgot_ui(message: flaxative_ui::screens::login::forgot::Message) -> ForgotStep {
    ForgotStep::Ui(flaxative_ui::screens::login::Message::Forgot(message))
}

/// The reset link the scenes paste: of the scenes' instance.
const FORGOT_LINK: &str = "https://fluxer.forked.io/reset#token=FixtureResetToken0123456789FixtureResetToken0123456789FixtureRes";

/// The kit's page filled in and refused: "Invalid username or recovery key." under the key.
fn forgot_kit_refused() -> Vec<ForgotStep> {
    use flaxative_ui::screens::login::forgot::Message;
    let body: fluxer_proto::errors::ApiErrorBody = serde_json::from_str(include_str!(
        "../../../fixtures/errors/invalid_recovery_key.json"
    ))
    .expect("invalid_recovery_key");
    vec![
        forgot_ui(Message::LoginChanged("charles".to_owned())),
        forgot_ui(Message::KeyPasted(
            "RKQA-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0001".to_owned(),
        )),
        forgot_ui(Message::PasswordChanged(
            "correct horse battery staple".to_owned(),
        )),
        forgot_ui(Message::ConfirmChanged(
            "correct horse battery staple".to_owned(),
        )),
        forgot_ui(Message::Submit),
        ForgotStep::Core(Box::new(CoreEvent::Api(ApiResult::RecoveryRefused(
            body.errors,
        )))),
    ]
}

/// The reset link pasted and checked: `valid`.
fn forgot_link_checked(valid: bool) -> Vec<ForgotStep> {
    use flaxative_ui::screens::login::forgot::Message;
    vec![
        forgot_ui(Message::UseLink),
        forgot_ui(Message::LinkChanged(FORGOT_LINK.to_owned())),
        forgot_ui(Message::Submit),
        ForgotStep::Core(Box::new(CoreEvent::Api(ApiResult::ResetTokenChecked {
            valid,
        }))),
    ]
}

/// The kit's page sent and answered: the new key, the tick not yet ticked.
fn forgot_new_key() -> Vec<ForgotStep> {
    let mut steps = forgot_kit_refused();
    steps.pop();
    let answer: fluxer_proto::RecoverAccountResponse =
        serde_json::from_str(include_str!("../../../fixtures/rest/recover_ok.json"))
            .expect("recover_ok");
    steps.push(ForgotStep::Core(Box::new(CoreEvent::Api(
        ApiResult::AccountRecovered(Box::new(answer)),
    ))));
    steps
}

/// Draws a forgot-password scene at the registration goldens' size.
fn render_forgot(scene: (App, Local), light: bool) -> image::RgbaImage {
    let (app, local) = scene;
    render_register(&app, &local, light)
}

/// "Forgot your password?" on a username instance: "Recover your account" (Username,
/// Recovery key, New password, Confirm new password, the disabled "Reset password"), the
/// hint, "I have a reset link from an admin", "Back to sign-in".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forgot_recover_matches_golden() {
    let scene = forgot_screen(true, false, Vec::new());
    assert_matches_golden(
        "forgot_recover",
        &render_forgot(scene, false),
        DEFAULT_TOLERANCE,
    );
}

/// `forgot_recover.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_forgot_recover_matches_golden() {
    let scene = forgot_screen(true, false, Vec::new());
    assert_matches_golden(
        "light_forgot_recover",
        &render_forgot(scene, true),
        DEFAULT_TOLERANCE,
    );
}

/// The kit's page filled in and refused by the server: its message under the key.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forgot_recover_error_matches_golden() {
    let scene = forgot_screen(true, false, forgot_kit_refused());
    assert_matches_golden(
        "forgot_recover_error",
        &render_forgot(scene, false),
        DEFAULT_TOLERANCE,
    );
}

/// `forgot_recover_error.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_forgot_recover_error_matches_golden() {
    let scene = forgot_screen(true, false, forgot_kit_refused());
    assert_matches_golden(
        "light_forgot_recover_error",
        &render_forgot(scene, true),
        DEFAULT_TOLERANCE,
    );
}

/// The new key after the recovery: "Your recovery kit" with the recovered text, the key,
/// the warning, "Copy", the tick, the disabled "Done".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forgot_new_key_matches_golden() {
    let scene = forgot_screen(true, false, forgot_new_key());
    assert_matches_golden(
        "forgot_new_key",
        &render_forgot(scene, false),
        DEFAULT_TOLERANCE,
    );
}

/// `forgot_new_key.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_forgot_new_key_matches_golden() {
    let scene = forgot_screen(true, false, forgot_new_key());
    assert_matches_golden(
        "light_forgot_new_key",
        &render_forgot(scene, true),
        DEFAULT_TOLERANCE,
    );
}

/// "I have a reset link from an admin": "Reset password", the paste field, "Continue",
/// "Use your recovery kit", "Back to sign-in".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forgot_link_matches_golden() {
    let scene = forgot_screen(
        true,
        false,
        vec![forgot_ui(
            flaxative_ui::screens::login::forgot::Message::UseLink,
        )],
    );
    assert_matches_golden(
        "forgot_link",
        &render_forgot(scene, false),
        DEFAULT_TOLERANCE,
    );
}

/// `forgot_link.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_forgot_link_matches_golden() {
    let scene = forgot_screen(
        true,
        false,
        vec![forgot_ui(
            flaxative_ui::screens::login::forgot::Message::UseLink,
        )],
    );
    assert_matches_golden(
        "light_forgot_link",
        &render_forgot(scene, true),
        DEFAULT_TOLERANCE,
    );
}

/// "I have a reset link" on an email instance that sends email: the reset link's page, with
/// "Request a new reset link" (#1461).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forgot_link_email_matches_golden() {
    let scene = forgot_screen(
        false,
        true,
        vec![forgot_ui(
            flaxative_ui::screens::login::forgot::Message::UseLink,
        )],
    );
    assert_matches_golden(
        "forgot_link_email",
        &render_forgot(scene, false),
        DEFAULT_TOLERANCE,
    );
}

/// `forgot_link_email.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_forgot_link_email_matches_golden() {
    let scene = forgot_screen(
        false,
        true,
        vec![forgot_ui(
            flaxative_ui::screens::login::forgot::Message::UseLink,
        )],
    );
    assert_matches_golden(
        "light_forgot_link_email",
        &render_forgot(scene, true),
        DEFAULT_TOLERANCE,
    );
}

/// "Forgot your password?" on an email instance that sends email (#1461,
/// `ForgotPasswordForm.tsx`): the line, Email filled in, "Send reset link", "I have a reset
/// link", "Back to sign-in", "Don't have an account? Register".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forgot_email_matches_golden() {
    let scene = forgot_screen(
        false,
        true,
        vec![forgot_ui(
            flaxative_ui::screens::login::forgot::Message::EmailChanged(
                "charles@example.com".to_owned(),
            ),
        )],
    );
    assert_matches_golden(
        "forgot_email",
        &render_forgot(scene, false),
        DEFAULT_TOLERANCE,
    );
}

/// The email page's request taken: "Check your email", its line, "I have a reset link",
/// "Return to sign-in".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forgot_email_sent_matches_golden() {
    use flaxative_ui::screens::login::forgot::Message;
    let scene = forgot_screen(
        false,
        true,
        vec![
            forgot_ui(Message::EmailChanged("charles@example.com".to_owned())),
            forgot_ui(Message::Submit),
            ForgotStep::Core(Box::new(CoreEvent::Api(ApiResult::ResetEmailSent))),
        ],
    );
    assert_matches_golden(
        "forgot_email_sent",
        &render_forgot(scene, false),
        DEFAULT_TOLERANCE,
    );
}

/// A valid link: "Set new password", New password, Confirm new password, "Reset
/// password", "Back to sign-in".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forgot_link_password_matches_golden() {
    let scene = forgot_screen(true, false, forgot_link_checked(true));
    assert_matches_golden(
        "forgot_link_password",
        &render_forgot(scene, false),
        DEFAULT_TOLERANCE,
    );
}

/// `forgot_link_password.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_forgot_link_password_matches_golden() {
    let scene = forgot_screen(true, false, forgot_link_checked(true));
    assert_matches_golden(
        "light_forgot_link_password",
        &render_forgot(scene, true),
        DEFAULT_TOLERANCE,
    );
}

/// An expired or used link: "Reset link invalid or expired", the username instance's
/// text, "Use your recovery kit", "Back to sign-in".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn forgot_link_invalid_matches_golden() {
    let scene = forgot_screen(true, false, forgot_link_checked(false));
    assert_matches_golden(
        "forgot_link_invalid",
        &render_forgot(scene, false),
        DEFAULT_TOLERANCE,
    );
}

/// `forgot_link_invalid.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_forgot_link_invalid_matches_golden() {
    let scene = forgot_screen(true, false, forgot_link_checked(false));
    assert_matches_golden(
        "light_forgot_link_invalid",
        &render_forgot(scene, true),
        DEFAULT_TOLERANCE,
    );
}

/// Start-up with a saved login (#1320): the store right after the startup load handed it a
/// token, the check of the token on its way; with `issues`, the instance could not be
/// reached and the check waits to start again.
fn startup_app(issues: bool) -> App {
    use flaxative_core::{CoreError, Effect, LocalSettings, PersistResult};
    use secrecy::SecretString;

    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    let effects = app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: Some(SecretString::from(
            "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0",
        )),
        settings: LocalSettings::new(uuid::Uuid::nil(), "status-token".to_owned()),
        cached_ready: None,
    }));
    if issues {
        let id = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Api { id, .. } => Some(*id),
                _ => None,
            })
            .expect("the discovery request");
        app.apply(CoreEvent::EffectFailed {
            id,
            error: CoreError::Network("connection refused".to_owned()),
        });
    }
    app
}

/// The start-up screen while the saved login is checked (#1320; `SplashScreen.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn startup_matches_golden() {
    let app = startup_app(false);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("startup", &image, DEFAULT_TOLERANCE);
}

/// The start-up screen once the instance could not be reached (#1320).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn startup_connection_issues_matches_golden() {
    let app = startup_app(true);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("startup_connection_issues", &image, DEFAULT_TOLERANCE);
}

/// `startup.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_startup_matches_golden() {
    let app = startup_app(false);
    let local = local_for(&app);
    assert_matches_golden(
        "light_startup",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// `startup_connection_issues.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_startup_connection_issues_matches_golden() {
    let app = startup_app(true);
    let local = local_for(&app);
    assert_matches_golden(
        "light_startup_connection_issues",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

// Multiple instances and accounts, plan Task 21: adding an account, and an account that is
// not fine while another is signed in (spec §6.3, §6.4). The client is drawn as the window
// draws it (`view_client`).

/// Account `n` (from 1).
fn account_key(n: u32) -> flaxative_core::AccountKey {
    flaxative_core::AccountKey::from_stored(n).expect("a key")
}

/// `snapshot` drawn as the window draws it, in Light, with the view-local state `local`.
fn render_scene_light(
    snapshot: &flaxative_core::ClientSnapshot,
    local: &Local,
) -> image::RgbaImage {
    let mut offscreen =
        flaxative_ui::testing::Offscreen::wgpu().with_theme(flaxative_ui::theme::Theme::LIGHT);
    offscreen.render(flaxative_ui::view_client(snapshot, local), SIZE)
}

/// The basic scenario's account (`a1`, in front), `otto` on the second world (`a2`) and an
/// account being added (`a3`) on the front account's instance: the login screen in the
/// content area with "Back", the grouped rail of the two listed accounts beside it (plan
/// Task 20).
fn adding_scene() -> (flaxative_core::ClientSnapshot, Local) {
    use std::sync::Arc;
    let front = basic_scenario();
    let other = common::second_world_app();
    let adding = App::new(CoreConfig::new(front.session.instance.clone()));
    let mut local = local_for(&adding);
    common::load_fixture_images(&front, &mut local);
    common::load_fixture_images(&other, &mut local);
    let snapshot = flaxative_core::ClientSnapshot::from_parts(
        Arc::clone(&front.machine),
        vec![
            (account_key(1), Arc::new(front)),
            (account_key(2), Arc::new(other)),
        ],
        Some(account_key(1)),
        Some((account_key(3), Arc::new(adding))),
    )
    .expect("the snapshot has an account");
    (snapshot, local)
}

/// `local` with the images of every account `snapshot` lists, as the window asks for the
/// other rail groups' images (plan Task 20).
fn with_listed_images(snapshot: &flaxative_core::ClientSnapshot, mut local: Local) -> Local {
    for (_, app) in &snapshot.accounts {
        common::load_fixture_images(app, &mut local);
    }
    local
}

/// The basic scenario's account (`a1`) and `other` (`a2`, in front).
fn second_in_front(other: App) -> flaxative_core::ClientSnapshot {
    use std::sync::Arc;
    let first = basic_scenario();
    flaxative_core::ClientSnapshot::from_parts(
        Arc::clone(&first.machine),
        vec![
            (account_key(1), Arc::new(first)),
            (account_key(2), Arc::new(other)),
        ],
        Some(account_key(2)),
        None,
    )
    .expect("the snapshot has an account")
}

/// The second account's stored token checked on `localhost:4568`, which cannot be reached:
/// the start-up screen beside the grouped rail, the connection-issues row naming the
/// instance.
fn unreachable_scene() -> (flaxative_core::ClientSnapshot, Local) {
    use flaxative_core::{CoreError, Effect, LocalSettings, PersistResult};
    use secrecy::SecretString;

    let instance = Url::parse("http://localhost:4568/").expect("instance URL");
    let mut app = App::new(CoreConfig::new(instance.clone()));
    let mut settings = LocalSettings::new(uuid::Uuid::nil(), "status-token".to_owned());
    settings.instance_url = instance;
    let effects = app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: Some(SecretString::from(
            "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0",
        )),
        settings,
        cached_ready: None,
    }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the discovery request");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("connection refused".to_owned()),
    });
    let local = local_for(&app);
    let snapshot = second_in_front(app);
    let local = with_listed_images(&snapshot, local);
    (snapshot, local)
}

/// `otto` on the second world (`a2`, in front), its token refused by its gateway: the login
/// screen of `elsewhere.example` beside the grouped rail, where its group has only its home
/// button, "otto" filled in, "Remove this account" under the form.
fn rejected_scene() -> (flaxative_core::ClientSnapshot, Local) {
    use flaxative_core::{AccountRecord, GatewayState};

    let mut app = common::second_world_app();
    app.apply(CoreEvent::GatewayState(GatewayState::AuthFailed));
    let instance = app.session.instance.clone();
    let mut local = local_for(&app);
    let snapshot = second_in_front(app).with_records(vec![AccountRecord {
        key: account_key(2),
        instance,
        user_id: Some(Snowflake(1_554_290_000_000_000_001)),
        username: Some("otto".to_owned()),
        avatar: None,
        collapsed: false,
    }]);
    flaxative_ui::screens::main::account_state::prefill(&snapshot, &mut local.login);
    let local = with_listed_images(&snapshot, local);
    (snapshot, local)
}

/// Adding an account (plan Task 21, spec §6.3).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn add_account_screen_matches_golden() {
    let (snapshot, local) = adding_scene();
    let image = render(flaxative_ui::view_client(&snapshot, &local), SIZE);
    assert_matches_golden("add_account_screen", &image, DEFAULT_TOLERANCE);
}

/// `add_account_screen.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_add_account_screen_matches_golden() {
    let (snapshot, local) = adding_scene();
    assert_matches_golden(
        "light_add_account_screen",
        &render_scene_light(&snapshot, &local),
        DEFAULT_TOLERANCE,
    );
}

/// An account whose instance cannot be reached, in front among two (plan Task 21, spec
/// §6.4).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn account_unreachable_banner_matches_golden() {
    let (snapshot, local) = unreachable_scene();
    let image = render(flaxative_ui::view_client(&snapshot, &local), SIZE);
    assert_matches_golden("account_unreachable_banner", &image, DEFAULT_TOLERANCE);
}

/// `account_unreachable_banner.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_account_unreachable_banner_matches_golden() {
    let (snapshot, local) = unreachable_scene();
    assert_matches_golden(
        "light_account_unreachable_banner",
        &render_scene_light(&snapshot, &local),
        DEFAULT_TOLERANCE,
    );
}

/// An account whose token was refused, in front among two (plan Task 21, spec §6.4).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn account_rejected_login_matches_golden() {
    let (snapshot, local) = rejected_scene();
    let image = render(flaxative_ui::view_client(&snapshot, &local), SIZE);
    assert_matches_golden("account_rejected_login", &image, DEFAULT_TOLERANCE);
}

/// `account_rejected_login.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_account_rejected_login_matches_golden() {
    let (snapshot, local) = rejected_scene();
    assert_matches_golden(
        "light_account_rejected_login",
        &render_scene_light(&snapshot, &local),
        DEFAULT_TOLERANCE,
    );
}

/// [`rejected_scene`] after "Remove this account": the Accounts tab's confirm over the
/// whole window (review of #1455, finding 1: every removal asks first).
fn rejected_remove_confirm_scene() -> (flaxative_core::ClientSnapshot, Local) {
    let (snapshot, mut local) = rejected_scene();
    local.removing_account = Some(snapshot.shown().0);
    (snapshot, local)
}

/// The login screen of a signed-out account with its "Remove this account" confirm up:
/// "Remove otto", what is deleted, "Cancel" and "Remove", over the dimmed rail and form.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn account_rejected_remove_confirm_matches_golden() {
    let (snapshot, local) = rejected_remove_confirm_scene();
    let image = render(flaxative_ui::view_client(&snapshot, &local), SIZE);
    assert_matches_golden("account_rejected_remove_confirm", &image, DEFAULT_TOLERANCE);
}

/// `account_rejected_remove_confirm.png` drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_account_rejected_remove_confirm_matches_golden() {
    let (snapshot, local) = rejected_remove_confirm_scene();
    assert_matches_golden(
        "light_account_rejected_remove_confirm",
        &render_scene_light(&snapshot, &local),
        DEFAULT_TOLERANCE,
    );
}

/// #general of the basic scenario (`main-general`): the guild rail, the channel list with
/// the selected channel, the chat with Markdown and inline code, the new-messages bar and
/// divider, the member list.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_chat_matches_golden() {
    let app = basic_scenario();
    let local = local_for(&app);
    assert_matches_golden("light_chat", &render_light(&app, &local), DEFAULT_TOLERANCE);
}

/// #general with a highlighted Rust code block (as `code_block_highlighted`) and a bot's
/// rich embed under it (as `embed_rich_fields`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_chat_embeds_code_matches_golden() {
    let mut messages = history();
    let mut value = serde_json::to_value(&messages[4]).expect("a message as JSON");
    value["id"] = json!("1554249000000000100");
    value["timestamp"] = json!("2026-11-11T13:57:00Z");
    value["content"] = json!(
        "Here is the cap:\n```rust\n/// Reconnects with backoff, capped at two minutes.\n\
         fn backoff(attempt: u32) -> Duration {\n    \
         let secs = 2u64.saturating_pow(attempt).min(120);\n    \
         Duration::from_secs(secs)\n}\n```"
    );
    messages.push(serde_json::from_value(value).expect("a message"));
    let (app, local) = with_embed_after(messages, 0);
    assert_matches_golden(
        "light_chat_embeds_code",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The member list with custom statuses and presences (`member_list_custom_status`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_matches_golden() {
    let (app, local) = member_list_custom_status_scene();
    assert_matches_golden(
        "light_member_list",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// A message's context menu (`message_context_menu`): items, separators, the danger rows,
/// with the pointer on "Copy text" to show a hovered row.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_context_menu_matches_golden() {
    let (app, local) = message_context_menu_scene();
    assert_matches_golden(
        "light_context_menu",
        &render_light_hovering(&app, &local, 740.0, 433.0),
        DEFAULT_TOLERANCE,
    );
}

/// The notification settings modal over the backdrop (`notification_settings_modal`):
/// radios, switches, a disabled section, the modal's buttons.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_modal_matches_golden() {
    let (app, local) = notification_settings_modal_scene();
    assert_matches_golden(
        "light_modal",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The voice panel connected, with the connection details and the ping graph open
/// (`voice_panel_connected`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_voice_panel_matches_golden() {
    let (app, local) = voice_panel_connected_scene();
    assert_matches_golden(
        "light_voice_panel",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// A call with two streams in the grid (`stream_grid`): the call view keeps its own dark
/// colours in every theme, the sidebar and chat around it are light.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_call_with_stream_matches_golden() {
    let (app, local) = grid_with_two_streams();
    assert_matches_golden(
        "light_call_with_stream",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Settings → Voice & video (`settings_voice`): dropdowns, sliders, the input meter, the
/// push-to-talk key, switches on and off.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_voice_matches_golden() {
    let (app, local) = settings_voice_scene();
    assert_matches_golden(
        "light_settings_voice",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Settings → Profile with a banner (`settings_profile`): text fields, the colour field,
/// the preview card.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_profile_matches_golden() {
    let app = settings_profile_app(true);
    let local = local_for(&app);
    assert_matches_golden(
        "light_settings_profile",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The in-game overlay's panel drawn with Light, opaque as on a display without a
/// compositor (its renderer takes the main window's theme): two rows, one speaking, one
/// muted, one live, on the tooltip background.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_overlay_matches_golden() {
    use flaxative_core::overlay::{
        AvatarRef, DeafMark, MuteMark, OverlayCorner, OverlayFrame, OverlayRow, OverlaySize,
    };
    use flaxative_ui::overlay::{self, Avatars};
    use flaxative_ui::theme::Theme;

    let row = |id: u64, name: &str| OverlayRow {
        user_id: id.to_string(),
        name: name.to_owned(),
        avatar: AvatarRef::Url(format!(
            "https://media.example.test/avatars/{id}/picture.png"
        )),
        speaking: false,
        mute: MuteMark::Unmuted,
        deaf: DeafMark::Hearing,
        live: false,
        camera: false,
        is_self: false,
    };
    let mut ada = row(1, "Ada Lovelace");
    ada.speaking = true;
    let mut grace = row(2, "Grace Hopper");
    grace.mute = MuteMark::Muted;
    let mut relay = row(3, "relay");
    relay.live = true;
    let frame = OverlayFrame {
        rows: vec![ada, grace, relay],
        more: 0,
        notes: Vec::new(),
        banner: None,
        corner: OverlayCorner::TopLeft,
        size: OverlaySize::Medium,
        opacity: 85,
        opaque: true,
    };
    let mut avatars = Avatars::new();
    for (n, url) in overlay::urls(&frame).into_iter().enumerate() {
        let shade = u8::try_from(60 + n * 60).unwrap_or(u8::MAX);
        avatars.insert_rgba(
            &url,
            image::RgbaImage::from_pixel(64, 64, image::Rgba([shade, 120, 220 - shade / 2, 255])),
        );
    }
    let theme = Theme::LIGHT;
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu().with_theme(theme);
    let image = offscreen.render_fitted(
        overlay::view::<UiMessage>(&frame, &avatars),
        (overlay::PANEL_MAX_WIDTH.ceil() as u32, 480),
        1.0,
        iced::Color {
            a: 1.0,
            ..theme.colors().background_tertiary
        },
    );
    assert_matches_golden("light_overlay", &image, DEFAULT_TOLERANCE);
}

// --- Settings 11: message display, time and date ------------------------------------------

/// The basic scenario's #general after `actions` (the account's settings and synced
/// preferences, written through the queue as the pages will write them).
fn chat_with(actions: Vec<flaxative_core::settings::SettingsAction>) -> image::RgbaImage {
    let mut app = basic_scenario();
    for action in actions {
        user(&mut app, UserAction::Settings(action));
    }
    let local = local_for(&app);
    render(view(&app, &local), SIZE)
}

fn settings_write(
    patch: fluxer_proto::models::UserSettingsPatch,
) -> flaxative_core::settings::SettingsAction {
    flaxative_core::settings::SettingsAction::Write(Box::new(patch))
}

fn dense_write() -> flaxative_core::settings::SettingsAction {
    settings_write(fluxer_proto::models::UserSettingsPatch {
        message_display_compact: Some(true),
        ..Default::default()
    })
}

fn prefs_write(
    change: flaxative_core::settings::queue::PrefsChange,
) -> flaxative_core::settings::SettingsAction {
    flaxative_core::settings::SettingsAction::WritePrefs(vec![change])
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_dense_matches_golden() {
    let image = chat_with(vec![dense_write()]);
    assert_matches_golden("chat_dense", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_dense_avatars_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let image = chat_with(vec![
        dense_write(),
        prefs_write(PrefsChange::ShowUserAvatarsInCompactMode(true)),
    ]);
    assert_matches_golden("chat_dense_avatars", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_spacing_0_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let image = chat_with(vec![prefs_write(PrefsChange::MessageGroupSpacing(0.0))]);
    assert_matches_golden("chat_spacing_0", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_spacing_24_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let image = chat_with(vec![prefs_write(PrefsChange::MessageGroupSpacing(24.0))]);
    assert_matches_golden("chat_spacing_24", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_font_12_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let image = chat_with(vec![prefs_write(PrefsChange::FontSize(12.0))]);
    assert_matches_golden("chat_font_12", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_font_24_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let image = chat_with(vec![prefs_write(PrefsChange::FontSize(24.0))]);
    assert_matches_golden("chat_font_24", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_24_hour_matches_golden() {
    let image = chat_with(vec![settings_write(
        fluxer_proto::models::UserSettingsPatch {
            time_format: Some(fluxer_proto::TimeFormat::TwentyFourHour),
            ..Default::default()
        },
    )]);
    assert_matches_golden("chat_24_hour", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_day_first_matches_golden() {
    // A message with dated `<t:…>` timestamps, the dates in the day-first preset.
    let mut app = basic_scenario();
    let mut frame: Value =
        serde_json::from_str(MESSAGE_CREATE).expect("the MESSAGE_CREATE fixture");
    frame["d"]["id"] = json!("1554250000000000009");
    frame["d"]["timestamp"] = json!("2026-11-11T14:04:00Z");
    frame["d"]["content"] = json!("The window opens <t:1795017600:d> and closes <t:1795104000:s>.");
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    user(
        &mut app,
        UserAction::Settings(settings_write(fluxer_proto::models::UserSettingsPatch {
            timestamp_format: Some(fluxer_proto::TimestampFormat::DayMonthYear),
            ..Default::default()
        })),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("chat_day_first", &image, DEFAULT_TOLERANCE);
}

/// The media menu (#1211, `MediaMenuData.tsx`) opened by a right click on the first of the
/// user's four pictures: Add to favorites; Copy image, Download image, Copy image link, Open
/// image link.
fn with_media_menu() -> (App, Local) {
    let (app, mut local) = with_showcase_mine(&[SHOWCASE_FOUR_IMAGES]);
    let message_id = Snowflake(SHOWCASE_FOUR_IMAGES);
    let attachment = app
        .messages
        .by_channel
        .get(&GENERAL)
        .and_then(|channel| channel.items.get(&message_id))
        .and_then(|record| record.message.attachments.first())
        .expect("the first picture")
        .id;
    local.account.menus.open = Some(flaxative_ui::screens::main::menus::Open {
        target: flaxative_ui::screens::main::menus::Target::Media {
            channel_id: GENERAL,
            message_id,
            media: flaxative_core::MediaItem::Attachment(attachment),
        },
        position: iced::Point::new(560.0, 420.0),
        top_right: false,
        submenu: None,
        mark_read: None,
    });
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn media_menu_matches_golden() {
    let (app, local) = with_media_menu();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("media_menu", &image, DEFAULT_TOLERANCE);
}

/// [`media_menu_matches_golden`] with the light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_media_menu_matches_golden() {
    let (app, local) = with_media_menu();
    assert_matches_golden(
        "light_media_menu",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

// Settings → Account (Settings plan, Task 15): the page's own two sections and its modals,
// on the scenes of `common/account.rs` (made-up values only).

#[path = "common/account.rs"]
mod account_scenes;

/// Settings → Account's own sections, "Sign-in details" then "Danger zone", next to the
/// navigation, with the page's open modal over them; `state` is the settings screen's. They
/// are drawn alone, as `settings_updates_section` is: the Security (Settings plan, Task 16)
/// and Blocked users sections between them on the real page do not move them.
fn account_sections<'a>(
    app: &App,
    state: &flaxative_ui::screens::settings::State,
) -> flaxative_ui::Element<'a, UiMessage> {
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, account};
    use flaxative_ui::theme::palette;
    use iced::widget::{column, container, row, rule, scrollable};
    use iced::{Fill, Padding};

    let padded = |section: flaxative_ui::Element<'a, SettingsMessage>| {
        container(section).padding(Padding {
            top: 24.0,
            bottom: 24.0,
            ..Padding::ZERO
        })
    };
    let page = account::model(app).expect("logged in");
    let sections = column![
        padded(account::view(&page, &state.account)),
        rule::horizontal(1).style(palette::rule::default),
        padded(account::danger_zone_view()),
    ];
    let content = container(
        scrollable(
            container(container(sections).max_width(740.0).width(Fill))
                .center_x(Fill)
                .padding(Padding {
                    left: 32.0,
                    right: 32.0,
                    ..Padding::ZERO
                }),
        )
        .width(Fill)
        .height(Fill),
    )
    .width(Fill)
    .height(Fill)
    .style(palette::container::secondary);
    let nav = settings::model(app).nav;
    let screen: flaxative_ui::Element<'a, SettingsMessage> =
        row![settings::nav::view_with_footer(&nav, None), content].into();
    account::over(screen, app, &state.account).map(UiMessage::Settings)
}

/// `message` of the Account page through the settings screen's update into the store, as
/// the shell sends it.
fn account_message(
    app: &mut App,
    state: &mut flaxative_ui::screens::settings::State,
    message: flaxative_ui::screens::settings::account::AccountMessage,
) {
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, Outcome};
    let message = SettingsMessage::Account(message);
    settings::apply_local(state, &message);
    let actions = match settings::update_with(state, message, app) {
        Outcome::Action(action) => vec![action],
        Outcome::Actions(actions) => actions,
        _ => Vec::new(),
    };
    for action in actions {
        user(app, action);
    }
    settings::sync(state, app);
}

/// The username instance's page (the owner's) with a kit made yesterday: "Sign-in details"
/// with the password row ("Last changed: 10/2/2026, 4:20 PM", "Change password") and the
/// recovery kit row ("Created: Yesterday at 6:04 PM", "Create a new kit"), no email row,
/// "Log out"; "Danger zone" under it (`AccountTab.tsx`, `RecoveryKitSettings.tsx`,
/// `DangerZoneTab.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_account_matches_golden() {
    let mut app = account_scenes::account_app(true);
    account_scenes::kit_status(&mut app, true);
    let image = render(account_sections(&app, &Default::default()), SIZE);
    assert_matches_golden("settings_account", &image, DEFAULT_TOLERANCE);
}

/// The same without a kit: the "Save a recovery kit" alert above the card with "Create
/// recovery kit" and "Not now", the row's warning "You don't have a recovery kit yet" and its
/// primary "Create recovery kit".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_account_no_kit_matches_golden() {
    let mut app = account_scenes::account_app(true);
    account_scenes::kit_status(&mut app, false);
    let image = render(account_sections(&app, &Default::default()), SIZE);
    assert_matches_golden("settings_account_no_kit", &image, DEFAULT_TOLERANCE);
}

/// An email-identity instance: the masked address with "Reveal", the password row with
/// "Change your password in the web app." and no button, no recovery kit.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_account_email_identity_matches_golden() {
    let app = account_scenes::account_app(false);
    let image = render(account_sections(&app, &Default::default()), SIZE);
    assert_matches_golden("settings_account_email_identity", &image, DEFAULT_TOLERANCE);
}

/// "Update your password" over `settings_account` (`PasswordChangeModal.tsx`, the username
/// stage): "Choose a new password.", both fields masked with the same made-up password,
/// "Cancel" and the enabled "Change password".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn password_modal_matches_golden() {
    use flaxative_core::settings::Typed;
    use flaxative_ui::screens::settings::account::{AccountMessage, PasswordField};
    let mut app = account_scenes::account_app(true);
    account_scenes::kit_status(&mut app, true);
    let mut state = flaxative_ui::screens::settings::State::default();
    account_message(&mut app, &mut state, AccountMessage::OpenPassword);
    for field in [PasswordField::New, PasswordField::Confirm] {
        account_message(
            &mut app,
            &mut state,
            AccountMessage::PasswordInput(field, Typed::new(account_scenes::NEW_PASSWORD)),
        );
    }
    let image = render(account_sections(&app, &state), SIZE);
    assert_matches_golden("password_modal", &image, DEFAULT_TOLERANCE);
}

/// The same after Enter with two different passwords: "The passwords don't match." under
/// the second field, its border red, "Change password" disabled.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn password_modal_mismatch_matches_golden() {
    use flaxative_core::settings::Typed;
    use flaxative_ui::screens::settings::account::{AccountMessage, PasswordField};
    let mut app = account_scenes::account_app(true);
    account_scenes::kit_status(&mut app, true);
    let mut state = flaxative_ui::screens::settings::State::default();
    account_message(&mut app, &mut state, AccountMessage::OpenPassword);
    for (field, text) in [
        (PasswordField::New, account_scenes::NEW_PASSWORD),
        (PasswordField::Confirm, "EXAMPLE-OTHER"),
    ] {
        account_message(
            &mut app,
            &mut state,
            AccountMessage::PasswordInput(field, Typed::new(text)),
        );
    }
    account_message(&mut app, &mut state, AccountMessage::SubmitPassword);
    let image = render(account_sections(&app, &state), SIZE);
    assert_matches_golden("password_modal_mismatch", &image, DEFAULT_TOLERANCE);
}

/// "Your recovery kit" over the page, just created from the alert (`RecoveryKitModal.tsx`):
/// the description, the made-up key in eight groups of four on two lines, the warning,
/// "Copy", the unticked "I've stored my recovery kit somewhere safe", "Done" disabled; no X.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn recovery_kit_modal_matches_golden() {
    let app = account_scenes::kit_modal_app();
    let image = render(account_sections(&app, &Default::default()), SIZE);
    assert_matches_golden("recovery_kit_modal", &image, DEFAULT_TOLERANCE);
}

/// "Delete account" for a user who owns no community (`AccountDeleteModal.tsx`): the
/// question, "Important information" with its four-point timeline, the "User settings >
/// Privacy" disclaimer, "Cancel" and the red "Delete account".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn delete_account_modal_matches_golden() {
    use flaxative_ui::screens::settings::account::AccountMessage;
    let mut app = account_scenes::account_app(true);
    account_scenes::kit_status(&mut app, true);
    account_scenes::without_owned_guild(&mut app);
    let mut state = flaxative_ui::screens::settings::State::default();
    account_message(&mut app, &mut state, AccountMessage::OpenDelete);
    let image = render(account_sections(&app, &state), SIZE);
    assert_matches_golden("delete_account_modal", &image, DEFAULT_TOLERANCE);
}

/// "Delete account" for the owner of the fixtures' Forked (`GuildOwnershipWarningModal.tsx`):
/// "Cannot delete account", the sentence, Forked with its acronym, the transfer help, no
/// footer.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn delete_account_owner_warning_matches_golden() {
    use flaxative_ui::screens::settings::account::AccountMessage;
    let mut app = account_scenes::account_app(true);
    account_scenes::kit_status(&mut app, true);
    let mut state = flaxative_ui::screens::settings::State::default();
    account_message(&mut app, &mut state, AccountMessage::OpenDelete);
    let image = render(account_sections(&app, &state), SIZE);
    assert_matches_golden("delete_account_owner_warning", &image, DEFAULT_TOLERANCE);
}

/// "Disable account" (`AccountDisableModal.tsx`): the sentence, "Cancel" and the primary
/// "Disable account".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn disable_account_modal_matches_golden() {
    use flaxative_ui::screens::settings::account::AccountMessage;
    let mut app = account_scenes::account_app(true);
    account_scenes::kit_status(&mut app, true);
    let mut state = flaxative_ui::screens::settings::State::default();
    account_message(&mut app, &mut state, AccountMessage::OpenDisable);
    let image = render(account_sections(&app, &state), SIZE);
    assert_matches_golden("disable_account_modal", &image, DEFAULT_TOLERANCE);
}

// Settings plan Task 12: Settings → Themes, Appearance and Language. The Appearance page of
// the basic scenario is `settings_appearance_matches_golden` (`settings-appearance`).

/// The basic scenario with the settings open on `tab` after `actions`.
fn settings_page(tab: SettingsTab, actions: Vec<flaxative_core::settings::SettingsAction>) -> App {
    let mut app = basic_scenario();
    for action in actions {
        user(&mut app, UserAction::Settings(action));
    }
    user(&mut app, UserAction::OpenSettings(Some(tab)));
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_themes_matches_golden() {
    let app = settings_page(SettingsTab::Themes, Vec::new());
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_themes", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_themes_light_matches_golden() {
    let app = settings_page(
        SettingsTab::Themes,
        vec![settings_write(fluxer_proto::models::UserSettingsPatch {
            theme: Some(fluxer_proto::Theme::Light),
            ..Default::default()
        })],
    );
    let local = local_for(&app);
    assert_matches_golden(
        "settings_themes_light",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// [`settings_page`] on Themes as the account `front` of two (multi-instance plan Task 23):
/// the basic scenario's account first in rail order (the appearance account), a second on
/// `elsewhere.example`, as the client keeps them in the machine.
fn settings_themes_of_two(front: u32) -> App {
    use flaxative_core::machine::{AccountBrief, AccountHealth, AppearanceSource};
    let mut app = settings_page(SettingsTab::Themes, Vec::new());
    let values = flaxative_core::selectors::settings_pages::own_appearance(&app);
    let key = |n| flaxative_core::AccountKey::from_stored(n).expect("a key");
    let brief = |n, label: &str| AccountBrief {
        key: key(n),
        label: label.to_owned(),
        tooltip: None,
        health: AccountHealth::Online,
        collapsed: false,
    };
    let machine = std::sync::Arc::make_mut(&mut app.machine);
    machine.accounts = vec![brief(1, "fluxer.forked.io"), brief(2, "elsewhere.example")];
    machine.front = Some(key(front));
    machine.appearance = AppearanceSource {
        account: Some(key(1)),
        values,
    };
    app
}

/// Themes with two accounts, the appearance account in front: "This account" with "Sync theme
/// across devices", before "Base theme".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_themes_this_account_first_matches_golden() {
    let app = settings_themes_of_two(1);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "settings_themes_this_account_first",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`settings_themes_this_account_first_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_themes_this_account_first_matches_golden() {
    let app = settings_themes_of_two(1);
    let local = local_for(&app);
    assert_matches_golden(
        "light_settings_themes_this_account_first",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Themes with two accounts, the second in front: "Use the desktop app theme for this
/// account" on and disabled, with "The window follows fluxer.forked.io.".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_themes_this_account_other_matches_golden() {
    let app = settings_themes_of_two(2);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "settings_themes_this_account_other",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`settings_themes_this_account_other_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_themes_this_account_other_matches_golden() {
    let app = settings_themes_of_two(2);
    let local = local_for(&app);
    assert_matches_golden(
        "light_settings_themes_this_account_other",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Dense with "Hide user avatars" shown and the chat font at 18 px (its reset shown). Taller
/// than the other screens, to show the whole page.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_appearance_dense_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let app = settings_page(
        SettingsTab::Appearance,
        vec![dense_write(), prefs_write(PrefsChange::FontSize(18.0))],
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), (1280, 1280));
    assert_matches_golden("settings_appearance_dense", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_language_matches_golden() {
    let app = settings_page(SettingsTab::Language, Vec::new());
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_language", &image, DEFAULT_TOLERANCE);
}

// Settings plan Task 16: Account → Security, Devices, Authorized apps and their modals, on a
// username instance (the owner's), with the fixtures' made-up values only.

const SECURITY_SESSIONS: &str = include_str!("../../../fixtures/rest/account/sessions.json");
const SECURITY_PASSKEYS: &str = include_str!("../../../fixtures/rest/account/passkeys.json");
const SECURITY_AUTHORIZATIONS: &str =
    include_str!("../../../fixtures/rest/account/authorizations.json");
const SECURITY_BACKUP_CODES: &str =
    include_str!("../../../fixtures/rest/account/backup_codes.json");
/// A made-up `otpauth` text (the fixture user's example address, a visibly fake secret).
const SECURITY_OTPAUTH: &str =
    "otpauth://totp/Fluxer:charlie@example.com?secret=EXAMPLETOTPSECRET&issuer=Fluxer";
/// The Account page down to the end of the Security section.
const SECURITY_TALL: (u32, u32) = (1280, 1040);

/// The basic scenario on a username instance, the clock at 2026-11-22 12:00 UTC.
fn security_app() -> App {
    let mut app = basic_scenario();
    app.session.username_sign_in = true;
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            fluxer_proto::Timestamp::from_unix_millis(1_795_348_800_000).expect("a time"),
        ));
    app
}

/// Account open, its passkeys listed (`with_passkeys`) or none.
fn security_on_account(app: &mut App, with_passkeys: bool) {
    user(
        app,
        UserAction::OpenSettings(Some(SettingsTab::AccountSecurity)),
    );
    let passkeys = if with_passkeys {
        serde_json::from_str(SECURITY_PASSKEYS).expect("passkeys fixture")
    } else {
        Vec::new()
    };
    app.apply(CoreEvent::Api(ApiResult::Passkeys(passkeys)));
}

fn security_with_totp(app: &mut App) {
    let mut me = app.session.user().expect("logged in").clone();
    me.mfa_enabled = true;
    me.authenticator_types = vec![fluxer_proto::models::AuthenticatorType::Totp];
    app.apply(CoreEvent::Gateway(fluxer_proto::GatewayEvent::UserUpdate(
        Box::new(me),
    )));
}

/// Runs `message` on the screen as the shell does.
fn security_act(
    app: &mut App,
    local: &mut Local,
    message: flaxative_ui::screens::settings::security::Message,
) {
    let message = flaxative_ui::screens::settings::Message::Security(message);
    flaxative_ui::screens::settings::apply_local(&mut local.settings, &message);
    match flaxative_ui::screens::settings::update_with(&mut local.settings, message, app) {
        flaxative_ui::screens::settings::Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        flaxative_ui::screens::settings::Outcome::Actions(actions) => {
            for action in actions {
                app.apply(CoreEvent::User(action));
            }
        }
        _ => {}
    }
    let _ = flaxative_ui::screens::settings::sync(&mut local.settings, app);
}

fn security_on_devices(app: &mut App) {
    user(app, UserAction::OpenSettings(Some(SettingsTab::Devices)));
    app.apply(CoreEvent::Api(ApiResult::Sessions(
        serde_json::from_str(SECURITY_SESSIONS).expect("sessions fixture"),
    )));
}

fn security_on_apps(app: &mut App) {
    user(
        app,
        UserAction::OpenSettings(Some(SettingsTab::AuthorizedApps)),
    );
    app.apply(CoreEvent::Api(ApiResult::Authorizations(
        serde_json::from_str(SECURITY_AUTHORIZATIONS).expect("authorizations fixture"),
    )));
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_security_off_matches_golden() {
    let mut app = security_app();
    security_on_account(&mut app, true);
    let local = local_for(&app);
    let image = render(view(&app, &local), SECURITY_TALL);
    assert_matches_golden("settings_security_off", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_security_on_matches_golden() {
    let mut app = security_app();
    security_with_totp(&mut app);
    security_on_account(&mut app, false);
    let local = local_for(&app);
    let image = render(view(&app, &local), SECURITY_TALL);
    assert_matches_golden("settings_security_on", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn totp_modal_matches_golden() {
    let mut app = security_app();
    security_on_account(&mut app, true);
    let mut local = local_for(&app);
    security_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::security::Message::SetUpTotp,
    );
    app.apply(CoreEvent::Api(ApiResult::TotpSecretPrepared {
        otpauth: secrecy::SecretString::from(SECURITY_OTPAUTH),
    }));
    security_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::security::Message::Totp(
            flaxative_ui::screens::settings::totp_modal::Message::Input("123".to_owned()),
        ),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("totp_modal", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn backup_codes_modal_matches_golden() {
    let mut app = security_app();
    security_with_totp(&mut app);
    security_on_account(&mut app, true);
    let mut local = local_for(&app);
    security_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::security::Message::ViewBackupCodes,
    );
    app.apply(CoreEvent::Api(ApiResult::BackupCodes(
        serde_json::from_str(SECURITY_BACKUP_CODES).expect("backup codes fixture"),
    )));
    assert!(flaxative_ui::screens::settings::backup_codes_modal::model(&app).is_some());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("backup_codes_modal", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_devices_matches_golden() {
    let mut app = security_app();
    security_on_devices(&mut app);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_devices", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn device_details_matches_golden() {
    let mut app = security_app();
    security_on_devices(&mut app);
    let mut local = local_for(&app);
    security_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::security::Message::Devices(
            flaxative_ui::screens::settings::devices::Message::Details(
                flaxative_core::settings::Private("EXAMPLE-SESSION-HASH-1".to_owned()),
            ),
        ),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("device_details", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_devices_selected_matches_golden() {
    let mut app = security_app();
    security_on_devices(&mut app);
    let mut local = local_for(&app);
    security_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::security::Message::Devices(
            flaxative_ui::screens::settings::devices::Message::Toggle(
                flaxative_core::settings::Private("EXAMPLE-SESSION-HASH-2".to_owned()),
            ),
        ),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_devices_selected", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_authorized_apps_matches_golden() {
    let mut app = security_app();
    security_on_apps(&mut app);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_authorized_apps", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn authorized_app_permissions_matches_golden() {
    let mut app = security_app();
    security_on_apps(&mut app);
    let mut local = local_for(&app);
    security_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::security::Message::Apps(
            flaxative_ui::screens::settings::authorized_apps::Message::Permissions(Snowflake(
                1_533_494_601_170_563_080,
            )),
        ),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("authorized_app_permissions", &image, DEFAULT_TOLERANCE);
}

// Settings plan Task 20: the Advanced rows.

/// Advanced → Appearance and Developer in developer mode (Settings plan Task 20): "Keyboard
/// hints" off, "Voice channel join behavior" with "Require double-click" on (so "Confirm
/// before joining" reads off and is greyed out), "Developer mode" on; the navigation lists
/// the Developer group's two tabs. The two sections alone beside the navigation, laid out as
/// the page lays out a panel.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_advanced_developer_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, advanced, nav};
    use flaxative_ui::theme::palette;
    use iced::widget::{column, container, row};
    use iced::{Fill, Padding};

    let app = settings_page(
        SettingsTab::AdvancedSettings,
        vec![
            prefs_write(PrefsChange::HideKeyboardHints(true)),
            prefs_write(PrefsChange::VoiceChannelJoinRequiresDoubleClick(true)),
            prefs_write(PrefsChange::ConfirmBeforeJoiningVoiceChannels(true)),
            flaxative_core::settings::developer_mode_change(true),
        ],
    );
    let model = settings::model(&app);
    let sections = column![
        advanced::rows_view(advanced::appearance_rows(&app)),
        advanced::rows_view(advanced::developer_rows(&app)),
    ]
    .spacing(24.0);
    let page = container(container(sections).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    let image = render(view.map(flaxative_ui::UiMessage::Settings), SIZE);
    assert_matches_golden("settings_advanced_developer", &image, DEFAULT_TOLERANCE);
}

/// The settings navigation in developer mode (Settings plan Task 20), tall enough to show
/// its end: the Developer group with "Applications", "Embed debugger" and "Design system".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_nav_developer_mode_matches_golden() {
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, nav};

    let app = settings_page(
        SettingsTab::AdvancedSettings,
        vec![flaxative_core::settings::developer_mode_change(true)],
    );
    let model = settings::model(&app);
    let view: flaxative_ui::Element<'_, SettingsMessage> = nav::view(&model.nav);
    let image = render(view.map(flaxative_ui::UiMessage::Settings), (252, 1000));
    assert_matches_golden("settings_nav_developer_mode", &image, DEFAULT_TOLERANCE);
}

/// "Join voice channel" over the main screen (Settings plan Task 20): "Confirm before joining
/// voice channels" is on and #Hangout's row was clicked.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_join_confirm_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let mut app = basic_scenario();
    user(
        &mut app,
        UserAction::Settings(prefs_write(PrefsChange::ConfirmBeforeJoiningVoiceChannels(
            true,
        ))),
    );
    let mut local = local_for(&app);
    local.account.voice_join_confirm = Some((Some(common::GUILD), HANGOUT));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_join_confirm", &image, DEFAULT_TOLERANCE);
}

// Settings plan Task 18: Settings → Privacy, its modals and the data-request wizard, the
// clock at 2026-11-22 12:00 UTC, with the fixtures' made-up values only.

/// The Privacy page down to the end of "Communication" (custom switches included).
const PRIVACY_TALL: (u32, u32) = (1280, 1500);
/// Far enough to reach the bottom of the page: the scroller stops at its end.
const PRIVACY_BOTTOM: f32 = 10_000.0;
/// The made-up dates typed in the wizard's "Time range" step.
const PRIVACY_START: &str = "2026-11-01";
const PRIVACY_END: &str = "2026-11-20 18:30";

/// The basic scenario, the clock stopped at 2026-11-22 12:00 UTC, Settings → Privacy open.
fn privacy_app() -> App {
    let mut app = basic_scenario();
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            fluxer_proto::Timestamp::from_unix_millis(1_795_348_800_000).expect("a time"),
        ));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::PrivacySafety)),
    );
    app
}

/// Runs a Privacy message on the screen as the shell does.
fn privacy_act(
    app: &mut App,
    local: &mut Local,
    message: flaxative_ui::screens::settings::privacy::Message,
) {
    let message = flaxative_ui::screens::settings::Message::Privacy(message);
    flaxative_ui::screens::settings::apply_local(&mut local.settings, &message);
    match flaxative_ui::screens::settings::update_with(&mut local.settings, message, app) {
        flaxative_ui::screens::settings::Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        flaxative_ui::screens::settings::Outcome::Actions(actions) => {
            for action in actions {
                app.apply(CoreEvent::User(action));
            }
        }
        _ => {}
    }
    let _ = flaxative_ui::screens::settings::sync(&mut local.settings, app);
}

/// A wizard message.
fn privacy_wizard(
    app: &mut App,
    local: &mut Local,
    message: flaxative_ui::screens::settings::data_request::Message,
) {
    privacy_act(
        app,
        local,
        flaxative_ui::screens::settings::privacy::Message::Wizard(message),
    );
}

/// The latest export as the server answers it, made up.
fn privacy_harvest(app: &mut App, status: &str, progress: u8) {
    let harvest: fluxer_proto::models::data_requests::Harvest = serde_json::from_value(json!({
        "harvest_id": "1554245914976059400",
        "status": status,
        "created_at": "2026-11-22T11:00:00.000Z",
        "progress_percent": progress,
        "expires_at": if status == "completed" { json!("2026-11-29T11:00:00.000Z") } else { json!(null) },
    }))
    .expect("harvest");
    app.apply(CoreEvent::Api(ApiResult::LatestHarvest(Some(Box::new(
        harvest,
    )))));
}

/// `app`'s screen with the settings page scrolled to its end.
fn privacy_bottom(app: &App, local: &Local) -> image::RgbaImage {
    use iced::{Event, Point, mouse};
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let at = Point::new(800.0, 400.0);
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels {
            x: 0.0,
            y: -PRIVACY_BOTTOM,
        },
    });
    offscreen.event(view(app, local), SIZE, at, &wheel);
    offscreen.render_at(view(app, local), SIZE, mouse::Cursor::Unavailable)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_privacy_matches_golden() {
    let app = privacy_app();
    let local = local_for(&app);
    let image = render(view(&app, &local), PRIVACY_TALL);
    assert_matches_golden("settings_privacy", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_privacy_calls_custom_matches_golden() {
    use flaxative_core::settings::privacy::Permission;
    use flaxative_ui::screens::settings::privacy::Message as Privacy;
    let mut app = privacy_app();
    let mut local = local_for(&app);
    privacy_act(&mut app, &mut local, Privacy::Callers(Permission::Custom));
    privacy_act(
        &mut app,
        &mut local,
        Privacy::GroupInvites(Permission::Custom),
    );
    let image = render(view(&app, &local), PRIVACY_TALL);
    assert_matches_golden("settings_privacy_calls_custom", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn dm_apply_to_all_modal_matches_golden() {
    use flaxative_core::settings::privacy::DmSenders;
    let mut app = privacy_app();
    let mut local = local_for(&app);
    privacy_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::privacy::Message::DirectMessages(
            DmSenders::Members,
            false,
        ),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("dm_apply_to_all_modal", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_activity_confirm_matches_golden() {
    let mut app = privacy_app();
    let mut local = local_for(&app);
    privacy_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::privacy::Message::VoiceActivity(false),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_activity_confirm", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_privacy_export_processing_matches_golden() {
    let mut app = privacy_app();
    privacy_harvest(&mut app, "processing", 42);
    let local = local_for(&app);
    let image = privacy_bottom(&app, &local);
    assert_matches_golden(
        "settings_privacy_export_processing",
        &image,
        DEFAULT_TOLERANCE,
    );
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_privacy_export_ready_matches_golden() {
    let mut app = privacy_app();
    privacy_harvest(&mut app, "completed", 100);
    let local = local_for(&app);
    let image = privacy_bottom(&app, &local);
    assert_matches_golden("settings_privacy_export_ready", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn data_request_scope_matches_golden() {
    let mut app = privacy_app();
    let mut local = local_for(&app);
    privacy_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::privacy::Message::ExportMyData,
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("data_request_scope", &image, DEFAULT_TOLERANCE);
}

/// The export wizard with "Custom selection", moved on `steps` times.
fn privacy_custom_export(app: &mut App, local: &mut Local, steps: usize) {
    use flaxative_core::settings::data_requests::Scope;
    use flaxative_ui::screens::settings::data_request::Message as Wizard;
    privacy_act(
        app,
        local,
        flaxative_ui::screens::settings::privacy::Message::ExportMyData,
    );
    privacy_wizard(app, local, Wizard::Scope(Scope::Custom));
    for _ in 0..steps {
        privacy_wizard(app, local, Wizard::Next);
    }
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn data_request_kinds_matches_golden() {
    use flaxative_core::settings::data_requests::Kind;
    use flaxative_ui::screens::settings::data_request::Message as Wizard;
    let mut app = privacy_app();
    let mut local = local_for(&app);
    privacy_custom_export(&mut app, &mut local, 1);
    privacy_wizard(&mut app, &mut local, Wizard::Kind(Kind::ClosedDms, false));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("data_request_kinds", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn data_request_communities_matches_golden() {
    use flaxative_ui::screens::settings::data_request::Message as Wizard;
    let mut app = privacy_app();
    let mut local = local_for(&app);
    privacy_custom_export(&mut app, &mut local, 2);
    let first = flaxative_core::selectors::settings_pages::data_request_guilds(&app)[0].0;
    privacy_wizard(
        &mut app,
        &mut local,
        Wizard::Guild(flaxative_core::settings::Private(first), true),
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("data_request_communities", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn data_request_when_matches_golden() {
    use flaxative_core::settings::data_requests::DateMode;
    use flaxative_ui::screens::settings::data_request::Message as Wizard;
    let mut app = privacy_app();
    let mut local = local_for(&app);
    privacy_custom_export(&mut app, &mut local, 3);
    privacy_wizard(&mut app, &mut local, Wizard::DateMode(DateMode::Custom));
    privacy_wizard(
        &mut app,
        &mut local,
        Wizard::Start(PRIVACY_START.to_owned()),
    );
    privacy_wizard(&mut app, &mut local, Wizard::End(PRIVACY_END.to_owned()));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("data_request_when", &image, DEFAULT_TOLERANCE);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn data_request_confirm_delete_matches_golden() {
    use flaxative_ui::screens::settings::data_request::Message as Wizard;
    let mut app = privacy_app();
    let mut local = local_for(&app);
    privacy_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::privacy::Message::DeleteMyMessages,
    );
    for _ in 0..4 {
        privacy_wizard(&mut app, &mut local, Wizard::Next);
    }
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("data_request_confirm_delete", &image, DEFAULT_TOLERANCE);
}

// Settings plan Task 19: Settings → Accessibility and what it changes, with made-up values
// only.

/// The basic scenario's #general with a newest message that has struck text and a link,
/// after `actions` (the account's synced preferences, written as the page writes them).
fn accessibility_chat(actions: Vec<flaxative_core::settings::SettingsAction>) -> App {
    let mut messages = history();
    let mut value = serde_json::to_value(&messages[4]).expect("a message as JSON");
    value["id"] = json!("1554249000000000190");
    value["timestamp"] = json!("2026-11-11T13:58:00Z");
    value["content"] = json!(
        "Moved to ~~Tuesday~~ Wednesday, notes at https://example.com/notes and \
         [the agenda](https://example.com/agenda)."
    );
    messages.push(serde_json::from_value(value).expect("a message"));
    let mut app = app_with_history(messages);
    for action in actions {
        user(&mut app, UserAction::Settings(action));
    }
    app
}

/// "Always underline links" on: the two links underlined, the struck word dimmed (the
/// default).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_links_underlined_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let app = accessibility_chat(vec![prefs_write(PrefsChange::AlwaysUnderlineLinks(true))]);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("chat_links_underlined", &image, DEFAULT_TOLERANCE);
}

/// "Dim strikethrough text" off: the struck word in the text's own colour.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_strikethrough_not_dimmed_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let app = accessibility_chat(vec![prefs_write(PrefsChange::DimStrikethroughText(false))]);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("chat_strikethrough_not_dimmed", &image, DEFAULT_TOLERANCE);
}

/// "Saturation" at 0 %: the chat drawn with the theme the shell builds from the store.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_saturation_0_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let app = accessibility_chat(vec![prefs_write(PrefsChange::SaturationFactor(0.0))]);
    let theme = flaxative_ui::app::app_theme(&app, None);
    let local = local_for(&app);
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu().with_theme(theme);
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("chat_saturation_0", &image, DEFAULT_TOLERANCE);
}

/// Settings → Accessibility of the basic scenario: Visual, Keyboard, Animation, Motion (the
/// sync switch disabled with its sentence: nothing reports the system's setting). Tall, to
/// show the whole page.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_accessibility_matches_golden() {
    let app = settings_page(SettingsTab::Accessibility, Vec::new());
    let local = local_for(&app);
    let image = render(view(&app, &local), (1280, 1400));
    assert_matches_golden("settings_accessibility", &image, DEFAULT_TOLERANCE);
}

/// Settings → Accessibility → Text-to-speech (read aloud 15, `AccessibilityTab.tsx:290-330`):
/// "Speech playback speed" at x1.0, "Natural voice" on with its description, "Narrator voice"
/// on Heart · English (United States), "Play sample". Tall, the whole page.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_accessibility_tts_matches_golden() {
    let app = settings_page(SettingsTab::Accessibility, Vec::new());
    let local = local_for(&app);
    let image = render(view(&app, &local), (1280, 1400));
    assert_matches_golden("settings_accessibility_tts", &image, DEFAULT_TOLERANCE);
}

/// The same while the voice model downloads: "Downloading the voice model… 42%" under the
/// narrator (switching the natural voice on fetches it, spec §7.2).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_accessibility_tts_downloading_matches_golden() {
    use flaxative_core::read_aloud::machine::SpeechEvent;
    use flaxative_core::settings::SettingsAction;
    use flaxative_core::settings::local::LocalChange;
    let mut app = settings_page(
        SettingsTab::Accessibility,
        vec![
            SettingsAction::Local(LocalChange::NaturalVoice(false)),
            SettingsAction::Local(LocalChange::NaturalVoice(true)),
        ],
    );
    app.apply(CoreEvent::Speech(SpeechEvent::Progress {
        done: 42,
        total: 100,
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), (1280, 1400));
    assert_matches_golden(
        "settings_accessibility_tts_downloading",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The same for an account whose language is French: no narrator, "Natural voices aren't
/// available in your language yet, so your system voice is used." (Q4).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_accessibility_tts_other_language_matches_golden() {
    let mut app = settings_page(SettingsTab::Accessibility, Vec::new());
    app.session.user_settings = Some(fluxer_proto::models::settings::UserSettings::from(
        serde_json::json!({ "locale": "fr" }),
    ));
    let local = local_for(&app);
    let image = render(view(&app, &local), (1280, 1400));
    #[rustfmt::skip]
    assert_matches_golden("settings_accessibility_tts_other_language", &image, DEFAULT_TOLERANCE);
}

/// Settings → Notifications scrolled to its end (read aloud 15, `TextToSpeech.tsx`): "Enable
/// /tts speech playback" on with its description, the callout "Adjust playback speed in
/// Accessibility.", "Automatic message narration" on "Never automatically".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_notifications_tts_matches_golden() {
    let app = notifications_settings([]);
    let image = render_scrolled(&app, COMPANION_APPS_SCROLL);
    assert_matches_golden("settings_notifications_tts", &image, DEFAULT_TOLERANCE);
}

/// The DM list with "DM message previews" at `mode` (the textchat scenario, a DM with hedy
/// added; ada's DM open and read, hedy's unread).
fn dm_previews(mode: fluxer_proto::prefs::DmPreview) -> image::RgbaImage {
    use flaxative_core::settings::queue::PrefsChange;
    let mut app = common::dm_previews_app();
    user(
        &mut app,
        UserAction::Settings(prefs_write(PrefsChange::DmMessagePreviewMode(mode.into()))),
    );
    let local = local_for(&app);
    render(view(&app, &local), SIZE)
}

/// "All messages": "You: See you at the meetup. I'll bring the stickers." under ada (its two
/// lines on one, cut at the row's end), "Hedy: Did the **new build** land?" under hedy, its
/// Markdown drawn ("new build" semibold; #1229), the group's "3 members".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn dm_list_previews_matches_golden() {
    let image = dm_previews(fluxer_proto::prefs::DmPreview::All);
    assert_matches_golden("dm_list_previews", &image, DEFAULT_TOLERANCE);
}

/// "Unread DMs only": hedy's preview alone.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn dm_list_previews_unread_only_matches_golden() {
    let image = dm_previews(fluxer_proto::prefs::DmPreview::UnreadOnly);
    assert_matches_golden("dm_list_previews_unread_only", &image, DEFAULT_TOLERANCE);
}

/// The DM with ada after its call button: "Start voice call", "Start a voice call?", the
/// Shift tip, Cancel and "Start voice call".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_confirm_modal_matches_golden() {
    let mut app = common::textchat_app(None);
    user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    let mut local = local_for(&app);
    let actions = flaxative_ui::screens::main::update(
        &mut local,
        flaxative_ui::screens::main::Message::Calls(
            flaxative_ui::screens::main::calls::Message::Start(common::DM_ADA),
        ),
        &app,
    );
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, UserAction::StartCall(_))),
        "the call waits for the confirmation: {actions:?}"
    );
    assert_eq!(local.account.call_confirm, Some(common::DM_ADA));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("call_confirm_modal", &image, DEFAULT_TOLERANCE);
}

// Settings plan Task 22: streaming privacy in the UI, with the fixtures' made-up values only.

/// `app` with its local settings loaded (the `[streamer]` table at its defaults), then each
/// `[streamer]` switch of `on` turned on.
fn with_streamer(app: &mut App, on: &[flaxative_core::settings::StreamerKey]) {
    use flaxative_core::settings::{LocalChange, SettingsAction};
    use flaxative_core::{LocalSettings, PersistResult};
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(uuid::Uuid::nil(), "a-token".to_owned()),
        cached_ready: None,
    }));
    for key in on {
        user(
            app,
            UserAction::Settings(SettingsAction::Local(LocalChange::Streamer(*key, true))),
        );
    }
}

/// Appearance → "Streaming privacy" (Settings plan Task 22): on by hand, "Turn on
/// automatically" on with the sandbox's sentence under it (the store was told no detector
/// could be made), the four masks at their defaults. The section alone beside the
/// navigation, laid out as the page lays out a panel.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_streaming_privacy_matches_golden() {
    use flaxative_core::settings::StreamerKey;
    use flaxative_core::settings::streamer::StreamerEvent;
    use flaxative_ui::screens::settings::{self, Message as SettingsMessage, nav, streamer};
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row};
    use iced::{Fill, Padding};

    let mut app = basic_scenario();
    with_streamer(&mut app, &[StreamerKey::Enabled, StreamerKey::AutoEnable]);
    app.apply(CoreEvent::Streamer(StreamerEvent::Unavailable(
        flaxative_core::games::Reason::Sandboxed,
    )));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let model = settings::model(&app);
    let section = streamer::view(&streamer::model(&app).expect("settings loaded"))
        .map(SettingsMessage::Streamer);
    let page = container(container(section).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    let image = render(view.map(flaxative_ui::UiMessage::Settings), SIZE);
    assert_matches_golden("settings_streaming_privacy", &image, DEFAULT_TOLERANCE);
}

/// Settings → Account while streaming privacy hides personal information (Settings plan
/// Task 22, `StreamerModeGate.tsx`): the eye mark, "Streaming privacy on", "Account and
/// security details are hidden", the sentence and "Open streaming privacy settings".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_account_gated_matches_golden() {
    let mut app = basic_scenario();
    with_streamer(&mut app, &[flaxative_core::settings::StreamerKey::Enabled]);
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AccountSecurity)),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_account_gated", &image, DEFAULT_TOLERANCE);
}

/// #general of the `dailyuse` scenario with streaming privacy on (Settings plan Task 22): the
/// bar across the top, "Come over: Invite link masked while sharing" in the link colour, and
/// "Invite masked" cards in place of Forked's, Weekend plans' and Lounge's.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn chat_invite_masked_matches_golden() {
    use common::dailyuse;
    let mut history: Vec<Message> = ["/invite/forked", "/invite/w33kend"]
        .iter()
        .flat_map(|needle| dailyuse::history_with(needle))
        .collect();
    let mut lounge = history[0].clone();
    lounge.id = Snowflake(1_554_264_092_858_908_999);
    lounge.content = "Come over: https://fluxer.forked.io/invite/lounge".to_owned();
    history.push(lounge);
    let mut app = dailyuse::dailyuse_app(history);
    for action in flaxative_ui::widgets::message_content::invite::unresolved(&app) {
        let effects = app.apply(CoreEvent::User(action));
        dailyuse::answer_fetches(&mut app, &effects);
    }
    with_streamer(&mut app, &[flaxative_core::settings::StreamerKey::Enabled]);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("chat_invite_masked", &image, DEFAULT_TOLERANCE);
}

/// #general's invite modal with streaming privacy on (Settings plan Task 22,
/// `InviteModal.tsx:310-311,523-532`): "Invite link is hidden while sharing:", "Link hidden
/// while sharing" in the link's place and "Copy" disabled.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn invite_modal_masked_matches_golden() {
    let (mut app, _) = invite_open();
    with_streamer(&mut app, &[flaxative_core::settings::StreamerKey::Enabled]);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("invite_modal_masked", &image, DEFAULT_TOLERANCE);
}

/// The basic scenario while a capture program runs and "Turn on automatically" is on
/// (Settings plan Task 22; the store told `Detected(true)`, as the detector's fake does):
/// "Streaming privacy is on." with "Turn off" across the top of the window.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn streamer_bar_matches_golden() {
    use flaxative_core::settings::streamer::StreamerEvent;
    let mut app = basic_scenario();
    with_streamer(
        &mut app,
        &[flaxative_core::settings::StreamerKey::AutoEnable],
    );
    app.apply(CoreEvent::Streamer(StreamerEvent::Detected(true)));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("streamer_bar", &image, DEFAULT_TOLERANCE);
}

/// Grace's full profile on "Overview" with streaming privacy on (Settings plan Task 22,
/// `UserNoteEditor.tsx:73-75`): as `profile_modal_overview`, without "Note".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_note_hidden_matches_golden() {
    let mut app = grace_in_forked();
    with_streamer(&mut app, &[flaxative_core::settings::StreamerKey::Enabled]);
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(common::GUILD),
            tab: flaxative_core::ProfileTab::Overview,
        },
    );
    answer_grace(&mut app);
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), (1280, 1024));
    assert_matches_golden("profile_note_hidden", &image, DEFAULT_TOLERANCE);
}

// #1244: what streaming privacy masks beyond Settings 22's table, with made-up values only.

/// Grace's popout as `profile_popout_full`, with streaming privacy on (#1244,
/// `UserProfileShared.tsx:515-517`): the bar across the top and no compact connections under
/// the membership dates.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn profile_popout_connections_hidden_matches_golden() {
    let mut app = grace_in_forked();
    with_streamer(&mut app, &[flaxative_core::settings::StreamerKey::Enabled]);
    let anchor = flaxative_core::ProfileAnchor {
        x: 1024.0,
        y: 100.0,
        width: 248.0,
        height: 40.0,
    };
    with_profile(&mut app, common::GRACE, anchor, {
        serde_json::from_str(include_str!(
            "../../../fixtures/dailyuse/profile_grace.json"
        ))
        .expect("profile_grace.json")
    });
    let local = local_with_badges(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "profile_popout_connections_hidden",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The DM with ada, its search bar's filters open on an empty query, with streaming privacy
/// on (#1244, `MessageSearchBarUtils.ts:47-54`): "from:", "has:", "mentions:" and the other
/// filters, without "in:".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn search_filters_masked_matches_golden() {
    let mut app = common::textchat_app(None);
    user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    with_streamer(&mut app, &[flaxative_core::settings::StreamerKey::Enabled]);
    let mut local = local_for(&app);
    local.account.search.suggesting = true;
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("search_filters_masked", &image, DEFAULT_TOLERANCE);
}

/// The DM list with "DM message previews" at "All" and streaming privacy on (#1244): ada's
/// last message reads "Ada: Join Invite link masked while sharing tonight".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn dm_preview_invite_masked_matches_golden() {
    use flaxative_core::settings::queue::PrefsChange;
    let mut app = common::dm_previews_app();
    with_streamer(&mut app, &[flaxative_core::settings::StreamerKey::Enabled]);
    user(
        &mut app,
        UserAction::Settings(prefs_write(PrefsChange::DmMessagePreviewMode(
            fluxer_proto::prefs::DmPreview::All.into(),
        ))),
    );
    let message = common::dm_message(
        common::DM_ADA,
        1_554_262_000_000_000_000,
        common::ADA,
        "Join https://fluxer.forked.io/invite/lounge tonight",
    );
    let event =
        fluxer_proto::GatewayEvent::from_dispatch("MESSAGE_CREATE", message).expect("a message");
    app.apply(CoreEvent::Gateway(event));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("dm_preview_invite_masked", &image, DEFAULT_TOLERANCE);
}

/// The inbox's "Mentions" with streaming privacy on (#1244): the mention's invite link reads
/// "Invite link masked while sharing", as its message row draws it in the chat.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn inbox_invite_masked_matches_golden() {
    use common::dailyuse;
    let mut mention = dailyuse::history_with("/invite/")[0].clone();
    mention.id = Snowflake(1_554_264_092_858_909_123);
    mention.content = "Come over: https://fluxer.forked.io/invite/lounge".to_owned();
    let mut app = dailyuse::dailyuse_app(Vec::new());
    with_streamer(&mut app, &[flaxative_core::settings::StreamerKey::Enabled]);
    user(
        &mut app,
        UserAction::OpenInbox(flaxative_core::chat::InboxTab::Mentions),
    );
    app.apply(CoreEvent::Api(ApiResult::RecentMentions(vec![mention])));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("inbox_invite_masked", &image, DEFAULT_TOLERANCE);
}

/// Passkeys the account's only second factor (set up in the web app) and one passkey left,
/// "Delete" pressed (#1231, `SecurityTab.tsx:234-286`): "Delete passkey" over the page, the
/// question naming it and the original's warning in `--alert-warning-color` under it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn passkey_delete_last_matches_golden() {
    let mut app = security_app();
    security_on_account(&mut app, true);
    let mut me = app.session.user().expect("logged in").clone();
    me.mfa_enabled = true;
    me.authenticator_types = vec![fluxer_proto::models::AuthenticatorType::WebAuthn];
    app.apply(CoreEvent::Gateway(fluxer_proto::GatewayEvent::UserUpdate(
        Box::new(me),
    )));
    let mut passkeys: Vec<fluxer_proto::models::Passkey> =
        serde_json::from_str(SECURITY_PASSKEYS).expect("passkeys fixture");
    passkeys.truncate(1);
    let id = passkeys[0].id.clone();
    app.apply(CoreEvent::Api(ApiResult::Passkeys(passkeys)));
    let mut local = local_for(&app);
    security_act(
        &mut app,
        &mut local,
        flaxative_ui::screens::settings::security::Message::DeletePasskey(
            flaxative_core::settings::Private(id),
        ),
    );
    assert!(app.user_settings.security.passkey_delete.is_some());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("passkey_delete_last", &image, DEFAULT_TOLERANCE);
}

/// The status popout of the `dailyuse` READY in developer mode with a known build (#1226,
/// `UserAreaPopout.tsx:603-631`): the action group ends with "Copy build info" and "Copy
/// voice diagnostics", each after its divider.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn status_popout_developer_matches_golden() {
    use flaxative_core::update::{BuildInfo, InstallCapability, UpdateEvent};
    use flaxative_ui::screens::main::{self, status_popout};
    use fluxer_proto::update::{Channel, PlatformKey};
    let mut app = common::dailyuse_app();
    status_clock(&mut app);
    app.apply(CoreEvent::Update(UpdateEvent::Started {
        build: BuildInfo {
            version: None,
            channel: Channel::Nightly,
            commit: "0123456789ab".to_owned(),
            platform: Some(PlatformKey::LinuxX86_64),
        },
        install: InstallCapability::Restart,
        install_location: None,
        now_ms: 1_000,
    }));
    user(
        &mut app,
        UserAction::Settings(flaxative_core::settings::developer_mode_change(true)),
    );
    let mut local = local_for(&app);
    let message = main::Message::StatusPopout(status_popout::Message::Open(USER_INFO));
    for action in main::update(&mut local, message, &app) {
        user(&mut app, action);
    }
    let model = status_popout::model(&app, &local.account.status).expect("open");
    assert!(model.copy_build_info && model.copy_voice_diagnostics == Some(None));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("status_popout_developer", &image, DEFAULT_TOLERANCE);
}

/// The developer-mode "Debug channel" dialog over the `dailyuse` scenario (#1243): "Channel
/// debug" with #general's record as indented JSON in a JSON code block
/// (`RecordDebugModal.tsx`, `DebugModal.module.css`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn record_debug_dialog_matches_golden() {
    use flaxative_core::record_debug::{RecordDebug, RecordKind};
    let mut app = common::dailyuse_app();
    user(
        &mut app,
        UserAction::Settings(flaxative_core::settings::developer_mode_change(true)),
    );
    user(
        &mut app,
        UserAction::OpenRecordDebug(RecordDebug {
            kind: RecordKind::Channel,
            id: common::GENERAL,
        }),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("record_debug_dialog", &image, DEFAULT_TOLERANCE);
}

// --- The member list's time played (#1257) ---------------------------------------------------

/// A `PRESENCE_UPDATE` in Forked for `user` playing `activity` (`{type, name, started_at?}`),
/// without a custom status.
fn playing_presence(app: &mut App, user: u64, username: &str, status: &str, activity: Value) {
    let frame = json!({
        "op": 0,
        "t": "PRESENCE_UPDATE",
        "s": 9,
        "d": {
            "user": {"id": user.to_string(), "username": username, "discriminator": "0000"},
            "status": status,
            "afk": false,
            "mobile": false,
            "custom_status": null,
            "activities": [activity],
            "guild_id": common::GUILD.to_string(),
        },
    });
    app.apply(CoreEvent::Gateway(common::dispatch(&frame.to_string())));
}

/// Forked's #general of the `dailyuse` READY at 2026-11-14 18:00: grace playing the made-up
/// "Example Quest" since 16:37 (1 h 23 min) and ada, idle, playing the made-up "Second
/// Example" without sharing a time; neither has a custom status.
fn member_list_play_time_scene() -> App {
    let mut app = common::dailyuse_app();
    status_clock(&mut app);
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(common::GENERAL));
    let now = app.notif_settings.now().unix_millis();
    playing_presence(
        &mut app,
        common::GRACE,
        "grace",
        "online",
        json!({"type": 0, "name": "Example Quest", "started_at": now - 83 * 60_000}),
    );
    playing_presence(
        &mut app,
        common::ADA,
        "ada",
        "idle",
        json!({"type": 0, "name": "Second Example"}),
    );
    app
}

/// The member list with two members playing (#1257): grace's line reads "Playing Example
/// Quest · 1h 23m", ada's "Playing Second Example" (she shares no time).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_list_play_time_matches_golden() {
    let app = member_list_play_time_scene();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_member_list_play_time", &image, DEFAULT_TOLERANCE);
}

/// [`activity_member_list_play_time_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_activity_member_list_play_time_matches_golden() {
    let app = member_list_play_time_scene();
    let local = local_for(&app);
    assert_matches_golden(
        "light_activity_member_list_play_time",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Forked's #general of the `dailyuse` READY at 2026-11-14 18:00 with grace (online) playing
/// `game`, for `played` milliseconds when she shares a start, with the custom status
/// `custom` when given: the member list's game block (#1413).
fn member_block_scene(game: &str, played: Option<i64>, custom: Option<&str>) -> App {
    let mut app = common::dailyuse_app();
    status_clock(&mut app);
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(common::GENERAL));
    let now = app.notif_settings.now().unix_millis();
    let mut activity = json!({"type": 0, "name": game});
    if let Some(played) = played {
        activity["started_at"] = json!(now - played);
    }
    let frame = json!({
        "op": 0,
        "t": "PRESENCE_UPDATE",
        "s": 9,
        "d": {
            "user": {"id": common::GRACE.to_string(), "username": "grace", "discriminator": "0000"},
            "status": "online",
            "afk": false,
            "mobile": false,
            "custom_status": custom.map(|text| json!({
                "text": text,
                "expires_at": null,
                "emoji_id": null,
                "emoji_name": null,
            })),
            "activities": [activity],
            "guild_id": common::GUILD.to_string(),
        },
    });
    app.apply(CoreEvent::Gateway(common::dispatch(&frame.to_string())));
    app
}

/// `user`'s nickname in Forked set to `nick` (a `GUILD_MEMBER_UPDATE` keeping no role).
fn long_nick(app: &mut App, user: u64, nick: &str) {
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch(
            "GUILD_MEMBER_UPDATE",
            json!({
                "guild_id": common::GUILD.to_string(),
                "user": {"id": user.to_string(), "username": "ada", "discriminator": "0000"},
                "nick": nick,
                "roles": [],
                "joined_at": "2026-08-01T10:00:00.000Z",
                "mute": false,
                "deaf": false
            }),
        )
        .expect("GUILD_MEMBER_UPDATE"),
    ));
}

/// 1 h 47 min 31 s, the reference's clock.
const PLAYED_OVER_AN_HOUR: i64 = ((60 + 47) * 60 + 31) * 1_000;

/// The member list's game block under an hour (#1413): grace's row is her name, "Example
/// Quest" on its own line, and the green controller and clock `12:34`.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_under_hour_matches_golden() {
    let app = member_block_scene("Example Quest", Some((12 * 60 + 34) * 1_000), None);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "activity_member_block_under_hour",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The same over an hour: the clock `1:47:31`, as the reference.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_over_hour_matches_golden() {
    let app = member_block_scene("Example Quest", Some(PLAYED_OVER_AN_HOUR), None);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_member_block_over_hour", &image, DEFAULT_TOLERANCE);
}

/// [`activity_member_block_over_hour_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_activity_member_block_over_hour_matches_golden() {
    let app = member_block_scene("Example Quest", Some(PLAYED_OVER_AN_HOUR), None);
    let local = local_for(&app);
    assert_matches_golden(
        "light_activity_member_block_over_hour",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Without a shared start: two lines, her name and "Example Quest", no clock.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_no_start_matches_golden() {
    let app = member_block_scene("Example Quest", None, None);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_member_block_no_start", &image, DEFAULT_TOLERANCE);
}

/// With the custom status "heads down": it keeps its line under her name, the game block
/// follows (four lines).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_with_status_matches_golden() {
    let app = member_block_scene(
        "Example Quest",
        Some(PLAYED_OVER_AN_HOUR),
        Some("heads down"),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "activity_member_block_with_status",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// A long game name and a long member name in the narrow list: grace plays "Example Quest:
/// The Extraordinarily Long Anniversary Edition" (cut with an ellipsis on one line) for
/// `1:47:31`, and ada, the owner, under a long nickname, "Second Example" for `123:04:05`
/// (hours past 99): her name is cut at the list's edge, the crown stays on its line.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_long_names_matches_golden() {
    let mut app = member_block_scene(
        "Example Quest: The Extraordinarily Long Anniversary Edition",
        Some(PLAYED_OVER_AN_HOUR),
        None,
    );
    let now = app.notif_settings.now().unix_millis();
    playing_presence(
        &mut app,
        common::ADA,
        "ada",
        "idle",
        json!({
            "type": 0,
            "name": "Second Example",
            "started_at": now - ((123 * 60 + 4) * 60 + 5) * 1_000,
        }),
    );
    long_nick(
        &mut app,
        common::ADA,
        "Ada, Countess of Lovelace and Analytical Engines",
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "activity_member_block_long_names",
        &image,
        DEFAULT_TOLERANCE,
    );
}

// Game icons client plan Task 6 (spec §7.3; the larger tile of #1523, §7.7): the 40 px game
// tile at the right end of the member list's game block, on a server that advertises game
// icons. The icons are the
// devserver's made-up fixture art (`fixtures/game-icons/`: a blue Q for "Example Quest", a
// red R for "Example Racer"), loaded as the screen asks for them (`common::load_fixture_images`).
// Every other scene runs without the capability, so no existing golden changes.

/// An activity's `icon` of the fixture table (`crates/fluxer-devserver/src/game_icons.rs`).
fn game_icon_json(hash: &str) -> Value {
    json!({"source": "steam", "hash": hash})
}

/// The `icon` of "Example Quest" with a cover picture `cover` (#1523).
fn quest_icon_with_cover(cover: &str) -> Value {
    json!({"source": "steam", "hash": common::QUEST_ICON_HASH, "cover": cover})
}

/// [`member_block_icon_scene`] with grace's icon given `icon` as it is.
fn member_block_icon_value_scene(icon: Value) -> App {
    let mut app = member_block_icon_scene(
        "Example Quest",
        Some(PLAYED_OVER_AN_HOUR),
        None,
        Some(common::QUEST_ICON_HASH),
    );
    let started = app.notif_settings.now().unix_millis() - PLAYED_OVER_AN_HOUR;
    playing_presence(
        &mut app,
        common::GRACE,
        "grace",
        "online",
        json!({
            "type": 0,
            "name": "Example Quest",
            "started_at": started,
            "icon": icon,
        }),
    );
    app
}

/// #1523: grace plays "Example Quest" for 1:47:31 with its cover picture: the 40 px cover (a
/// large Q on blue) at the block's right end, centred on the name and the clock; ada, idle,
/// plays "Example Racer" without a cover (an older server): the red R drawn at 40 px, beside
/// her one line, the row 22 px taller.
fn member_block_cover_scene() -> App {
    let mut app = member_block_icon_value_scene(quest_icon_with_cover(common::QUEST_COVER_HASH));
    ada_plays_racer(&mut app);
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_cover_matches_golden() {
    let app = member_block_cover_scene();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_member_block_cover", &image, DEFAULT_TOLERANCE);
}

/// [`activity_member_block_cover_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_activity_member_block_cover_matches_golden() {
    let app = member_block_cover_scene();
    let local = local_for(&app);
    assert_matches_golden(
        "light_activity_member_block_cover",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// #1523: grace's "Example Quest" names a cover whose file fails (a 500, as the devserver's
/// "Example Glider" cover): the tile falls back to the icon, the blue Q drawn at 40 px.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_cover_failed_matches_golden() {
    let app = member_block_icon_value_scene(quest_icon_with_cover(common::BROKEN_COVER_HASH));
    let local = local_for(&app);
    // The tile draws the icon, not the glyph (#1523 review, item 1).
    let slot = flaxative_ui::screens::main::model_with(&app, &local.member_list)
        .members
        .into_iter()
        .flat_map(|members| members.groups())
        .flat_map(|group| group.members)
        .find(|member| member.user_id == Snowflake(common::GRACE))
        .and_then(|member| member.game)
        .and_then(|game| game.icon)
        .expect("grace's tile");
    let images = &local.media.images;
    assert_eq!(
        slot.shown(|url| images.state(url)),
        slot.icon(),
        "the broken cover falls back to the icon"
    );
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "activity_member_block_cover_failed",
        &image,
        DEFAULT_TOLERANCE,
    );
}

// The member list's Activity section (game icons spec §7.8, Charles 2026-11-29): one card
// per member playing above the groups, at most three until "Show all (N)".

/// The Activity section with one card: grace plays "Example Quest" for 1:47:31 with its
/// cover picture: her 16 px avatar and name, the game in semibold, the green controller and
/// the clock, and the 64 px cover at the card's right end; her row shows the game on one
/// muted line.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_section_one_card_matches_golden() {
    let app = member_block_icon_value_scene(quest_icon_with_cover(common::QUEST_COVER_HASH));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_section_one_card", &image, DEFAULT_TOLERANCE);
}

/// Three players, one picture of each kind: linus (offline in the fixture, online here) plays "Example Farm", added by hand, for
/// 12:34 (the glyph tile), grace "Example Quest" for 1:47:31 (its cover), ada, idle,
/// "Example Racer" without a start (its icon drawn enlarged, the controller alone): the most
/// recent start first, the one without a start last.
fn activity_section_mixed_scene() -> App {
    let mut app = member_block_icon_value_scene(quest_icon_with_cover(common::QUEST_COVER_HASH));
    ada_plays_racer(&mut app);
    let now = app.notif_settings.now().unix_millis();
    playing_presence(
        &mut app,
        common::LINUS,
        "linus",
        "online",
        json!({"type": 0, "name": "Example Farm", "started_at": now - (12 * 60 + 34) * 1_000}),
    );
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_section_mixed_matches_golden() {
    let app = activity_section_mixed_scene();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_section_mixed", &image, DEFAULT_TOLERANCE);
}

/// [`activity_section_mixed_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_activity_section_mixed_matches_golden() {
    let app = activity_section_mixed_scene();
    let local = local_for(&app);
    assert_matches_golden(
        "light_activity_section_mixed",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Four players of four games: [`activity_section_mixed_scene`] and mallory (online here)
/// playing "Example Glider" (its icon) for 5 minutes. (Until #1536 mallory played "Example
/// Quest", grace's game: the two now share one card, which [`activity_section_grouped_scene`]
/// shows.)
fn activity_section_four_scene() -> App {
    let mut app = activity_section_mixed_scene();
    let now = app.notif_settings.now().unix_millis();
    playing_presence(
        &mut app,
        common::MALLORY,
        "mallory",
        "online",
        json!({
            "type": 0,
            "name": "Example Glider",
            "started_at": now - 5 * 60 * 1_000,
            "icon": game_icon_json(common::GLIDER_ICON_HASH),
        }),
    );
    app
}

/// Four players, collapsed: mallory (5 min), linus, grace; ada's card is not drawn, "Show all
/// (4)" under the third; the header says 4.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_section_four_collapsed_matches_golden() {
    let app = activity_section_four_scene();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_section_four_collapsed", &image, DEFAULT_TOLERANCE);
}

/// The same after "Show all (4)": the four cards and "Show less".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_section_four_expanded_matches_golden() {
    let app = activity_section_four_scene();
    let mut local = local_for(&app);
    local.member_list.set_activity_expanded(true);
    // The fourth card's picture, which the expanded section asks for.
    common::load_fixture_images(&app, &mut local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_section_four_expanded", &image, DEFAULT_TOLERANCE);
}

// The Activity section by game (#1536, Charles 2026-12-02): the members playing one game
// share one card, the game's name and picture once and a row per player with their clock.

/// [`activity_section_mixed_scene`] with bob and mallory (online here) playing "Example
/// Quest" for 42:10 and 5:00, as grace for 1:47:31: one card of the three (the game's name,
/// its cover, then grace, bob, mallory with their clocks), then linus's and ada's cards as
/// before.
fn activity_section_grouped_scene() -> App {
    let mut app = activity_section_mixed_scene();
    let now = app.notif_settings.now().unix_millis();
    for (user, name, played) in [
        (common::BOB, "bob", (42 * 60 + 10) * 1_000),
        (common::MALLORY, "mallory", 5 * 60 * 1_000),
    ] {
        playing_presence(
            &mut app,
            user,
            name,
            "online",
            json!({
                "type": 0,
                "name": "Example Quest",
                "started_at": now - played,
                "icon": game_icon_json(common::QUEST_ICON_HASH),
            }),
        );
    }
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_section_grouped_matches_golden() {
    let app = activity_section_grouped_scene();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_section_grouped", &image, DEFAULT_TOLERANCE);
}

/// [`activity_section_grouped_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_activity_section_grouped_matches_golden() {
    let app = activity_section_grouped_scene();
    let local = local_for(&app);
    assert_matches_golden(
        "light_activity_section_grouped",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The member list alone (264 x 720) of a community where nine members play "Example Quest"
/// (its cover; 2:15:00 down to 0:07:00, the longest first), one "Example Racer" (its icon, for
/// 0:33) and one "Example Farm" (added by hand, no start): the game's card lists six players
/// and "+3 more", then the two single cards.
fn activity_section_nine_scene() -> App {
    let mut app = common::app_with_history(Vec::new());
    status_clock(&mut app);
    app.session.game_icons = true;
    let now = app.notif_settings.now().unix_millis();
    let names = [
        "Quinn", "Rosalind", "Sam", "Tamsin", "Ulrich", "Vera", "Wren", "Xavier", "Yusuf",
    ];
    let mut players: Vec<(String, Value)> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let minutes = 135 - 16 * i as i64;
            (
                (*name).to_owned(),
                json!({
                    "type": 0,
                    "name": "Example Quest",
                    "started_at": now - minutes * 60_000,
                    "icon": quest_icon_with_cover(common::QUEST_COVER_HASH),
                }),
            )
        })
        .collect();
    players.push((
        "Zelda".to_owned(),
        json!({
            "type": 0,
            "name": "Example Racer",
            "started_at": now - 33_000,
            "icon": game_icon_json(common::RACER_ICON_HASH),
        }),
    ));
    players.push((
        "Abel".to_owned(),
        json!({"type": 0, "name": "Example Farm"}),
    ));
    let count = players.len();
    let first: u64 = 1_554_250_000_000_000_000;
    let items: Vec<Value> = std::iter::once(json!({"group": {"id": "online", "count": count}}))
        .chain(
            players
                .into_iter()
                .enumerate()
                .map(|(i, (name, activity))| {
                    let id = (first + i as u64).to_string();
                    json!({"member": {
                        "user": {
                            "id": id, "username": name.to_lowercase(), "discriminator": "0000",
                            "global_name": name, "avatar": null, "bot": false, "system": false,
                            "flags": 0,
                        },
                        "nick": null, "avatar": null, "roles": [],
                        "joined_at": "2026-10-02T18:04:11.000Z", "mute": false, "deaf": false,
                        "presence": {
                            "user": {"id": id}, "status": "online", "custom_status": null,
                            "activities": [activity],
                        },
                    }})
                }),
        )
        .collect();
    let frame = json!({
        "op": 0,
        "t": "GUILD_MEMBER_LIST_UPDATE",
        "d": {
            "guild_id": common::GUILD.0.to_string(),
            "id": common::GENERAL.0.to_string(),
            "channel_id": common::GENERAL.0.to_string(),
            "member_count": count,
            "online_count": count,
            "groups": [{"id": "online", "count": count}],
            "ops": [{"op": "SYNC", "range": [0, count], "items": items}],
        },
    });
    app.apply(CoreEvent::Gateway(common::dispatch(&frame.to_string())));
    app
}

/// The member list of `app` alone, as the window draws it, 264 x 720.
fn render_member_list(app: &App, local: &Local) -> image::RgbaImage {
    use flaxative_ui::screens::main::{self, member_list};
    let model = main::model_with(app, &local.member_list);
    let members = model
        .members
        .unwrap_or(main::Members::Community(main::MemberListModel::default()));
    let list = member_list::view(
        app,
        &members,
        &local.media,
        &local.fonts,
        &local.member_list,
        Some(common::GUILD),
        Some(common::GENERAL),
    );
    render(list.map(UiMessage::Main), (264, 720))
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_section_nine_matches_golden() {
    let app = activity_section_nine_scene();
    let local = local_for(&app);
    let image = render_member_list(&app, &local);
    assert_matches_golden("activity_section_nine", &image, DEFAULT_TOLERANCE);
}

/// The same after "+3 more": the nine players and "Show less".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_section_nine_expanded_matches_golden() {
    let app = activity_section_nine_scene();
    let mut local = local_for(&app);
    let model = flaxative_ui::screens::main::model_with(&app, &local.member_list);
    let groups = model
        .members
        .map(|members| members.groups())
        .unwrap_or_default();
    let key = flaxative_ui::screens::main::member_list::activity_groups(&groups)[0]
        .key
        .clone();
    local.member_list.set_game_expanded(key, true);
    // The avatars of the rows "+3 more" shows.
    common::load_fixture_images(&app, &mut local);
    let image = render_member_list(&app, &local);
    assert_matches_golden("activity_section_nine_expanded", &image, DEFAULT_TOLERANCE);
}

/// [`member_block_scene`] on a server with game icons, grace's game carrying the fixture
/// icon `icon` (`None`: a game added by hand, which has none).
fn member_block_icon_scene(
    game: &str,
    played: Option<i64>,
    custom: Option<&str>,
    icon: Option<&str>,
) -> App {
    let mut app = common::dailyuse_app();
    app.session.game_icons = true;
    status_clock(&mut app);
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(common::GENERAL));
    let now = app.notif_settings.now().unix_millis();
    let mut activity = json!({"type": 0, "name": game});
    if let Some(played) = played {
        activity["started_at"] = json!(now - played);
    }
    if let Some(icon) = icon {
        activity["icon"] = game_icon_json(icon);
    }
    let frame = json!({
        "op": 0,
        "t": "PRESENCE_UPDATE",
        "s": 9,
        "d": {
            "user": {"id": common::GRACE.to_string(), "username": "grace", "discriminator": "0000"},
            "status": "online",
            "afk": false,
            "mobile": false,
            "custom_status": custom.map(|text| json!({
                "text": text,
                "expires_at": null,
                "emoji_id": null,
                "emoji_name": null,
            })),
            "activities": [activity],
            "guild_id": common::GUILD.to_string(),
        },
    });
    app.apply(CoreEvent::Gateway(common::dispatch(&frame.to_string())));
    app
}

/// ada, idle, playing "Example Racer" with its icon and no start.
fn ada_plays_racer(app: &mut App) {
    playing_presence(
        app,
        common::ADA,
        "ada",
        "idle",
        json!({
            "type": 0,
            "name": "Example Racer",
            "icon": game_icon_json(common::RACER_ICON_HASH),
        }),
    );
}

/// grace plays "Example Quest" for 1:47:31 with its icon and no cover (an older server): the
/// blue Q drawn at 40 px at the block's right end, centred on the name and the clock; ada,
/// idle, plays "Example Racer" (the red R) without a start.
fn member_block_icon_scene_both() -> App {
    let mut app = member_block_icon_scene(
        "Example Quest",
        Some(PLAYED_OVER_AN_HOUR),
        None,
        Some(common::QUEST_ICON_HASH),
    );
    ada_plays_racer(&mut app);
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_icon_matches_golden() {
    let app = member_block_icon_scene_both();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("activity_member_block_icon", &image, DEFAULT_TOLERANCE);
}

/// [`activity_member_block_icon_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_activity_member_block_icon_matches_golden() {
    let app = member_block_icon_scene_both();
    let local = local_for(&app);
    assert_matches_golden(
        "light_activity_member_block_icon",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// grace plays "Example Farm", a game added by hand, for 12:34: the glyph tile (the
/// controller on `background-tertiary`) in the icon's place, the same size.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_icon_glyph_matches_golden() {
    let app = member_block_icon_scene("Example Farm", Some((12 * 60 + 34) * 1_000), None, None);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "activity_member_block_icon_glyph",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// With the custom status "heads down": the status keeps its line under her name, the game's
/// line with its icon follows, then the clock (four lines, as without icons).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_icon_with_status_matches_golden() {
    let app = member_block_icon_scene(
        "Example Quest",
        Some(PLAYED_OVER_AN_HOUR),
        Some("heads down"),
        Some(common::QUEST_ICON_HASH),
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "activity_member_block_icon_with_status",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The long names of [`activity_member_block_long_names_matches_golden`] with icons: grace's
/// "Example Quest: The Extraordinarily Long Anniversary Edition" is cut 22 px earlier, the
/// tile whole before it; ada, the owner, under her long nickname, plays "Example Racer" for
/// `123:04:05`.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_icon_long_name_matches_golden() {
    let mut app = member_block_icon_scene(
        "Example Quest: The Extraordinarily Long Anniversary Edition",
        Some(PLAYED_OVER_AN_HOUR),
        None,
        Some(common::QUEST_ICON_HASH),
    );
    let now = app.notif_settings.now().unix_millis();
    playing_presence(
        &mut app,
        common::ADA,
        "ada",
        "idle",
        json!({
            "type": 0,
            "name": "Example Racer",
            "started_at": now - ((123 * 60 + 4) * 60 + 5) * 1_000,
            "icon": game_icon_json(common::RACER_ICON_HASH),
        }),
    );
    long_nick(
        &mut app,
        common::ADA,
        "Ada, Countess of Lovelace and Analytical Engines",
    );
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "activity_member_block_icon_long_name",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The scene of [`activity_member_block_under_hour_matches_golden`] with an icon in grace's
/// presence, on a server **without** game icons: the icon is ignored and the screen is
/// today's, pixel for pixel (it compares with the same golden).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_icon_absent_without_capability_matches_golden() {
    let mut app = member_block_icon_scene(
        "Example Quest",
        Some((12 * 60 + 34) * 1_000),
        None,
        Some(common::QUEST_ICON_HASH),
    );
    app.session.game_icons = false;
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "activity_member_block_under_hour",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// grace (online, "Tide") plays "Example Quest" for 1:47:31 and ada (idle, the owner,
/// "Dunes") "Example Racer": each icon sits on the dimmed left part of the banner, under the
/// scrim that now reaches past the tile and the name.
fn member_block_icon_banner_scene() -> App {
    use common::cosmetics::{DUNES, TIDE};
    let mut app = banner_scene(&[(ADA, DUNES), (common::GRACE, TIDE)]);
    app.session.game_icons = true;
    let now = app.notif_settings.now().unix_millis();
    common::cosmetics::presence(
        &mut app,
        common::GRACE,
        "grace",
        "online",
        Some(json!({
            "type": 0,
            "name": "Example Quest",
            "started_at": now - PLAYED_OVER_AN_HOUR,
            "icon": game_icon_json(common::QUEST_ICON_HASH),
        })),
    );
    common::cosmetics::presence(
        &mut app,
        ADA,
        "ada",
        "idle",
        Some(json!({
            "type": 0,
            "name": "Example Racer",
            "icon": game_icon_json(common::RACER_ICON_HASH),
        })),
    );
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_icon_banner_matches_golden() {
    let app = member_block_icon_banner_scene();
    // The renderer first: it loads the bundled fonts, which the scrim's width is measured in
    // when the view is built (`member_list::text_extent`); built before, the measure would
    // depend on whether a test running alongside had loaded them yet.
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let local = local_for(&app);
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden(
        "activity_member_block_icon_banner",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`activity_member_block_icon_banner_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_activity_member_block_icon_banner_matches_golden() {
    let app = member_block_icon_banner_scene();
    let local = local_for(&app);
    assert_matches_golden(
        "light_activity_member_block_icon_banner",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The top of the member list of [`member_block_icon_banner_scene`] (rows on banners, an idle
/// row, a glyph: linus, do not disturb, plays "Example Farm", added by hand) in each theme,
/// Dark, Dark legacy, Coal and Light from left to right, at scale 1 (top) and 1.25 (bottom,
/// the zoom's 125 %: the 16 px tile is 20 px, its 32 px picture drawn down), on a grey sheet.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn activity_member_block_icon_themes_matches_golden() {
    use flaxative_ui::theme::Theme;
    use iced::theme::Base as _;
    let mut app = member_block_icon_banner_scene();
    common::cosmetics::presence(
        &mut app,
        common::LINUS,
        "linus",
        "dnd",
        Some(json!({"type": 0, "name": "Example Farm"})),
    );
    // The member list's column and its first rows, in logical pixels.
    const LIST: (u32, u32, u32, u32) = (1016, 40, 264, 300);
    let scales = [1.0_f32, 1.25];
    let themes = [Theme::DARK, Theme::DARK_LEGACY, Theme::COAL, Theme::LIGHT];
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let px = |value: u32, scale: f32| (value as f32 * scale).round() as u32;
    let mut sheet = image::RgbaImage::from_pixel(
        px(LIST.2, 1.25) * 4,
        px(LIST.3, 1.0) + px(LIST.3, 1.25),
        image::Rgba([0x80, 0x80, 0x80, 0xff]),
    );
    let mut top = 0;
    for scale in scales {
        for (index, theme) in (0u32..).zip(themes) {
            let mut offscreen = flaxative_ui::testing::Offscreen::wgpu().with_theme(theme);
            let local = local_for(&app);
            let frame = offscreen.render_scaled(
                view(&app, &local),
                SIZE,
                scale,
                theme.base().background_color,
            );
            let crop = image::imageops::crop_imm(
                &frame,
                px(LIST.0, scale),
                px(LIST.1, scale),
                px(LIST.2, scale),
                px(LIST.3, scale),
            )
            .to_image();
            image::imageops::replace(
                &mut sheet,
                &crop,
                i64::from(index * px(LIST.2, scale)),
                i64::from(top),
            );
        }
        top += px(LIST.3, scale);
    }
    assert_matches_golden(
        "activity_member_block_icon_themes",
        &sheet,
        DEFAULT_TOLERANCE,
    );
}

// Member cosmetics plan, Task 26: banners behind member-list rows (spec §5.9). The scenes
// are Forked's #general of the `dailyuse` READY on a local instance that advertises member
// cosmetics (`common::cosmetics`), the banners of the scenario catalogue as the devserver
// draws them (`nameplate_frames`), at the 1x size.

/// The banner scenes' store: [`common::cosmetics::cosmetics_app`] with `wearing`, at
/// 2026-11-14 18:00.
fn banner_scene(wearing: &[(u64, (u64, &str))]) -> App {
    let mut app = common::cosmetics::cosmetics_app(wearing);
    status_clock(&mut app);
    app
}

/// ada (idle, the owner: her crown) wears "Dunes" and charlie (online) "Tide": each banner
/// fills its two-line row from the right, faded in from 30 % to 70 % of the row, under the
/// scrim behind the name; avatars, presence dots, names and the crown above it.
fn member_list_banner_scene() -> App {
    use common::cosmetics::{DUNES, TIDE};
    banner_scene(&[(ADA, DUNES), (CHARLIE, TIDE)])
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_banner_matches_golden() {
    let app = member_list_banner_scene();
    // The renderer first: it loads the bundled fonts, in which the scrim's width is measured
    // when the view is built (`member_list::text_extent`), as in the full suite.
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let local = local_for(&app);
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_banner", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_banner_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_banner_matches_golden() {
    let app = member_list_banner_scene();
    let local = local_for(&app);
    assert_matches_golden(
        "light_member_list_banner",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// relay and linus, offline, wear "Dunes" and "Tide": their banners at the offline rows'
/// opacity (0.3), as the rest of the row.
fn member_list_banner_offline_scene() -> App {
    use common::cosmetics::{DUNES, TIDE};
    banner_scene(&[(BOB, DUNES), (common::LINUS, TIDE)])
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_banner_offline_matches_golden() {
    let app = member_list_banner_offline_scene();
    // The renderer first: it loads the bundled fonts, in which the scrim's width is measured
    // when the view is built (`member_list::text_extent`), as in the full suite.
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let local = local_for(&app);
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_banner_offline", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_banner_offline_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_banner_offline_matches_golden() {
    let app = member_list_banner_offline_scene();
    let local = local_for(&app);
    assert_matches_golden(
        "light_member_list_banner_offline",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// grace, online, plays "Example Quest" for 1:47:31 and wears "Tide": the banner fills her
/// three-line row (#1413), the game's name and the green controller and clock on the scrim;
/// ada wears "Dunes" in her two-line row above.
fn member_list_banner_activity_scene() -> App {
    use common::cosmetics::{DUNES, TIDE};
    let mut app = banner_scene(&[(ADA, DUNES), (common::GRACE, TIDE)]);
    let now = app.notif_settings.now().unix_millis();
    common::cosmetics::presence(
        &mut app,
        common::GRACE,
        "grace",
        "online",
        Some(json!({
            "type": 0,
            "name": "Example Quest",
            "started_at": now - PLAYED_OVER_AN_HOUR,
        })),
    );
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_banner_activity_matches_golden() {
    let app = member_list_banner_activity_scene();
    // The renderer first: it loads the bundled fonts, in which the scrim's width is measured
    // when the view is built (`member_list::text_extent`), as in the full suite.
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let local = local_for(&app);
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_banner_activity", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_banner_activity_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_banner_activity_matches_golden() {
    let app = member_list_banner_activity_scene();
    let local = local_for(&app);
    assert_matches_golden(
        "light_member_list_banner_activity",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// ada, the owner, wears "Dunes" under a long nickname: her name is cut at the list's edge
/// with an ellipsis, the scrim reaches as far as it does (the row's whole text width plus
/// 8 px), the crown stays on her line above the banner.
fn member_list_banner_long_name_scene() -> App {
    use common::cosmetics::DUNES;
    let mut app = banner_scene(&[(ADA, DUNES)]);
    common::cosmetics::nickname(
        &mut app,
        ADA,
        "ada",
        "Ada, Countess of Lovelace and Analytical Engines",
        DUNES,
    );
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_banner_long_name_matches_golden() {
    let app = member_list_banner_long_name_scene();
    // The renderer first: it loads the bundled fonts, in which the scrim's width is measured
    // when the view is built (`member_list::text_extent`), as in the full suite.
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let local = local_for(&app);
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_banner_long_name", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_banner_long_name_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_banner_long_name_matches_golden() {
    let app = member_list_banner_long_name_scene();
    let local = local_for(&app);
    assert_matches_golden(
        "light_member_list_banner_long_name",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

// Member cosmetics plan, Task 27: a banner plays while its row is hovered (spec §5.9).

/// The frame of the hover animation the scene shows: the tenth of the devserver's twelve
/// (`nameplate_frames`), its band moved three quarters of the way across, out of the fade and
/// into the part of the row the banner shows whole.
const BANNER_HOVER_FRAME: u32 = 9;

/// ada, the owner, wears the animated "Aurora" and charlie the still "Tide"; the pointer has
/// been on ada's row for nine and a half frames of the animation: her banner shows its tenth
/// frame (the band in the middle of the row), charlie's its still frame.
fn member_list_banner_hover_scene() -> (App, Local) {
    use common::cosmetics::{AURORA, TIDE};
    let app = banner_scene(&[(ADA, AURORA), (CHARLIE, TIDE)]);
    let mut local = local_for(&app);
    local
        .media
        .hover(flaxative_ui::screens::main::media::Hovered::MemberRow(
            Snowflake(ADA),
        ));
    // The pointer has rested on the row: its animation is asked for, and plays from then
    // (UI review finding 4).
    let dwell = flaxative_ui::screens::main::media::BANNER_DWELL;
    local.media.elapsed = dwell;
    common::load_fixture_images(&app, &mut local);
    // Halfway through that frame.
    let delay = fluxer_devserver::images::NAMEPLATE_FRAME_DELAY_MS;
    local.media.elapsed =
        dwell + std::time::Duration::from_millis(u64::from(BANNER_HOVER_FRAME * delay + delay / 2));
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_banner_hover_matches_golden() {
    // The renderer before the view: see `member_list_banner_matches_golden`.
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let (app, local) = member_list_banner_hover_scene();
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_banner_hover", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_banner_hover_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_banner_hover_matches_golden() {
    let (app, local) = member_list_banner_hover_scene();
    assert_matches_golden(
        "light_member_list_banner_hover",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// [`message_reactions_matches_golden`] in the Light theme (#1209): the others' pills tinted
/// with the light brand and bordered (`MessageReactions.module.css:95-99`), the user's own on
/// the brand tint.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_message_reactions_matches_golden() {
    let app = textchat_general(1_554_256_543_111_708_672);
    let local = local_with_emoji(&app);
    assert_matches_golden(
        "light_message_reactions",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// [`forum_list_reactions_matches_golden`] in the Light theme (#1209): the cards' reaction
/// pills (`Forum.module.css:766-770`) and the unread label in `--brand-primary-foreground`
/// (`:645`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_forum_list_reactions_matches_golden() {
    let app = common::forum_app_with_reactions(common::IDEAS);
    let local = with_forum_pictures(&app, local_with_emoji(&app));
    assert_matches_golden(
        "light_forum_list_reactions",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

// The settings search (#1252).

/// The basic scenario with the settings open on `tab` after `actions`, `query` typed into
/// their search.
fn settings_searching(
    tab: SettingsTab,
    query: &str,
    actions: Vec<flaxative_core::settings::SettingsAction>,
) -> (App, Local) {
    use flaxative_ui::screens::settings::search;
    let app = settings_page(tab, actions);
    let mut local = local_for(&app);
    search::update(
        &mut local.settings.search,
        search::Message::Query(query.to_owned()),
        &app,
    );
    (app, local)
}

/// "emoji" typed into the settings search: the navigation lists the tabs with a match, the
/// page is "Search results" with "Found …" and a card per tab, open, its rows listed.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_search_results_matches_golden() {
    let (app, local) = settings_searching(SettingsTab::Appearance, "emoji", Vec::new());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_search_results", &image, DEFAULT_TOLERANCE);
}

/// A query that finds nothing: "No settings found" in the navigation and on the page, with
/// the original's hint.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_search_no_match_matches_golden() {
    let (app, local) = settings_searching(SettingsTab::Appearance, "xylophone", Vec::new());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_search_no_match", &image, DEFAULT_TOLERANCE);
}

/// [`settings_search_results_matches_golden`] with Light chosen, drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_search_results_light_matches_golden() {
    let (app, local) = settings_searching(SettingsTab::Appearance, "emoji", light_settings());
    assert_matches_golden(
        "settings_search_results_light",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The settings open on Appearance, the search's field empty: its placeholder and glass at
/// the top of the navigation, the page as it is.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_search_empty_matches_golden() {
    let (app, local) = settings_searching(SettingsTab::Appearance, "", Vec::new());
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("settings_search_empty", &image, DEFAULT_TOLERANCE);
}

/// The settings' Light theme chosen.
fn light_settings() -> Vec<flaxative_core::settings::SettingsAction> {
    vec![settings_write(fluxer_proto::models::UserSettingsPatch {
        theme: Some(fluxer_proto::Theme::Light),
        ..Default::default()
    })]
}

/// [`settings_search_empty_matches_golden`] with Light chosen, drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_search_empty_light_matches_golden() {
    let (app, local) = settings_searching(SettingsTab::Appearance, "", light_settings());
    assert_matches_golden(
        "settings_search_empty_light",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// [`settings_search_no_match_matches_golden`] with Light chosen, drawn with the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_search_no_match_light_matches_golden() {
    let (app, local) = settings_searching(SettingsTab::Appearance, "xylophone", light_settings());
    assert_matches_golden(
        "settings_search_no_match_light",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

// Multi-instance plan Task 20: the rail grouped by account (spec §6.1, §6.4).

/// The view-local state for the client `client`: the front account's ([`local_for`]), with
/// the pictures of every account's screen loaded.
fn local_for_client(client: &flaxative_core::ClientSnapshot) -> Local {
    let (_, shown) = client.shown();
    let mut local = local_for(shown);
    for (_, app) in &client.accounts {
        common::load_fixture_images(app, &mut local);
    }
    local
}

fn render_client(client: &flaxative_core::ClientSnapshot) -> image::RgbaImage {
    let local = local_for_client(client);
    render(flaxative_ui::view_client(client, &local), SIZE)
}

fn render_client_light(client: &flaxative_core::ClientSnapshot) -> image::RgbaImage {
    let local = local_for_client(client);
    let mut offscreen =
        flaxative_ui::testing::Offscreen::wgpu().with_theme(flaxative_ui::theme::Theme::LIGHT);
    offscreen.render(flaxative_ui::view_client(client, &local), SIZE)
}

/// The basic scenario in front, the devserver's second world (otto on
/// `elsewhere.example`) after it.
fn rail_two_accounts() -> flaxative_core::ClientSnapshot {
    common::client_with(vec![basic_scenario(), common::second_world_app()], 0)
}

fn rail_three_accounts() -> flaxative_core::ClientSnapshot {
    common::client_with(
        vec![
            basic_scenario(),
            common::second_world_app(),
            common::app_with_history_on("https://www.third.example:8443/", history()),
        ],
        0,
    )
}

fn rail_same_instance_usernames() -> flaxative_core::ClientSnapshot {
    common::client_with(vec![basic_scenario(), common::demo2_app()], 0)
}

fn rail_rejected_token() -> flaxative_core::ClientSnapshot {
    common::client_with(
        vec![
            basic_scenario(),
            common::rejected(common::second_world_app()),
        ],
        0,
    )
}

/// The second world in front, the fixtures' user with three unread DMs after it.
fn rail_unread_mention_not_front() -> flaxative_core::ClientSnapshot {
    common::client_with(
        vec![common::second_world_app(), common::app_with_unread_dms()],
        0,
    )
}

/// [`rail_two_accounts`] as the client lists it, the second instance unreachable.
fn rail_unreachable() -> flaxative_core::ClientSnapshot {
    use flaxative_core::machine::{AccountBrief, AccountHealth};
    let mut client = rail_two_accounts();
    let key = |n| flaxative_core::AccountKey::from_stored(n).expect("a key");
    std::sync::Arc::make_mut(&mut client.machine).accounts = vec![
        AccountBrief {
            key: key(1),
            label: "fluxer.example".to_owned(),
            tooltip: None,
            health: AccountHealth::Online,
            collapsed: false,
        },
        AccountBrief {
            key: key(2),
            label: "elsewhere.example".to_owned(),
            tooltip: None,
            health: AccountHealth::Unreachable,
            collapsed: false,
        },
    ];
    client
}

/// The grouped rail: two accounts on two instances, the first in front: each group labelled by its host.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_two_accounts_matches_golden() {
    assert_matches_golden(
        "rail_two_accounts",
        &render_client(&rail_two_accounts()),
        DEFAULT_TOLERANCE,
    );
}

/// [`rail_two_accounts_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_rail_two_accounts_matches_golden() {
    assert_matches_golden(
        "light_rail_two_accounts",
        &render_client_light(&rail_two_accounts()),
        DEFAULT_TOLERANCE,
    );
}

/// The grouped rail: three accounts on three instances, the first in front; the third's host is `www.third.example:8443`, labelled without `www.`.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_three_accounts_matches_golden() {
    assert_matches_golden(
        "rail_three_accounts",
        &render_client(&rail_three_accounts()),
        DEFAULT_TOLERANCE,
    );
}

/// [`rail_three_accounts_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_rail_three_accounts_matches_golden() {
    assert_matches_golden(
        "light_rail_three_accounts",
        &render_client_light(&rail_three_accounts()),
        DEFAULT_TOLERANCE,
    );
}

/// The grouped rail: two accounts on one instance (charlie and dora): the groups labelled by username.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_same_instance_usernames_matches_golden() {
    assert_matches_golden(
        "rail_same_instance_usernames",
        &render_client(&rail_same_instance_usernames()),
        DEFAULT_TOLERANCE,
    );
}

/// [`rail_same_instance_usernames_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_rail_same_instance_usernames_matches_golden() {
    assert_matches_golden(
        "light_rail_same_instance_usernames",
        &render_client_light(&rail_same_instance_usernames()),
        DEFAULT_TOLERANCE,
    );
}

/// The grouped rail: the second account's token refused: its group is only its DM button, with the warning mark.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_rejected_token_matches_golden() {
    assert_matches_golden(
        "rail_rejected_token",
        &render_client(&rail_rejected_token()),
        DEFAULT_TOLERANCE,
    );
}

/// [`rail_rejected_token_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_rail_rejected_token_matches_golden() {
    assert_matches_golden(
        "light_rail_rejected_token",
        &render_client_light(&rail_rejected_token()),
        DEFAULT_TOLERANCE,
    );
}

/// The grouped rail: the second account, not in front, with unread DMs: its DM button carries their mentions.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_unread_mention_not_front_matches_golden() {
    assert_matches_golden(
        "rail_unread_mention_not_front",
        &render_client(&rail_unread_mention_not_front()),
        DEFAULT_TOLERANCE,
    );
}

/// [`rail_unread_mention_not_front_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_rail_unread_mention_not_front_matches_golden() {
    assert_matches_golden(
        "light_rail_unread_mention_not_front",
        &render_client_light(&rail_unread_mention_not_front()),
        DEFAULT_TOLERANCE,
    );
}

/// The grouped rail: the second account's instance unreachable: its DM button has the offline mark.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_unreachable_matches_golden() {
    assert_matches_golden(
        "rail_unreachable",
        &render_client(&rail_unreachable()),
        DEFAULT_TOLERANCE,
    );
}

/// [`rail_unreachable_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_rail_unreachable_matches_golden() {
    assert_matches_golden(
        "light_rail_unreachable",
        &render_client_light(&rail_unreachable()),
        DEFAULT_TOLERANCE,
    );
}

/// #1576: three accounts, the second world in front; the fixtures' user (three unread DMs,
/// two mentions in Forked) after it, its group collapsed, then `www.third.example:8443`, as
/// the client lists them.
fn rail_collapsed_group() -> flaxative_core::ClientSnapshot {
    use flaxative_core::machine::{AccountBrief, AccountHealth};
    let mut client = common::client_with(
        vec![
            common::second_world_app(),
            common::app_with_unread_dms(),
            common::app_with_history_on("https://www.third.example:8443/", history()),
        ],
        0,
    );
    let key = |n| flaxative_core::AccountKey::from_stored(n).expect("a key");
    let brief = |n, label: &str, collapsed| AccountBrief {
        key: key(n),
        label: label.to_owned(),
        tooltip: None,
        health: AccountHealth::Online,
        collapsed,
    };
    std::sync::Arc::make_mut(&mut client.machine).accounts = vec![
        brief(1, "elsewhere.example", false),
        brief(2, "fluxer.example", true),
        brief(3, "third.example:8443", false),
    ];
    client
}

/// The grouped rail (#1576): the second group collapsed to its label (the ▸ chevron) and its DM button, which carries the badge of all it hides (the unread pill, 5 mentions).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_collapsed_group_matches_golden() {
    assert_matches_golden(
        "rail_collapsed_group",
        &render_client(&rail_collapsed_group()),
        DEFAULT_TOLERANCE,
    );
}

/// [`rail_collapsed_group_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_rail_collapsed_group_matches_golden() {
    assert_matches_golden(
        "light_rail_collapsed_group",
        &render_client_light(&rail_collapsed_group()),
        DEFAULT_TOLERANCE,
    );
}

// Multi-instance plan Task 22: Settings → Accounts and the status popout's "Switch accounts"
// (spec §6.3, §6.5). The client is drawn as the window draws it (`view_client`).

/// `apps` as a client (keys 1 to n, the first in front) whose settings are open on the
/// Accounts tab, listed as the client lists them: each with its record and its brief, as
/// `flaxative-core`'s `Client` keeps them (the label as the rail names it), `rejected` naming
/// the user a refused account was signed in as.
fn accounts_scene(
    apps: Vec<App>,
    rejected: Option<(u32, Snowflake, &str)>,
) -> (flaxative_core::ClientSnapshot, Local) {
    use flaxative_core::AccountRecord;
    use flaxative_core::machine::AccountBrief;
    use flaxative_core::selectors::accounts::group_label;

    let mut apps = apps;
    // Connected: an account the instance answers is online (a refused one stays so).
    for app in &mut apps {
        if app.session.user().is_some() {
            app.apply(CoreEvent::GatewayState(
                flaxative_core::GatewayState::Ready {
                    session_id: "fixture-session".to_owned(),
                },
            ));
        }
    }
    user(
        &mut apps[0],
        UserAction::OpenSettings(Some(SettingsTab::Accounts)),
    );
    let snapshot = common::client_with(apps, 0);
    let records: Vec<AccountRecord> = snapshot
        .accounts
        .iter()
        .map(|(key, app)| {
            let user = app.session.user();
            let refused = rejected.filter(|(n, _, _)| account_key(*n) == *key);
            AccountRecord {
                key: *key,
                instance: app.session.instance.clone(),
                user_id: refused
                    .map(|(_, id, _)| id)
                    .or_else(|| user.map(|user| user.id)),
                username: refused
                    .map(|(_, _, name)| name.to_owned())
                    .or_else(|| user.map(|user| user.username.clone())),
                avatar: user.and_then(|user| user.avatar.clone()),
                collapsed: false,
            }
        })
        .collect();
    let mut snapshot = snapshot.with_records(records.clone());
    let briefs: Vec<AccountBrief> = snapshot
        .accounts
        .iter()
        .map(|(key, app)| {
            let (label, tooltip) = group_label(&records, *key);
            AccountBrief {
                key: *key,
                label,
                tooltip,
                health: flaxative_core::client::health(app),
                collapsed: false,
            }
        })
        .collect();
    let machine = std::sync::Arc::make_mut(&mut snapshot.machine);
    if briefs.len() > 1 {
        machine.accounts = briefs;
    }
    machine.front = snapshot.front;
    let local = local_for_client(&snapshot);
    (snapshot, local)
}

/// One account (the basic scenario's): its row, in front, and "Add an account".
fn settings_accounts_one() -> (flaxative_core::ClientSnapshot, Local) {
    accounts_scene(vec![basic_scenario()], None)
}

/// Three accounts: the basic scenario's in front, otto on `elsewhere.example`, dora on the
/// basic scenario's instance.
fn settings_accounts_three() -> (flaxative_core::ClientSnapshot, Local) {
    accounts_scene(
        vec![
            basic_scenario(),
            common::second_world_app(),
            common::demo2_app(),
        ],
        None,
    )
}

/// Two accounts, otto's token refused by `elsewhere.example`.
fn settings_accounts_rejected() -> (flaxative_core::ClientSnapshot, Local) {
    accounts_scene(
        vec![
            basic_scenario(),
            common::rejected(common::second_world_app()),
        ],
        Some((2, Snowflake(1_554_290_000_000_000_001), "otto")),
    )
}

/// Settings → Accounts with one account (multi-instance plan Task 22, spec §6.5): "Accounts"
/// selected under "Account" in the navigation; the account's row (avatar, username in the
/// success colour, its host, "Active account"; "Move up" and "Move down" disabled, "Log out"
/// and "Remove account"), then "Add an account".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_accounts_one_matches_golden() {
    let (snapshot, local) = settings_accounts_one();
    let image = render(flaxative_ui::view_client(&snapshot, &local), SIZE);
    assert_matches_golden("settings_accounts_one", &image, DEFAULT_TOLERANCE);
}

/// [`settings_accounts_one_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_accounts_one_matches_golden() {
    let (snapshot, local) = settings_accounts_one();
    assert_matches_golden(
        "light_settings_accounts_one",
        &render_scene_light(&snapshot, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Settings → Accounts with three accounts, the first in front: the sidebar's header names it
/// over the search field; a row each in rail order, "Switch to" on the two others, "Move up"
/// and "Move down" where there is room.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_accounts_three_matches_golden() {
    let (snapshot, local) = settings_accounts_three();
    let image = render(flaxative_ui::view_client(&snapshot, &local), SIZE);
    assert_matches_golden("settings_accounts_three", &image, DEFAULT_TOLERANCE);
}

/// [`settings_accounts_three_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_accounts_three_matches_golden() {
    let (snapshot, local) = settings_accounts_three();
    assert_matches_golden(
        "light_settings_accounts_three",
        &render_scene_light(&snapshot, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Settings → Accounts with the second account's token refused: its row names who it was
/// signed in as, with "Expired" in the danger colour (spec §6.4), and has no "Log out" (it is
/// signed out already), only "Remove account".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_accounts_rejected_matches_golden() {
    let (snapshot, local) = settings_accounts_rejected();
    let image = render(flaxative_ui::view_client(&snapshot, &local), SIZE);
    assert_matches_golden("settings_accounts_rejected", &image, DEFAULT_TOLERANCE);
}

/// [`settings_accounts_rejected_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_accounts_rejected_matches_golden() {
    let (snapshot, local) = settings_accounts_rejected();
    assert_matches_golden(
        "light_settings_accounts_rejected",
        &render_scene_light(&snapshot, &local),
        DEFAULT_TOLERANCE,
    );
}

/// [`settings_accounts_three`] with "Remove account" pressed on otto's row: the confirm.
fn settings_accounts_remove_confirm() -> (flaxative_core::ClientSnapshot, Local) {
    let (snapshot, mut local) = settings_accounts_three();
    local.settings.removing_account = Some(account_key(2));
    (snapshot, local)
}

/// Settings → Accounts' confirm of "Remove account" (Charles, 2026-11-25: "Log out" keeps an
/// account, "Remove account" deletes its local data): the original's confirm for removing a
/// saved account (`AccountSelector.tsx`), "Remove otto", what is deleted, "Cancel" and
/// "Remove" in the danger colour, over the three accounts' tab.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_accounts_remove_confirm_matches_golden() {
    let (snapshot, local) = settings_accounts_remove_confirm();
    let image = render(flaxative_ui::view_client(&snapshot, &local), SIZE);
    assert_matches_golden(
        "settings_accounts_remove_confirm",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`settings_accounts_remove_confirm_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_accounts_remove_confirm_matches_golden() {
    let (snapshot, local) = settings_accounts_remove_confirm();
    assert_matches_golden(
        "light_settings_accounts_remove_confirm",
        &render_scene_light(&snapshot, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Where "Switch accounts" is in the status popout of [`status_popout_switch_accounts`].
const SWITCH_ACCOUNTS_ROW: iced::Point = iced::Point::new(160.0, 539.0);

/// The `dailyuse` READY with the status popout open above the user area, its status menu
/// folded.
fn status_popout_switch_accounts() -> (App, Local) {
    use flaxative_ui::screens::main::{self, status_popout};
    let mut app = common::dailyuse_app();
    status_clock(&mut app);
    let mut local = local_for(&app);
    for action in main::update(
        &mut local,
        main::Message::StatusPopout(status_popout::Message::Open(USER_INFO)),
        &app,
    ) {
        user(&mut app, action);
    }
    (app, local)
}

/// The status popout's "Switch accounts" (multi-instance plan Task 22; `UserAreaPopout.tsx`):
/// after the status button, with the users icon and the caret, hovered.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn status_popout_switch_accounts_matches_golden() {
    let (app, local) = status_popout_switch_accounts();
    let image =
        flaxative_ui::testing::render_with_cursor(view(&app, &local), SIZE, SWITCH_ACCOUNTS_ROW);
    assert_matches_golden("status_popout_switch_accounts", &image, DEFAULT_TOLERANCE);
}

/// [`status_popout_switch_accounts_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_status_popout_switch_accounts_matches_golden() {
    let (app, local) = status_popout_switch_accounts();
    let image = render_light_hovering(&app, &local, SWITCH_ACCOUNTS_ROW.x, SWITCH_ACCOUNTS_ROW.y);
    assert_matches_golden(
        "light_status_popout_switch_accounts",
        &image,
        DEFAULT_TOLERANCE,
    );
}

// Multi-instance plan Task 30: labels across accounts (spec §8, §6.2).

/// Charlie's call in #Hangout on the basic scenario's account, otto's second world
/// (`elsewhere.example`) in front, the client recording the first account as the call's
/// owner.
fn call_panel_other_owner() -> flaxative_core::ClientSnapshot {
    let (in_call, _) = voice_panel_connected_scene();
    let mut client = common::client_with(vec![in_call, common::second_world_app()], 1);
    std::sync::Arc::make_mut(&mut client.machine).voice.owner =
        Some(flaxative_core::AccountKey::FIRST);
    client
}

/// Ada calls charlie on the basic scenario's account while otto's second world is in front.
fn incoming_call_other_account() -> flaxative_core::ClientSnapshot {
    let mut rung = basic_scenario();
    call_create(&mut rung, &[ADA], &[CHARLIE]);
    common::client_with(vec![rung, common::second_world_app()], 1)
}

/// The quick switcher of `switcher_open` with the client listing otto's second world
/// (`elsewhere.example`) after charlie's account, in front.
fn switcher_switch_to_rows() -> flaxative_core::ClientSnapshot {
    use flaxative_core::machine::{AccountBrief, AccountHealth};
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    user(&mut app, UserAction::SelectChannel(common::GROUP_DM));
    let key = |n| flaxative_core::AccountKey::from_stored(n).expect("a key");
    let machine = std::sync::Arc::make_mut(&mut app.machine);
    machine.front = Some(key(1));
    machine.accounts = vec![
        AccountBrief {
            key: key(1),
            label: "fluxer.example".to_owned(),
            tooltip: None,
            health: AccountHealth::Online,
            collapsed: false,
        },
        AccountBrief {
            key: key(2),
            label: "elsewhere.example".to_owned(),
            tooltip: None,
            health: AccountHealth::Online,
            collapsed: false,
        },
    ];
    user(
        &mut app,
        UserAction::Switcher(flaxative_core::SwitcherAction::Open),
    );
    common::client_with(vec![app, common::second_world_app()], 0)
}

/// The call panel of a call on another account: in otto's sidebar, "In voice chat" and "Hangout / Forked" with the owner's group label `fluxer.example` under it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn call_panel_other_owner_matches_golden() {
    assert_matches_golden(
        "call_panel_other_owner",
        &render_client(&call_panel_other_owner()),
        DEFAULT_TOLERANCE,
    );
}

/// [`call_panel_other_owner_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_call_panel_other_owner_matches_golden() {
    assert_matches_golden(
        "light_call_panel_other_owner",
        &render_client_light(&call_panel_other_owner()),
        DEFAULT_TOLERANCE,
    );
}

/// A call ringing on the account behind: "Incoming call · fluxer.example" over otto's screen.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn incoming_call_other_account_matches_golden() {
    assert_matches_golden(
        "incoming_call_other_account",
        &render_client(&incoming_call_other_account()),
        DEFAULT_TOLERANCE,
    );
}

/// [`incoming_call_other_account_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_incoming_call_other_account_matches_golden() {
    assert_matches_golden(
        "light_incoming_call_other_account",
        &render_client_light(&incoming_call_other_account()),
        DEFAULT_TOLERANCE,
    );
}

/// The quick switcher with two accounts: "Switch to elsewhere.example" after the channels.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn switcher_switch_to_rows_matches_golden() {
    assert_matches_golden(
        "switcher_switch_to_rows",
        &render_client(&switcher_switch_to_rows()),
        DEFAULT_TOLERANCE,
    );
}

/// [`switcher_switch_to_rows_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_switcher_switch_to_rows_matches_golden() {
    assert_matches_golden(
        "light_switcher_switch_to_rows",
        &render_client_light(&switcher_switch_to_rows()),
        DEFAULT_TOLERANCE,
    );
}

// --- Member cosmetics Task 29: member names in their name fonts ---------------------------

/// Forked's #general on a server with member cosmetics: charlie wears "Cosmetics Serif", ada
/// the font `ada_font` (a payload family, the fixture file served for it and the family the
/// font rules read in that file), nicknamed `ada_nick` when given; the fonts arrive (charlie's
/// first) and are loaded as a running client loads them.
fn name_font_scene(ada_font: (&str, &'static [u8], &str), ada_nick: Option<&str>) -> (App, Local) {
    use common::name_fonts::{
        COSMETICS_SANS, COSMETICS_SERIF, SERIF, cosmetics_app, load_font, member_list_with,
        name_font_json,
    };
    let (payload, file, face) = ada_font;
    let mut app = cosmetics_app(Vec::new());
    let nicks: Vec<(u64, &str)> = ada_nick.map(|nick| (ADA, nick)).into_iter().collect();
    member_list_with(
        &mut app,
        &[
            (
                CHARLIE,
                name_font_json(COSMETICS_SERIF + 100, "Cosmetics Serif"),
            ),
            (ADA, name_font_json(COSMETICS_SANS, payload)),
        ],
        &nicks,
    );
    let mut local = local_for(&app);
    assert!(load_font(
        &app,
        &mut local,
        CHARLIE,
        SERIF,
        "Cosmetics Serif"
    ));
    let used = load_font(&app, &mut local, ADA, file, face);
    assert_eq!(
        used,
        payload == face,
        "ada's font is used only when its face is the payload's"
    );
    (app, local)
}

/// Both fixture fonts: ada's name in "Cosmetics Sans" (TrueType), charlie's in "Cosmetics
/// Serif" (CFF); relay wears none and keeps `FONT_SANS_MEDIUM` (member cosmetics Task 29).
fn member_list_name_font() -> (App, Local) {
    use common::name_fonts::SANS;
    name_font_scene(("Cosmetics Sans", SANS, "Cosmetics Sans"), None)
}

/// Ada, nicknamed "Zoé", in "Cosmetics Sans", which has no `é`: that glyph falls back to the
/// bundled Fluxer Sans.
fn member_list_name_font_fallback() -> (App, Local) {
    use common::name_fonts::SANS;
    name_font_scene(("Cosmetics Sans", SANS, "Cosmetics Sans"), Some("Zoé"))
}

/// Ada's font is refused: the payload says "Cosmetics Sans" but the file's face is "Cosmetics
/// Serif" (the family must match), so her name keeps `FONT_SANS_MEDIUM` beside charlie's
/// loaded "Cosmetics Serif".
fn member_list_name_font_refused() -> (App, Local) {
    use common::name_fonts::SERIF;
    name_font_scene(("Cosmetics Sans", SERIF, "Cosmetics Serif"), None)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_name_font_matches_golden() {
    let (app, local) = member_list_name_font();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_name_font", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_name_font_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_name_font_matches_golden() {
    let (app, local) = member_list_name_font();
    assert_matches_golden(
        "light_member_list_name_font",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_name_font_fallback_matches_golden() {
    let (app, local) = member_list_name_font_fallback();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_name_font_fallback", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_name_font_fallback_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_name_font_fallback_matches_golden() {
    let (app, local) = member_list_name_font_fallback();
    assert_matches_golden(
        "light_member_list_name_font_fallback",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_name_font_refused_matches_golden() {
    let (app, local) = member_list_name_font_refused();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_name_font_refused", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_name_font_refused_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_name_font_refused_matches_golden() {
    let (app, local) = member_list_name_font_refused();
    assert_matches_golden(
        "light_member_list_name_font_refused",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

// Member cosmetics plan Task 32: moderation, block and reset (spec §5.8, §6.3).

/// "Harbour lights", a banner of another community.
const COSMETICS_HARBOUR: &str = "1560000000000000301";
/// "Aurora", a banner of the instance's catalogue (`fixtures/cosmetics/catalogue.json`).
const COSMETICS_AURORA: &str = "1560000000000000101";

/// The devserver `serveradmin` READY on a server with member cosmetics (`member_cosmetics`
/// in `gateway_features`), mallory wearing "Harbour lights" and the font "Cosmetics Sans".
fn cosmetics_serveradmin_ready() -> String {
    let mut frame: Value = serde_json::from_str(SERVERADMIN_READY).expect("READY");
    let d = &mut frame["d"];
    d["gateway_features"] = json!(["presence_activities", "member_cosmetics"]);
    let mallory = d["guilds"][0]["members"]
        .as_array_mut()
        .expect("members")
        .iter_mut()
        .find(|member| member["user"]["id"] == "1554240000000000006")
        .expect("mallory");
    mallory["cosmetics"] = json!({
        "nameplate": {"id": COSMETICS_HARBOUR, "asset": "c0ffee12"},
        "name_font": {
            "id": "1560000000000000201", "asset": "9a8b7c6d", "format": "ttf",
            "family": "Cosmetics Sans",
        },
    });
    frame.to_string()
}

/// Community settings → Moderation as the owner of "Forked" on a server with member
/// cosmetics, "Forked" blocking two banners: the instance's "Aurora", which the catalogue
/// (asked for when Moderation opens) names and pictures, and "Harbour lights" of a community
/// the owner is not in, which no list the store holds names ("Unknown banner", no picture).
fn moderation_blocked_banners() -> App {
    use flaxative_core::admin::guild::GuildTab;
    use flaxative_core::admin::{AdminAction, SettingsTabRef};
    let mut app = serveradmin_guild_settings(&cosmetics_serveradmin_ready(), false);
    assert!(app.cosmetics_supported());
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Moderation,
        ))),
    );
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        // The settings' fetch; no save was answered before it.
        id: flaxative_core::EffectId(u64::MAX),
        guild_id: common::GUILD,
        nameplate_ids: vec![
            Snowflake(COSMETICS_AURORA.parse().expect("id")),
            Snowflake(COSMETICS_HARBOUR.parse().expect("id")),
        ],
    }));
    // What opening Moderation asks for (`moderation::sync`): the catalogue.
    user(&mut app, UserAction::OpenCosmeticsPicker(common::GUILD));
    let catalogue: fluxer_proto::models::CosmeticsCatalogue =
        serde_json::from_str(include_str!("../../../fixtures/cosmetics/catalogue.json"))
            .expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    app
}

/// `app`'s screen scrolled to the end of the page, in the Light theme when `light`.
fn render_scrolled_to_end(app: &App, light: bool) -> image::RgbaImage {
    use iced::{Event, Point, mouse};
    let local = local_for(app);
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    if light {
        offscreen = offscreen.with_theme(flaxative_ui::theme::Theme::LIGHT);
    }
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -3000.0 },
    });
    offscreen.event(view(app, &local), SIZE, Point::new(800.0, 400.0), &wheel);
    offscreen.render_at(view(app, &local), SIZE, mouse::Cursor::Unavailable)
}

/// Community settings → Moderation with member cosmetics, scrolled to its end: after the 2FA
/// requirement, "Banners from other communities" with its description and the two banners
/// "Forked" blocks, each "Unknown banner" with its id muted (another community's names and
/// pictures are not known), each with "Remove".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_moderation_blocked_banners_matches_golden() {
    let image = render_scrolled_to_end(&moderation_blocked_banners(), false);
    assert_matches_golden(
        "guild_settings_moderation_blocked_banners",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`guild_settings_moderation_blocked_banners_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_guild_settings_moderation_blocked_banners_matches_golden() {
    let image = render_scrolled_to_end(&moderation_blocked_banners(), true);
    assert_matches_golden(
        "light_guild_settings_moderation_blocked_banners",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The `serveradmin` scenario on a server with member cosmetics, mallory's member menu open
/// as the owner sees it.
fn member_menu_cosmetics() -> (App, Local) {
    use flaxative_ui::screens::main::menus;
    let ready = cosmetics_serveradmin_ready();
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(&ready)));
    assert!(app.cosmetics_supported());
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = local_for(&app);
    menus::update(
        &mut local.account.menus,
        menus::Message::Open {
            target: serveradmin_mallory(),
            position: iced::Point::new(900.0, 90.0),
        },
        &app,
        false,
    );
    (app, local)
}

/// mallory's member menu as the owner sees it on a server with member cosmetics, mallory
/// wearing a banner of another community and a font: `member_menu_moderation.png` with a
/// group after the moderation rows, "Block this banner here" (the prohibit icon) and "Reset
/// banner and font" (the counter-clockwise arrow).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_menu_cosmetics_matches_golden() {
    let (app, local) = member_menu_cosmetics();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("member_menu_cosmetics", &image, DEFAULT_TOLERANCE);
}

/// [`member_menu_cosmetics_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_menu_cosmetics_matches_golden() {
    let (app, local) = member_menu_cosmetics();
    let image = render_light(&app, &local);
    assert_matches_golden("light_member_menu_cosmetics", &image, DEFAULT_TOLERANCE);
}

// Member cosmetics plan Task 31: community settings' Banners tab. The scenes are Forked of
// the `dailyuse` READY on a local instance that advertises member cosmetics
// (`common::cosmetics`), the user's Moderators role with `MANAGE_GUILD`, `CREATE_EXPRESSIONS`
// and `MANAGE_EXPRESSIONS`; the banners' pictures as the devserver draws them
// (`nameplate_frames`, loaded by `common::load_fixture_images`).

/// Forked's three banners: "Harbour lights" (by ada, worn by 3), "Fireflies" (animated, by
/// charlie, worn by none) and "Lanterns" (by ada, worn by 1).
fn forked_banners() -> Vec<fluxer_proto::models::Nameplate> {
    let by = |id: u64, username: &str, global: Option<&str>| {
        json!({
            "id": id.to_string(), "username": username, "discriminator": "0000",
            "global_name": global, "avatar": null, "avatar_color": null, "flags": 0,
        })
    };
    let plate = |id: &str, name: &str, asset: &str, animated: bool, user: Value, worn: u32| {
        json!({
            "id": id, "guild_id": common::GUILD.0.to_string(), "name": name, "asset": asset,
            "animated": animated, "user": user, "worn_by": worn,
        })
    };
    let ada = by(ADA, "ada", Some("Ada L."));
    let charlie = by(CHARLIE, "charlie", Some("Charlie"));
    serde_json::from_value(json!([
        plate(
            "1560000000000000301",
            "Harbour lights",
            "c0ffee12",
            false,
            ada.clone(),
            3
        ),
        plate(
            "1560000000000000302",
            "Fireflies",
            "a_deadbeef",
            true,
            charlie,
            0
        ),
        plate("1560000000000000303", "Lanterns", "1a2b3c4d", false, ada, 1),
    ]))
    .expect("nameplates")
}

/// Community settings → Banners of Forked, its three banners listed.
fn guild_settings_banners_app() -> App {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::guild::GuildTab;
    use fluxer_proto::Permissions;
    let mut frame = common::cosmetics::ready(true, &[]);
    let guild = frame["d"]["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == json!(common::GUILD.0.to_string()))
        .expect("Forked");
    for role in guild["roles"].as_array_mut().expect("roles") {
        if role["id"] == json!("1554245932155928576") {
            let base: u64 = role["permissions"]
                .as_str()
                .and_then(|bits| bits.parse().ok())
                .expect("permissions");
            let extra = Permissions::MANAGE_GUILD
                | Permissions::CREATE_EXPRESSIONS
                | Permissions::MANAGE_EXPRESSIONS;
            role["permissions"] = json!((base | extra.bits()).to_string());
        }
    }
    let mut app = common::cosmetics::app_from_ready(true, &frame);
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: common::GUILD,
            tab: Some(GuildTab::Banners),
        }),
    );
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: common::GUILD,
        nameplates: forked_banners(),
    }));
    app
}

/// Community settings → Banners: the description with "3 / 20" beside it, "Upload banner",
/// and the grid of the three banners' still pictures (320 × 64), each with its name, who
/// uploaded it and how many wear it ("Fireflies" marked "Animated"), "Rename" and "Delete"
/// under each (the user has `MANAGE_EXPRESSIONS`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_banners_matches_golden() {
    let app = guild_settings_banners_app();
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_banners", &image, DEFAULT_TOLERANCE);
}

/// [`guild_settings_banners_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_guild_settings_banners_matches_golden() {
    let app = guild_settings_banners_app();
    let local = local_for(&app);
    assert_matches_golden(
        "light_guild_settings_banners",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// A picked 900 × 600 picture: a sky from deep blue at the top to orange at the bottom, with
/// a pale moon in its middle and dark hills along its bottom, as a PNG.
fn banner_upload_png() -> Vec<u8> {
    let (width, height) = (900u32, 600u32);
    let picture = image::RgbaImage::from_fn(width, height, |x, y| {
        let t = y as f32 / (height - 1) as f32;
        let sky = [
            (20.0 + 215.0 * t) as u8,
            (30.0 + 110.0 * t) as u8,
            (110.0 - 70.0 * t) as u8,
            255,
        ];
        let (dx, dy) = (x as f32 - 450.0, y as f32 - 300.0);
        let hill = 520.0 + 40.0 * ((x as f32) / 90.0).sin();
        if dx * dx + dy * dy < 45.0 * 45.0 {
            image::Rgba([245, 240, 220, 255])
        } else if (y as f32) > hill {
            image::Rgba([25, 30, 40, 255])
        } else {
            image::Rgba(sky)
        }
    });
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(picture)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("a PNG");
    png
}

/// [`guild_settings_banners_app`] with a picture picked for upload and read: the form with
/// the picture cut to 5:1 from the middle.
fn guild_settings_banner_upload_crop() -> (App, Local) {
    use flaxative_core::chat::port::{FileRef, FileSource};
    use flaxative_ui::screens::entity_settings::guild::banners::{self, Message};
    let app = guild_settings_banners_app();
    let mut local = local_for(&app);
    let state = &mut local.account.guild_settings.banners;
    let file = FileRef {
        id: 1,
        source: FileSource::Path("/home/demo/Pictures/moonrise.png".into()),
        name: "moonrise.png".to_owned(),
        size: 120_000,
        content_type: "image/png".to_owned(),
    };
    banners::update(state, Message::Upload, &app);
    banners::update(state, Message::Picked(Some(file.clone())), &app);
    let _ = state.take_read_request().expect("the pick is read");
    banners::update(
        state,
        Message::Read {
            file,
            preview: banners::decode_preview(&banner_upload_png()),
        },
        &app,
    );
    (app, local)
}

/// The Banners tab with "moonrise.png" picked: the upload form in place of "Upload banner",
/// the picture's middle band (the moon in the evening sky) cut to 5:1 at 320 × 64 with
/// "Cut to 5:1 from the middle, as members will see it.", "Banner name" holding "moonrise",
/// "Cancel" and "Upload"; the grid under it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_banner_upload_crop_matches_golden() {
    let (app, local) = guild_settings_banner_upload_crop();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "guild_settings_banner_upload_crop",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`guild_settings_banner_upload_crop_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_guild_settings_banner_upload_crop_matches_golden() {
    let (app, local) = guild_settings_banner_upload_crop();
    assert_matches_golden(
        "light_guild_settings_banner_upload_crop",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

// --- Member cosmetics Task 30: the picker, "Edit community profile", the Profile card -----

/// The scenario catalogue (Aurora, Dunes, Tide; Cosmetics Sans and Serif) and Forked's own
/// banners (Harbour lights, Fireflies) as the server answers them after the picker opened,
/// on [`common::cosmetics::cosmetics_app`] with charlie wearing "Tide" in Forked, at
/// 2026-11-14 18:00.
fn picker_scene() -> App {
    use common::cosmetics::TIDE;
    let mut app = common::cosmetics::cosmetics_app(&[(CHARLIE, TIDE)]);
    status_clock(&mut app);
    app.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(
        common::GUILD,
    )));
    let catalogue: fluxer_proto::models::CosmeticsCatalogue = serde_json::from_str(include_str!(
        "../../../fixtures/cosmetics/scenario/catalogue.json"
    ))
    .expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    let mut nameplates: Vec<fluxer_proto::models::Nameplate> = serde_json::from_str(include_str!(
        "../../../fixtures/cosmetics/guild_nameplates.json"
    ))
    .expect("guild nameplates");
    for plate in &mut nameplates {
        plate.guild_id = Some(common::GUILD);
    }
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: common::GUILD,
        nameplates,
    }));
    app
}

/// [`picker_scene`]'s view state with "Edit community profile" open for Forked, after
/// `picks`, its pictures loaded as the devserver draws them.
fn picker_sheet(
    app: &App,
    picks: &[flaxative_ui::screens::main::cosmetics_picker::Message],
) -> Local {
    use flaxative_ui::screens::main::modals::community_profile;
    let mut local = local_for(app);
    community_profile::open_on(
        &mut local.account.community_profile,
        &[UserAction::OpenCosmeticsPicker(common::GUILD)],
    );
    for pick in picks {
        community_profile::update(
            &mut local.account.community_profile,
            community_profile::Message::Picker(pick.clone()),
            app,
        );
    }
    common::load_fixture_images(app, &mut local);
    local
}

/// The catalogue font `id` as the picker lists it.
fn picker_row_font(app: &App, id: u64) -> flaxative_core::selectors::cosmetics::RowFont {
    flaxative_core::selectors::cosmetics::picker_fonts(app)
        .into_iter()
        .find(|option| option.id == Some(Snowflake(id)))
        .and_then(|option| option.font)
        .expect("a catalogue font")
}

/// The picker's fonts as a running client has them: "Cosmetics Sans" loaded, "Cosmetics
/// Serif" refused (its file's face is another family: the family must match), and the names
/// drawn in "Cosmetics Sans" checked in it.
fn load_picker_fonts(app: &App, local: &mut Local) {
    use common::name_fonts::{COSMETICS_SANS, COSMETICS_SERIF, SANS, SERIF, metrics};
    let load = |local: &mut Local, id: u64, file: &'static [u8], face: &str, tag: u8| {
        let mut hash = [tag; 32];
        hash[31] = u8::try_from(file.len() % 251).unwrap_or(0);
        flaxative_ui::testing::load_name_font(
            &mut local.fonts,
            &picker_row_font(app, id),
            flaxative_ui::images::FontBytes {
                bytes: std::sync::Arc::from(file),
                hash,
                metrics: metrics(face),
            },
        )
    };
    assert!(load(local, COSMETICS_SANS, SANS, "Cosmetics Sans", 0x5a));
    assert!(!load(local, COSMETICS_SERIF, SERIF, "Another Family", 0x5b));
    // The names drawn in the loaded font pass their checks, as with the real loader.
    flaxative_ui::testing::pass_wanted_names(app, local);
}

/// `view` of `app` and `local` with the wheel turned down over the middle of the window
/// first, in the Light theme when `light`.
fn render_wheeled(app: &App, local: &Local, light: bool) -> image::RgbaImage {
    use iced::{Event, Point, mouse};
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    if light {
        offscreen = offscreen.with_theme(flaxative_ui::theme::Theme::LIGHT);
    }
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -3000.0 },
    });
    offscreen.event(view(app, local), SIZE, Point::new(640.0, 360.0), &wheel);
    offscreen.render_at(view(app, local), SIZE, mouse::Cursor::Unavailable)
}

/// "Edit community profile" opened from Forked's menu on a server with member cosmetics:
/// the community's name, the two live sample rows (charlie's avatar and name with the
/// "Tide" he wears, in Dark and in Light), "Name banner" with "None", "Instance" (Aurora,
/// Dunes, Tide: Tide bordered) and Forked's banners, "Name font" with "Default" bordered,
/// and "Remove", "Use in all communities", "Save".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn community_profile_sheet_matches_golden() {
    let app = picker_scene();
    let local = picker_sheet(&app, &[]);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("community_profile_sheet", &image, DEFAULT_TOLERANCE);
}

/// [`community_profile_sheet_matches_golden`] in the Light theme: the first sample row in
/// Light, the second in Dark.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_community_profile_sheet_matches_golden() {
    let app = picker_scene();
    let local = picker_sheet(&app, &[]);
    assert_matches_golden(
        "light_community_profile_sheet",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// "Edit community profile" on a server with member cosmetics (Community profiles 12,
/// #1092; spec §5.9): under the community's name, the row "Nickname, avatar, banner, bio,
/// pronouns and accent color" with its "Edit in Profile settings" button under the pointer,
/// above the sample rows and "Name banner".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn community_profile_sheet_link_matches_golden() {
    use flaxative_ui::screens::main::modals::community_profile::EDIT_IN_PROFILE_SETTINGS;
    let app = picker_scene();
    let local = picker_sheet(&app, &[]);
    let at = {
        let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 720.0));
        let mut frame = harness.frame(view(&app, &local));
        harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == EDIT_IN_PROFILE_SETTINGS)
            .map(|(_, bounds)| bounds.center())
            .expect("the button is drawn")
    };
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let image = offscreen.render_at(view(&app, &local), SIZE, iced::mouse::Cursor::Available(at));
    assert_matches_golden("community_profile_sheet_link", &image, DEFAULT_TOLERANCE);
}

/// The sheet after a click on Forked's "Harbour lights": it is bordered, and both sample
/// rows show it at once (nothing is saved yet).
fn cosmetics_picker_banners() -> (App, Local) {
    use flaxative_ui::screens::main::cosmetics_picker::Message as Pick;
    let app = picker_scene();
    let local = picker_sheet(
        &app,
        &[Pick::Banner(Some(Snowflake(1_560_000_000_000_000_301)))],
    );
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn cosmetics_picker_banners_matches_golden() {
    let (app, local) = cosmetics_picker_banners();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("cosmetics_picker_banners", &image, DEFAULT_TOLERANCE);
}

/// [`cosmetics_picker_banners_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_cosmetics_picker_banners_matches_golden() {
    let (app, local) = cosmetics_picker_banners();
    assert_matches_golden(
        "light_cosmetics_picker_banners",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The sheet scrolled to "Name font" after a click on "Cosmetics Sans": charlie's name in
/// each font (Default, Cosmetics Sans) with its licence line, "Cosmetics Serif" refused and
/// listed as unavailable in the default font, and the sample rows in Cosmetics Sans.
fn cosmetics_picker_fonts() -> (App, Local) {
    use flaxative_ui::screens::main::cosmetics_picker::Message as Pick;
    let app = picker_scene();
    let mut local = picker_sheet(
        &app,
        &[Pick::Font(Some(Snowflake(
            common::name_fonts::COSMETICS_SANS,
        )))],
    );
    load_picker_fonts(&app, &mut local);
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn cosmetics_picker_fonts_matches_golden() {
    let (app, local) = cosmetics_picker_fonts();
    let image = render_wheeled(&app, &local, false);
    assert_matches_golden("cosmetics_picker_fonts", &image, DEFAULT_TOLERANCE);
}

/// [`cosmetics_picker_fonts_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_cosmetics_picker_fonts_matches_golden() {
    let (app, local) = cosmetics_picker_fonts();
    let image = render_wheeled(&app, &local, true);
    assert_matches_golden("light_cosmetics_picker_fonts", &image, DEFAULT_TOLERANCE);
}

/// Settings → Profile on a server with member cosmetics, scrolled to its end: under the
/// bio, the "Name style" card with the sample rows (charlie's own name and avatar, no
/// community), the banner sections, the fonts ("Cosmetics Sans" loaded, "Cosmetics Serif"
/// unavailable) and "Use in all my communities".
fn settings_profile_name_style() -> (App, Local) {
    let mut app = picker_scene();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let mut local = local_for(&app);
    load_picker_fonts(&app, &mut local);
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_name_style_matches_golden() {
    let (app, local) = settings_profile_name_style();
    let image = render_wheeled(&app, &local, false);
    assert_matches_golden("settings_profile_name_style", &image, DEFAULT_TOLERANCE);
}

/// [`settings_profile_name_style_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_profile_name_style_matches_golden() {
    let (app, local) = settings_profile_name_style();
    let image = render_wheeled(&app, &local, true);
    assert_matches_golden(
        "light_settings_profile_name_style",
        &image,
        DEFAULT_TOLERANCE,
    );
}

// --- Personal name banners client plan Task 8: the "Your banner" card ----------------------
// The scenes are [`picker_scene`]'s store on a server that also has personal name banners
// (`common::personal`, as the devserver's `cosmetics_personal` scenario): Forked shows them
// (its flags only bit 2, unknown to the client), "Quiet Room" hides them. The user's own
// banner is made-up art (`fluxer_devserver::images::personal_nameplate_frames`).

/// The picker's lists on a server with personal name banners: [`picker_scene`]'s, the user's
/// banner list (`banner` in slot 0, limit 1) and their choices in `guild` (the tile `tile`,
/// their own banner when `wearing`). charlie's member object in Forked shows their own banner
/// when `wearing` (the server displays it there), else "Tide"; in "Quiet Room" it shows
/// "Dunes".
fn personal_picker_scene(banner: Option<(u64, &str)>, guild: Snowflake, wearing: bool) -> App {
    use common::cosmetics::TIDE;
    use common::personal::{FORKED_FLAGS, MY_BANNER, app_from, list, mine, personal_ready};
    let mut frame = personal_ready(true, FORKED_FLAGS, &[(CHARLIE, TIDE)]);
    if wearing && guild == common::GUILD {
        for guild in frame["d"]["guilds"].as_array_mut().expect("guilds") {
            if guild["id"] != json!(common::GUILD.0.to_string()) {
                continue;
            }
            for member in guild["members"].as_array_mut().expect("members") {
                if member["user"]["id"] == json!(CHARLIE.to_string()) {
                    member["cosmetics"]["nameplate"] = json!({
                        "id": MY_BANNER.0.to_string(), "asset": MY_BANNER.1, "personal": true,
                    });
                }
            }
        }
    }
    // charlie's member object in "Quiet Room" shows "Dunes": the server displays the
    // fallback there, the community hiding members' own banners.
    if guild == common::personal::QUIET_ROOM {
        for guild in frame["d"]["guilds"].as_array_mut().expect("guilds") {
            if guild["id"] != json!(common::personal::QUIET_ROOM.0.to_string()) {
                continue;
            }
            for member in guild["members"].as_array_mut().expect("members") {
                if member["user"]["id"] == json!(CHARLIE.to_string()) {
                    member["cosmetics"] = json!({
                        "nameplate": {
                            "id": common::cosmetics::DUNES.0.to_string(),
                            "asset": common::cosmetics::DUNES.1,
                        },
                    });
                }
            }
        }
    }
    let mut app = app_from(&frame);
    status_clock(&mut app);
    app.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(guild)));
    let catalogue: fluxer_proto::models::CosmeticsCatalogue = serde_json::from_str(include_str!(
        "../../../fixtures/cosmetics/scenario/catalogue.json"
    ))
    .expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    let mut nameplates: Vec<fluxer_proto::models::Nameplate> = serde_json::from_str(include_str!(
        "../../../fixtures/cosmetics/guild_nameplates.json"
    ))
    .expect("guild nameplates");
    for plate in &mut nameplates {
        plate.guild_id = Some(common::GUILD);
    }
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: common::GUILD,
        nameplates,
    }));
    list(&mut app, banner, 1);
    let tile = if guild == common::GUILD {
        TIDE.0
    } else {
        common::cosmetics::DUNES.0
    };
    mine(
        &mut app,
        guild,
        Some(tile),
        wearing.then_some(MY_BANNER.0),
        guild == common::GUILD,
    );
    app
}

/// The user's own banner's pictures as the devserver draws them, for every URL the open
/// card or its sample rows ask for (`load_fixture_images` draws every banner alike).
fn load_personal_pictures(app: &App, local: &mut Local, guild: Option<Snowflake>) {
    use flaxative_ui::images::LoadedImage;
    let Some(card) = flaxative_core::selectors::cosmetics::personal_card(app, guild) else {
        return;
    };
    let (Some(banner), Some(pictures)) = (card.banner, card.pictures) else {
        return;
    };
    let hash = banner.asset.as_str().trim_start_matches("a_").to_owned();
    for scale in [1.0, 2.0] {
        let frame = fluxer_devserver::images::personal_nameplate_frames(banner.id, &hash, false)
            .into_iter()
            .next()
            .expect("a frame");
        local
            .media
            .images
            .insert(pictures.still_at(scale).clone(), LoadedImage::Still(frame));
    }
}

/// "Edit community profile" for `guild` on [`personal_picker_scene`]'s store, its card's
/// loads told, the pictures loaded.
fn personal_sheet(app: &mut App, guild: Snowflake) -> Local {
    use flaxative_ui::screens::main::modals::community_profile;
    let mut local = local_for(app);
    community_profile::open_on(
        &mut local.account.community_profile,
        &[UserAction::OpenCosmeticsPicker(guild)],
    );
    for action in community_profile::sync(&mut local.account.community_profile, app) {
        app.apply(CoreEvent::User(action));
    }
    common::load_fixture_images(app, &mut local);
    load_personal_pictures(app, &mut local, Some(guild));
    local
}

/// The sheet of Forked for a user without a banner of their own: under the sample rows (charlie
/// wearing "Tide"), "Your banner" with "0 / 1" and the "Upload banner…" tile, then "Name
/// banner" as today.
fn cosmetics_picker_personal_empty() -> (App, Local) {
    let mut app = personal_picker_scene(None, common::GUILD, false);
    let local = personal_sheet(&mut app, common::GUILD);
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn cosmetics_picker_personal_empty_matches_golden() {
    let (app, local) = cosmetics_picker_personal_empty();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("cosmetics_picker_personal_empty", &image, DEFAULT_TOLERANCE);
}

/// [`cosmetics_picker_personal_empty_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_cosmetics_picker_personal_empty_matches_golden() {
    let (app, local) = cosmetics_picker_personal_empty();
    assert_matches_golden(
        "light_cosmetics_picker_personal_empty",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The sheet of Forked with the user's own (animated) banner worn there: the sample rows show
/// it (the server's rule: Forked shows members' own banners), "Your banner" with "Animated"
/// and "1 / 1", its still with "Replace…" and "Delete", "Wear it here" on, and the tiles'
/// title "Name banner — shown here when your own banner isn't", "Tide" (the fallback)
/// bordered.
fn cosmetics_picker_personal() -> (App, Local) {
    let mut app = personal_picker_scene(Some(common::personal::MY_BANNER), common::GUILD, true);
    let local = personal_sheet(&mut app, common::GUILD);
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn cosmetics_picker_personal_matches_golden() {
    let (app, local) = cosmetics_picker_personal();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("cosmetics_picker_personal", &image, DEFAULT_TOLERANCE);
}

/// [`cosmetics_picker_personal_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_cosmetics_picker_personal_matches_golden() {
    let (app, local) = cosmetics_picker_personal();
    assert_matches_golden(
        "light_cosmetics_picker_personal",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The sheet of "Quiet Room", which hides members' own banners, the user wearing theirs
/// there with "Dunes" as the fallback: the sample rows show "Dunes" (what members see), "Wear
/// it here" on and usable, and right under it "Quiet Room doesn't show members' own banners.
/// Members here see the banner below instead."; below it "Dunes" is the bordered tile.
fn cosmetics_picker_personal_hidden() -> (App, Local) {
    use common::personal::{MY_BANNER, QUIET_ROOM, mine};
    let mut app = personal_picker_scene(Some(MY_BANNER), QUIET_ROOM, false);
    // Worn there, not displayed (the community's switch).
    app.cosmetics.my_guild.clear();
    mine(
        &mut app,
        QUIET_ROOM,
        Some(common::cosmetics::DUNES.0),
        Some(MY_BANNER.0),
        false,
    );
    let local = personal_sheet(&mut app, QUIET_ROOM);
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn cosmetics_picker_personal_hidden_matches_golden() {
    let (app, local) = cosmetics_picker_personal_hidden();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "cosmetics_picker_personal_hidden",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`cosmetics_picker_personal_hidden_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_cosmetics_picker_personal_hidden_matches_golden() {
    let (app, local) = cosmetics_picker_personal_hidden();
    assert_matches_golden(
        "light_cosmetics_picker_personal_hidden",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// [`cosmetics_picker_personal_empty`] after "Upload banner…" with "moonrise.png" picked
/// and read: the upload form under the card, the picture's middle band cut to 5:1 at
/// 320 × 64 with "Preview of your banner, cut to 5:1 from the middle", "Cancel" and "Upload".
fn cosmetics_picker_personal_upload_crop() -> (App, Local) {
    use flaxative_core::chat::port::{FileRef, FileSource};
    use flaxative_ui::screens::main::modals::community_profile::{self, Message};
    use flaxative_ui::screens::main::personal_banner::Message as Card;
    let (app, mut local) = cosmetics_picker_personal_empty();
    let state = &mut local.account.community_profile;
    let file = FileRef {
        id: 1,
        source: FileSource::Path("/home/demo/Pictures/moonrise.png".into()),
        name: "moonrise.png".to_owned(),
        size: 120_000,
        content_type: "image/png".to_owned(),
    };
    community_profile::update(state, Message::Card(Card::Upload), &app);
    assert!(state.card.take_pick_request());
    community_profile::update(state, Message::Card(Card::Picked(Some(file.clone()))), &app);
    let _ = state.card.take_read_request().expect("the pick is read");
    community_profile::update(
        state,
        Message::Card(Card::Read {
            file: Box::new(file),
            preview: flaxative_ui::screens::main::banner_upload::decode_preview(
                &banner_upload_png(),
            ),
        }),
        &app,
    );
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn cosmetics_picker_personal_upload_crop_matches_golden() {
    let (app, local) = cosmetics_picker_personal_upload_crop();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "cosmetics_picker_personal_upload_crop",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`cosmetics_picker_personal_upload_crop_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_cosmetics_picker_personal_upload_crop_matches_golden() {
    let (app, local) = cosmetics_picker_personal_upload_crop();
    assert_matches_golden(
        "light_cosmetics_picker_personal_upload_crop",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Settings → Profile's "Name style" card on a server with personal name banners: the
/// sample rows (no community), "Your banner" with the user's still and "Replace…",
/// "Delete" and "Use in all my communities" in place of the switch, then the sections.
fn settings_profile_name_style_personal() -> (App, Local) {
    let mut app = personal_picker_scene(Some(common::personal::MY_BANNER), common::GUILD, false);
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let mut local = local_for(&app);
    for action in flaxative_ui::screens::settings::profile::sync(&mut local.settings.profile, &app)
    {
        app.apply(CoreEvent::User(action));
    }
    common::load_fixture_images(&app, &mut local);
    load_personal_pictures(&app, &mut local, None);
    load_picker_fonts(&app, &mut local);
    (app, local)
}

/// The Profile page scrolled so the "Name style" card's top shows.
fn render_name_style(app: &App, local: &Local, light: bool) -> image::RgbaImage {
    use iced::{Event, Point, mouse};
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    if light {
        offscreen = offscreen.with_theme(flaxative_ui::theme::Theme::LIGHT);
    }
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels {
            x: 0.0,
            y: -PERSONAL_PROFILE_SCROLL,
        },
    });
    offscreen.event(view(app, local), SIZE, Point::new(640.0, 360.0), &wheel);
    offscreen.render_at(view(app, local), SIZE, mouse::Cursor::Unavailable)
}

/// How far [`render_name_style`] scrolls the Profile page: to the "Name style" card.
const PERSONAL_PROFILE_SCROLL: f32 = 700.0;

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_name_style_personal_matches_golden() {
    let (app, local) = settings_profile_name_style_personal();
    let image = render_name_style(&app, &local, false);
    assert_matches_golden(
        "settings_profile_name_style_personal",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`settings_profile_name_style_personal_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_settings_profile_name_style_personal_matches_golden() {
    let (app, local) = settings_profile_name_style_personal();
    let image = render_name_style(&app, &local, true);
    assert_matches_golden(
        "light_settings_profile_name_style_personal",
        &image,
        DEFAULT_TOLERANCE,
    );
}

// --- Personal name banners client plan Task 9: the Moderation switch, the menu, the row ----

/// The session id the personal scenes' READY carries, and the live connection's.
const PERSONAL_SESSION: &str = "s1";

/// [`cosmetics_serveradmin_ready`] on a server that also has personal name banners (in
/// `gateway_features`, the session [`PERSONAL_SESSION`]), Forked's `nameplate_flags` 0b100
/// (an unknown bit only: it shows members' own banners); mallory wears her own banner when
/// `mallory_personal`.
fn personal_serveradmin_ready(mallory_personal: bool) -> String {
    let mut frame: Value = serde_json::from_str(&cosmetics_serveradmin_ready()).expect("READY");
    let d = &mut frame["d"];
    d["session_id"] = json!(PERSONAL_SESSION);
    d["gateway_features"] = json!([
        "presence_activities",
        "member_cosmetics",
        "personal_nameplates"
    ]);
    d["guilds"][0]["properties"]["nameplate_flags"] = json!(0b100);
    if mallory_personal {
        let mallory = d["guilds"][0]["members"]
            .as_array_mut()
            .expect("members")
            .iter_mut()
            .find(|member| member["user"]["id"] == "1554240000000000006")
            .expect("mallory");
        mallory["cosmetics"]["nameplate"] =
            json!({"id": "1446000000000000031", "asset": "ba5e0c0d", "personal": true});
    }
    frame.to_string()
}

/// Community settings → Moderation as the owner of "Forked" on a server with personal name
/// banners, on a live connection, "Forked" blocking the two banners of
/// [`moderation_blocked_banners`].
fn moderation_name_banners() -> App {
    use flaxative_core::admin::guild::GuildTab;
    use flaxative_core::admin::{AdminAction, SettingsTabRef};
    let mut app = serveradmin_guild_settings(&personal_serveradmin_ready(false), false);
    app.apply(CoreEvent::GatewayState(
        flaxative_core::GatewayState::Ready {
            session_id: PERSONAL_SESSION.to_owned(),
        },
    ));
    assert!(app.personal_nameplates_live());
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Moderation,
        ))),
    );
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: flaxative_core::EffectId(u64::MAX),
        guild_id: common::GUILD,
        nameplate_ids: vec![
            Snowflake(COSMETICS_AURORA.parse().expect("id")),
            Snowflake(COSMETICS_HARBOUR.parse().expect("id")),
        ],
    }));
    user(&mut app, UserAction::OpenCosmeticsPicker(common::GUILD));
    let catalogue: fluxer_proto::models::CosmeticsCatalogue =
        serde_json::from_str(include_str!("../../../fixtures/cosmetics/catalogue.json"))
            .expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    app
}

/// Community settings → Moderation on a server with personal name banners, scrolled to its
/// end: after the 2FA requirement, "Name banners" with "Show members' own banners" on (bit 0
/// of `nameplate_flags` clear) and its description under it, then "Banners from other
/// communities" as in `guild_settings_moderation_blocked_banners.png`.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_moderation_name_banners_matches_golden() {
    let image = render_scrolled_to_end(&moderation_name_banners(), false);
    assert_matches_golden(
        "guild_settings_moderation_name_banners",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`guild_settings_moderation_name_banners_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_guild_settings_moderation_name_banners_matches_golden() {
    let image = render_scrolled_to_end(&moderation_name_banners(), true);
    assert_matches_golden(
        "light_guild_settings_moderation_name_banners",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The `serveradmin` scenario on a server with personal name banners, mallory wearing her own
/// banner, her member menu open as the owner sees it.
fn member_menu_cosmetics_personal() -> (App, Local) {
    use flaxative_ui::screens::main::menus;
    let ready = personal_serveradmin_ready(true);
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(common::WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(common::LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::GatewayState(
        flaxative_core::GatewayState::Ready {
            session_id: PERSONAL_SESSION.to_owned(),
        },
    ));
    app.apply(CoreEvent::Gateway(dispatch(&ready)));
    assert!(app.personal_nameplates_live());
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = local_for(&app);
    menus::update(
        &mut local.account.menus,
        menus::Message::Open {
            target: serveradmin_mallory(),
            position: iced::Point::new(900.0, 90.0),
        },
        &app,
        false,
    );
    (app, local)
}

/// mallory's member menu as the owner sees it, mallory wearing her own banner: as
/// `member_menu_cosmetics.png`, its block row worded "Block this member's banner here".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_menu_cosmetics_personal_matches_golden() {
    let (app, local) = member_menu_cosmetics_personal();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("member_menu_cosmetics_personal", &image, DEFAULT_TOLERANCE);
}

/// [`member_menu_cosmetics_personal_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_menu_cosmetics_personal_matches_golden() {
    let (app, local) = member_menu_cosmetics_personal();
    assert_matches_golden(
        "light_member_menu_cosmetics_personal",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// [`member_list_banner_scene`] on a server with personal name banners, ada wearing her own
/// banner (made-up art, `personal_nameplate_frames`) in place of "Dunes": the row is drawn as
/// the community banner's, only the picture differs (no drawing change, spec §8.4).
fn member_list_personal_banner_scene() -> (App, Local) {
    use common::cosmetics::{DUNES, TIDE, app_from_ready, ready};
    use common::personal::ADA_BANNER;
    use flaxative_ui::images::LoadedImage;
    let mut frame = ready(true, &[(ADA, DUNES), (CHARLIE, TIDE)]);
    let d = &mut frame["d"];
    d["gateway_features"]
        .as_array_mut()
        .expect("gateway_features")
        .push(json!("personal_nameplates"));
    for guild in d["guilds"].as_array_mut().expect("guilds") {
        for member in guild["members"].as_array_mut().into_iter().flatten() {
            if member["user"]["id"] == json!(ADA.to_string()) && member["cosmetics"].is_object() {
                member["cosmetics"]["nameplate"] = json!({
                    "id": ADA_BANNER.0.to_string(), "asset": ADA_BANNER.1, "personal": true,
                });
            }
        }
    }
    let mut app = app_from_ready(true, &frame);
    assert!(app.session.personal_nameplates);
    status_clock(&mut app);
    let mut local = local_for(&app);
    let model = flaxative_ui::screens::main::model_with(&app, &local.member_list);
    let hash = ADA_BANNER.1.trim_start_matches("a_");
    for url in flaxative_ui::screens::main::media::banners_wanted(&model, &app, &local) {
        if url.path().contains(&ADA_BANNER.0.to_string()) {
            let still = fluxer_devserver::images::personal_nameplate_frames(
                Snowflake(ADA_BANNER.0),
                hash,
                false,
            )
            .into_iter()
            .next()
            .expect("a frame");
            local.media.images.insert(url, LoadedImage::Still(still));
        }
    }
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_personal_banner_matches_golden() {
    // The renderer first, as for `member_list_banner` (the scrim is measured in the bundled
    // fonts when the view is built).
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let (app, local) = member_list_personal_banner_scene();
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_personal_banner", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_personal_banner_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_personal_banner_matches_golden() {
    let (app, local) = member_list_personal_banner_scene();
    assert_matches_golden(
        "light_member_list_personal_banner",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

// The client's title bar (#1500). Every other screen of the suite is the client without it,
// as the window drew no system bar either, and with the channel header as under the system's
// bar (the update and inbox buttons in it); these show the bar over a scene, as the window
// draws it (`title_bar::chrome`, the header without the buttons the bar holds), with a fixed
// build name so they never follow the real build's.

/// The build the title bar scenes name: a nightly, and its `--debug-info` first line.
const SCENE_BUILD: &str = "Flaxative 2026.1127.532";
const SCENE_BUILD_LINE: &str = "flaxative 0.1.0 (git 0123456789ab), nightly 2026.1127.532";

/// `app`'s screen under the title bar, dressed as `chrome`, in `theme`, with the pointer at
/// `cursor`.
fn render_title_bar_of(
    app: &App,
    local: &Local,
    chrome: flaxative_ui::widgets::title_bar::Chrome,
    theme: flaxative_ui::theme::Theme,
    cursor: Option<iced::Point>,
) -> image::RgbaImage {
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu().with_theme(theme);
    flaxative_ui::widgets::title_bar::set_bar_drawn(chrome.bar());
    let bar = flaxative_ui::app::bar(app, local, SCENE_BUILD, SCENE_BUILD_LINE);
    let window =
        flaxative_ui::widgets::title_bar::chrome(view(app, local), chrome, bar, |message| {
            UiMessage::TitleBar(message)
        });
    let image = offscreen.render_at(
        window,
        SIZE,
        cursor.map_or(
            iced::mouse::Cursor::Unavailable,
            iced::mouse::Cursor::Available,
        ),
    );
    flaxative_ui::widgets::title_bar::set_bar_drawn(false);
    image
}

/// The basic scenario's #general under the title bar ([`render_title_bar_of`]).
fn render_title_bar(
    chrome: flaxative_ui::widgets::title_bar::Chrome,
    theme: flaxative_ui::theme::Theme,
    cursor: Option<iced::Point>,
) -> image::RgbaImage {
    let app = basic_scenario();
    let local = local_for(&app);
    render_title_bar_of(&app, &local, chrome, theme, cursor)
}

const TITLE_BAR_NORMAL: flaxative_ui::widgets::title_bar::Chrome =
    flaxative_ui::widgets::title_bar::Chrome {
        system_title_bar: false,
        maximized: false,
        fullscreen: false,
        transparent: true,
        zoom: 100,
    };

/// The bar in Dark over the basic scenario's #general: the arrows (nowhere to go yet), the
/// build, Forked's icon and name in the middle, the inbox, the separator, minimise, maximise
/// and close; the header without its inbox.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn title_bar_matches_golden() {
    let image = render_title_bar(TITLE_BAR_NORMAL, flaxative_ui::theme::Theme::DARK, None);
    assert_matches_golden("title_bar", &image, DEFAULT_TOLERANCE);
}

/// Maximised: the middle button restores ("Restore window", two squares).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn title_bar_maximized_matches_golden() {
    let chrome = flaxative_ui::widgets::title_bar::Chrome {
        maximized: true,
        ..TITLE_BAR_NORMAL
    };
    let image = render_title_bar(chrome, flaxative_ui::theme::Theme::DARK, None);
    assert_matches_golden("title_bar_maximized", &image, DEFAULT_TOLERANCE);
}

/// The pointer on the close button: the danger colour, the glyph white, its tooltip under it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn title_bar_close_hovered_matches_golden() {
    let image = render_title_bar(
        TITLE_BAR_NORMAL,
        flaxative_ui::theme::Theme::DARK,
        Some(iced::Point::new(1280.0 - 23.0, 16.0)),
    );
    assert_matches_golden("title_bar_close_hovered", &image, DEFAULT_TOLERANCE);
}

/// The bar in Light.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_title_bar_matches_golden() {
    let image = render_title_bar(TITLE_BAR_NORMAL, flaxative_ui::theme::Theme::LIGHT, None);
    assert_matches_golden("light_title_bar", &image, DEFAULT_TOLERANCE);
}

/// A community shown after another channel of it: the back arrow lit (the forward one
/// dimmed), Forked's icon and name in the middle; the pointer on the back arrow, its tooltip
/// under it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn title_bar_community_matches_golden() {
    let mut app = basic_scenario();
    user(&mut app, UserAction::SelectChannel(common::HANGOUT));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let local = local_for(&app);
    let image = render_title_bar_of(
        &app,
        &local,
        TITLE_BAR_NORMAL,
        flaxative_ui::theme::Theme::DARK,
        Some(iced::Point::new(8.0 + 16.0, 16.0)),
    );
    assert_matches_golden("title_bar_community", &image, DEFAULT_TOLERANCE);
}

/// An update available: the update button (green download glyph) in the bar before the
/// inbox; the header keeps neither.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn title_bar_update_matches_golden() {
    let app = update_available();
    let local = local_for(&app);
    let image = render_title_bar_of(
        &app,
        &local,
        TITLE_BAR_NORMAL,
        flaxative_ui::theme::Theme::DARK,
        None,
    );
    assert_matches_golden("title_bar_update", &image, DEFAULT_TOLERANCE);
}

/// The DM with ada of the `textchat` scenario: her avatar and name in the middle.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn title_bar_dm_matches_golden() {
    let mut app = common::textchat_app(None);
    user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    let local = local_for(&app);
    let image = render_title_bar_of(
        &app,
        &local,
        TITLE_BAR_NORMAL,
        flaxative_ui::theme::Theme::DARK,
        None,
    );
    assert_matches_golden("title_bar_dm", &image, DEFAULT_TOLERANCE);
}

/// The channel header under the client's bar with an update available and the inbox open: the
/// header ends with the search bar, the inbox popout opens under the bar's inbox button.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn title_bar_header_matches_golden() {
    let mut app = update_available();
    user(
        &mut app,
        UserAction::OpenInbox(flaxative_core::chat::InboxTab::default()),
    );
    let local = local_for(&app);
    let image = render_title_bar_of(
        &app,
        &local,
        TITLE_BAR_NORMAL,
        flaxative_ui::theme::Theme::DARK,
        None,
    );
    assert_matches_golden("title_bar_header", &image, DEFAULT_TOLERANCE);
}

/// Settings → Appearance → Window, the page's last section: "Use the system title bar", off.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_appearance_window_matches_golden() {
    use flaxative_ui::screens::settings::{
        self, Message as SettingsMessage, Panel, appearance, nav,
    };
    use flaxative_ui::theme::palette;
    use iced::widget::{container, row};
    use iced::{Fill, Padding};

    let mut app = basic_scenario();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let model = settings::model(&app);
    let panel = model
        .panels
        .iter()
        .find_map(|panel| match panel {
            Panel::Appearance(panel @ appearance::AppearancePanel::Window { .. }) => Some(*panel),
            _ => None,
        })
        .expect("the Window section");
    let section = appearance::view(&panel, &app, &appearance::State::default(), None)
        .map(SettingsMessage::Appearance);
    let page = container(container(section).max_width(740.0).width(Fill))
        .center_x(Fill)
        .padding(Padding {
            top: 24.0,
            left: 32.0,
            right: 32.0,
            bottom: 24.0,
        })
        .width(Fill)
        .height(Fill)
        .style(palette::container::secondary);
    let view: flaxative_ui::Element<'_, SettingsMessage> = row![nav::view(&model.nav), page].into();
    let image = render(view.map(flaxative_ui::UiMessage::Settings), SIZE);
    assert_matches_golden("settings_appearance_window", &image, DEFAULT_TOLERANCE);
}

// The window's rounded corners (#1500): under the client's bar, in the window's normal
// floating state, the four outer corners are cut to `CORNER_RADIUS` with transparent pixels
// outside the curve, whatever the screen paints edge to edge. These read the corner pixels'
// alpha of the window as `title_bar::chrome` draws it at scale 1 and 1.25 (no golden).

/// `app`'s screen dressed as the window draws it under the client's bar with rounded corners,
/// at scales 1 and 1.25: the corners are transparent outside the curve, opaque inside.
fn assert_window_corners(app: &App, local: &Local, what: &str) {
    use iced::theme::Base as _;
    let theme = flaxative_ui::theme::Theme::DARK;
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu().with_theme(theme);
    let clear = theme.base().background_color;
    for scale in [1.0, 1.25] {
        flaxative_ui::widgets::title_bar::set_bar_drawn(true);
        let bar = flaxative_ui::app::bar(app, local, SCENE_BUILD, SCENE_BUILD_LINE);
        let window = flaxative_ui::widgets::title_bar::chrome(
            view(app, local),
            TITLE_BAR_NORMAL,
            bar,
            UiMessage::TitleBar,
        );
        let image = offscreen.render_scaled(window, SIZE, scale, clear);
        flaxative_ui::widgets::title_bar::set_bar_drawn(false);
        flaxative_ui::testing::assert_rounded_corners(
            &image,
            flaxative_ui::widgets::window_corners::CORNER_RADIUS * scale,
            &format!("{what} at {scale}"),
        );
    }
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn window_corners_are_transparent_on_the_main_and_login_screens() {
    let app = basic_scenario();
    assert_window_corners(&app, &local_for(&app), "main");
    let login = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io/").expect("instance URL"),
    ));
    assert_window_corners(&login, &local_for(&login), "login");
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn window_corners_are_transparent_over_settings_and_a_modal() {
    let mut app = basic_scenario();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    assert_window_corners(&app, &local_for(&app), "settings");
    // A modal's dim backdrop paints the whole window.
    let (app, mut local) = soundboard_with_icons();
    local.soundboard.confirm = Some(flaxative_ui::screens::main::soundboard::PendingDelete {
        guild_id: common::GUILD,
        sound_id: Snowflake(1_554_260_000_000_000_101),
    });
    assert_window_corners(&app, &local, "modal");
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn window_corners_are_transparent_over_the_lightbox_and_the_call() {
    let (mut app, _) = with_showcase(&[SHOWCASE_FOUR_IMAGES]);
    app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id: Snowflake(SHOWCASE_FOUR_IMAGES),
        index: 1,
    }));
    let (_, mut local) = with_showcase(&[SHOWCASE_FOUR_IMAGES]);
    let viewer = flaxative_ui::screens::main::media_viewer::model(
        &app,
        flaxative_ui::widgets::message_content::MediaPolicy::default(),
    )
    .expect("the lightbox");
    let url = flaxative_ui::screens::main::media_viewer::picture_url(&viewer).expect("a URL");
    let picture = fluxer_devserver::images::picture(url.path(), 1200, 630);
    local
        .media
        .images
        .insert(url, flaxative_ui::images::LoadedImage::Still(picture));
    assert_window_corners(&app, &local, "lightbox");
    let call = in_hangout_call();
    assert_window_corners(&call, &local_for(&call), "call view");
    // The focused stream fills the call area up to the window's bottom corners.
    let (app, mut local) = watching_stream();
    local.call.sync(&app);
    assert_window_corners(&app, &local, "stream focus");
}

// --- Flag banners (#1528): the member list, the picker and the Moderation switches ----------

/// The flag scenes' store: Forked's members wearing [`common::flags::WEARING`] (ada also
/// "Dunes", which her flag is drawn over; no flag at all when `forked` hides them, as the server
/// sends none then), on a server with flag banners and without personal banners (so the picker
/// shows no "Your banner" card), Forked's `nameplate_flags` `forked`.
fn flags_scene_app(forked: u32) -> App {
    use common::cosmetics::DUNES;
    use common::flags::{WEARING, flags_ready};
    // A community hiding flags: the server sends none there.
    let wearing: &[(u64, &str)] = if forked & 0b100 == 0 { &WEARING } else { &[] };
    let mut frame = flags_ready(true, forked, wearing, &[(ADA, DUNES)]);
    frame["d"]["gateway_features"] =
        json!(["presence_activities", "member_cosmetics", "flag_banners"]);
    let mut app = common::personal::app_from(&frame);
    assert!(app.flag_banners_live());
    status_clock(&mut app);
    app
}

/// The member list with flags, still (no hover): ada's Canada over her banner, Bob's United
/// States, grace's Japan, Linus's France, mallory's Quebec and charlie's Maryland, each in the
/// row's right part, fading to the list's surface towards the left, under the row's text
/// scrim, its fold shading baked in.
fn member_list_flags_scene() -> (App, Local) {
    let app = flags_scene_app(0);
    let mut local = local_for(&app);
    common::flags::load_flags(&app, &mut local);
    (app, local)
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_flags_matches_golden() {
    // The renderer first: the scrim is measured in the bundled fonts when the view is built.
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let (app, local) = member_list_flags_scene();
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("member_list_flags", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_flags_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_flags_matches_golden() {
    let (app, local) = member_list_flags_scene();
    assert_matches_golden(
        "light_member_list_flags",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// "Edit community profile" of Forked on [`flags_scene_app`] (charlie wears Maryland's flag
/// there), with `messages` applied to its picker, the art loaded.
fn flags_sheet(
    forked: u32,
    messages: Vec<flaxative_ui::screens::main::cosmetics_picker::Message>,
) -> (App, Local) {
    use flaxative_ui::screens::main::modals::community_profile::{self, Message};
    let mut app = flags_scene_app(forked);
    app.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(
        common::GUILD,
    )));
    let catalogue: fluxer_proto::models::CosmeticsCatalogue = serde_json::from_str(include_str!(
        "../../../fixtures/cosmetics/scenario/catalogue.json"
    ))
    .expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    let mut local = local_for(&app);
    community_profile::open_on(
        &mut local.account.community_profile,
        &[UserAction::OpenCosmeticsPicker(common::GUILD)],
    );
    for action in community_profile::sync(&mut local.account.community_profile, &app) {
        app.apply(CoreEvent::User(action));
    }
    for message in messages {
        community_profile::update(
            &mut local.account.community_profile,
            Message::Picker(message),
            &app,
        );
    }
    common::load_fixture_images(&app, &mut local);
    common::flags::load_flags(&app, &mut local);
    (app, local)
}

/// The sheet with the country list open: "Flag" with Canada picked ("Remove flag", "Done"),
/// the search "c" and the list of the countries and regions whose name or code starts with it,
/// Canada's row highlighted as picked, each row the flag's bundled art, its name and its code;
/// the samples preview Canada's flag.
fn cosmetics_picker_flags_list() -> (App, Local) {
    use flaxative_ui::screens::main::cosmetics_picker::Message as Pick;
    flags_sheet(
        0,
        vec![
            Pick::FlagOpen,
            Pick::FlagPick(fluxer_proto::models::FlagCode::new("CA").expect("code")),
            Pick::FlagQuery("c".to_owned()),
        ],
    )
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn cosmetics_picker_flags_list_matches_golden() {
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let (app, local) = cosmetics_picker_flags_list();
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("cosmetics_picker_flags_list", &image, DEFAULT_TOLERANCE);
}

/// [`cosmetics_picker_flags_list_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_cosmetics_picker_flags_list_matches_golden() {
    let (app, local) = cosmetics_picker_flags_list();
    assert_matches_golden(
        "light_cosmetics_picker_flags_list",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The sheet with Quebec's flag picked and the list closed: both sample rows (the window's
/// theme and the other) draw Quebec's flag behind charlie's name, still.
fn cosmetics_picker_flags_preview() -> (App, Local) {
    use flaxative_ui::screens::main::cosmetics_picker::Message as Pick;
    flags_sheet(
        0,
        vec![Pick::FlagPick(
            fluxer_proto::models::FlagCode::new("CA-QC").expect("code"),
        )],
    )
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn cosmetics_picker_flags_preview_matches_golden() {
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let (app, local) = cosmetics_picker_flags_preview();
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("cosmetics_picker_flags_preview", &image, DEFAULT_TOLERANCE);
}

/// [`cosmetics_picker_flags_preview_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_cosmetics_picker_flags_preview_matches_golden() {
    let (app, local) = cosmetics_picker_flags_preview();
    assert_matches_golden(
        "light_cosmetics_picker_flags_preview",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The sheet of Forked hiding flags (bit 2): under "Flag" (Japan picked), "Forked doesn't show
/// flag banners. Members here see the banner below instead."; the samples show no flag.
fn cosmetics_picker_flags_hidden() -> (App, Local) {
    use flaxative_ui::screens::main::cosmetics_picker::Message as Pick;
    flags_sheet(
        0b100,
        vec![Pick::FlagPick(
            fluxer_proto::models::FlagCode::new("JP").expect("code"),
        )],
    )
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn cosmetics_picker_flags_hidden_matches_golden() {
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let (app, local) = cosmetics_picker_flags_hidden();
    let image = offscreen.render(view(&app, &local), SIZE);
    assert_matches_golden("cosmetics_picker_flags_hidden", &image, DEFAULT_TOLERANCE);
}

/// [`cosmetics_picker_flags_hidden_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_cosmetics_picker_flags_hidden_matches_golden() {
    let (app, local) = cosmetics_picker_flags_hidden();
    assert_matches_golden(
        "light_cosmetics_picker_flags_hidden",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// Community settings → Moderation on a server with personal name banners and flag banners,
/// as [`moderation_name_banners`]: "Name banners" with "Show members' own banners" on and
/// "Show flag banners" off (bit 2 of `nameplate_flags` set), each with its description.
fn moderation_flag_banners() -> App {
    use flaxative_core::admin::guild::GuildTab;
    use flaxative_core::admin::{AdminAction, SettingsTabRef};
    let mut frame: Value = serde_json::from_str(&personal_serveradmin_ready(false)).expect("READY");
    frame["d"]["gateway_features"] = json!([
        "presence_activities",
        "member_cosmetics",
        "personal_nameplates",
        "flag_banners"
    ]);
    frame["d"]["guilds"][0]["properties"]["nameplate_flags"] = json!(0b100);
    let mut app = serveradmin_guild_settings(&frame.to_string(), false);
    app.apply(CoreEvent::GatewayState(
        flaxative_core::GatewayState::Ready {
            session_id: PERSONAL_SESSION.to_owned(),
        },
    ));
    assert!(app.flag_banners_live());
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Moderation,
        ))),
    );
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: flaxative_core::EffectId(u64::MAX),
        guild_id: common::GUILD,
        nameplate_ids: Vec::new(),
    }));
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_moderation_flag_banners_matches_golden() {
    let image = render_scrolled_to_end(&moderation_flag_banners(), false);
    assert_matches_golden(
        "guild_settings_moderation_flag_banners",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`guild_settings_moderation_flag_banners_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_guild_settings_moderation_flag_banners_matches_golden() {
    let image = render_scrolled_to_end(&moderation_flag_banners(), true);
    assert_matches_golden(
        "light_guild_settings_moderation_flag_banners",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// Community settings → Moderation on a server with the community banner switches (#1541), as
/// [`moderation_flag_banners`]: "Name banners" with "Show members' own banners", "Show flag
/// banners", "Show banners from other communities" off (bit 1 set) and "Let members wear this
/// community's banners elsewhere" on, each with its description.
fn moderation_banner_switches() -> App {
    use flaxative_core::admin::guild::GuildTab;
    use flaxative_core::admin::{AdminAction, SettingsTabRef};
    let mut frame: Value = serde_json::from_str(&personal_serveradmin_ready(false)).expect("READY");
    frame["d"]["gateway_features"] = json!([
        "presence_activities",
        "member_cosmetics",
        "personal_nameplates",
        "flag_banners",
        "nameplate_switches_external"
    ]);
    frame["d"]["guilds"][0]["properties"]["nameplate_flags"] = json!(0b10);
    let mut app = serveradmin_guild_settings(&frame.to_string(), false);
    app.apply(CoreEvent::GatewayState(
        flaxative_core::GatewayState::Ready {
            session_id: PERSONAL_SESSION.to_owned(),
        },
    ));
    assert!(app.session.nameplate_switches_live());
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Moderation,
        ))),
    );
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: flaxative_core::EffectId(u64::MAX),
        guild_id: common::GUILD,
        nameplate_ids: Vec::new(),
    }));
    app
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_moderation_banner_switches_matches_golden() {
    let image = render_scrolled_to_end(&moderation_banner_switches(), false);
    assert_matches_golden(
        "guild_settings_moderation_banner_switches",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`guild_settings_moderation_banner_switches_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_guild_settings_moderation_banner_switches_matches_golden() {
    let image = render_scrolled_to_end(&moderation_banner_switches(), true);
    assert_matches_golden(
        "light_guild_settings_moderation_banner_switches",
        &image,
        DEFAULT_TOLERANCE,
    );
}

// Community tags (#1530). The scenes run on a server whose live READY listed `guild_tags`
// (`Session::guild_tags`); every other screen runs without it, so no existing golden changed.

/// The community of the fork's tag card fixture (`fixtures/guild_tags/tag_card.json`), which
/// the user is not in.
const CUBE_CLUB: Snowflake = Snowflake(1_530_000_000_000_000_001);
/// Another community the user is not in, whose tag ÉTÉ has no badge (accented capitals: the
/// CI image has no CJK font, so no CJK text is drawn in a golden).
const SUMMER_CLUB: Snowflake = Snowflake(1_530_000_000_000_000_002);

/// `user` wears `guild`'s tag `text` with `badge`.
fn wear_tag(
    app: &mut App,
    user: u64,
    guild: Snowflake,
    text: &str,
    badge: Option<fluxer_proto::models::TagBadge>,
) {
    let held = app.users.by_id.get_mut(&Snowflake(user)).expect("the user");
    held.tag = Some(Some(Box::new(fluxer_proto::models::UserTag {
        guild_id: guild,
        text: text.to_owned(),
        badge,
    })));
}

/// Forked's tag: FRKD with the fork and knife.
fn forked_tag(app: &mut App) {
    use fluxer_proto::models::{GuildTag, TagBadge};
    app.guilds
        .by_id
        .get_mut(&common::GUILD)
        .expect("Forked")
        .guild
        .tag = Some(GuildTag {
        text: "FRKD".to_owned(),
        badge: Some(TagBadge::Unicode("🍴".to_owned())),
        invite_code: Some("forked".to_owned()),
    });
}

/// The `dailyuse` scenario's #general of Forked on a server with community tags: Forked's tag
/// FRKD with the fork and knife, worn by the user (Charlie), ada and Linus; mallory wears Cube
/// Club's CUBE (its custom emoji badge), Grace Summer Club's ÉTÉ (no badge); relay wears none.
fn tags_scene_app() -> App {
    use common::dailyuse;
    use fluxer_proto::models::TagBadge;
    let mut app = dailyuse::dailyuse_app_live(
        dailyuse::history_with(""),
        Some(&["presence_activities", "guild_tags"]),
    );
    assert!(app.guild_tags_live());
    forked_tag(&mut app);
    // `GET /users/@me/guild-tag`'s answer, as Settings → My Profile asks it.
    app.guild_tags.chosen = Some(Some(common::GUILD));
    let fork = || Some(TagBadge::Unicode("🍴".to_owned()));
    for user in [CHARLIE, ADA, common::LINUS] {
        wear_tag(&mut app, user, common::GUILD, "FRKD", fork());
    }
    wear_tag(
        &mut app,
        common::MALLORY,
        CUBE_CLUB,
        "CUBE",
        Some(TagBadge::Custom {
            id: Snowflake(1_530_000_000_000_000_100),
            name: Some("cube".to_owned()),
            animated: false,
        }),
    );
    wear_tag(&mut app, common::GRACE, SUMMER_CLUB, "ÉTÉ", None);
    status_clock(&mut app);
    app
}

/// [`local_for`] with the badges' pictures (stand-ins of Twemoji, the devserver's custom emoji).
fn tags_local(app: &App) -> Local {
    let mut local = local_for(app);
    common::load_emoji_images(app, &mut local);
    local
}

/// #general of Forked with community tags: the 18 px chip after each wearer's name in the
/// cozy headers, the 16 px chip in the member list rows, the voice rows and the user panel;
/// FRKD with its badge, Cube Club's CUBE with its custom emoji, Summer Club's ÉTÉ without a
/// badge.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_tags_channel_matches_golden() {
    let app = tags_scene_app();
    let local = tags_local(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_tags_channel", &image, DEFAULT_TOLERANCE);
}

/// [`guild_tags_channel_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_guild_tags_channel_matches_golden() {
    let app = tags_scene_app();
    let local = tags_local(&app);
    assert_matches_golden(
        "light_guild_tags_channel",
        &render_light(&app, &local),
        DEFAULT_TOLERANCE,
    );
}

/// The same channel in the compact message display: the 16 px chip between the name and the
/// text.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_tags_compact_matches_golden() {
    let mut app = tags_scene_app();
    user(
        &mut app,
        UserAction::Settings(flaxative_core::settings::SettingsAction::Write(Box::new(
            fluxer_proto::models::UserSettingsPatch {
                message_display_compact: Some(true),
                ..fluxer_proto::models::UserSettingsPatch::default()
            },
        ))),
    );
    let local = tags_local(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_tags_compact", &image, DEFAULT_TOLERANCE);
}

/// Forked hides other communities' tags (`nameplate_flags` bit 3): only FRKD is shown in it;
/// mallory's CUBE and Grace's ÉTÉ are not.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_tags_hidden_matches_golden() {
    let mut app = tags_scene_app();
    app.guilds
        .by_id
        .get_mut(&common::GUILD)
        .expect("Forked")
        .guild
        .nameplate_flags = fluxer_proto::models::NameplateFlags::from_bits(8);
    let local = tags_local(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_tags_hidden", &image, DEFAULT_TOLERANCE);
}

/// mallory's CUBE clicked in the member list: the tag card of Cube Club (the fork's fixture), its
/// icon, name and chip, and "Join" (the user is not in it; its invite never expires).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_tags_card_matches_golden() {
    use flaxative_core::guild_tags::CardFetch;
    let mut app = tags_scene_app();
    let card: fluxer_proto::models::GuildTagCard =
        serde_json::from_str(include_str!("../../../fixtures/guild_tags/tag_card.json"))
            .expect("the card fixture");
    app.guild_tags
        .cards
        .insert(CUBE_CLUB, CardFetch::Ready(Box::new(card)));
    let mut local = tags_local(&app);
    local.account.tag_card = Some(flaxative_ui::screens::main::tag_card::State {
        guild_id: CUBE_CLUB,
        anchor: iced::Rectangle::new(iced::Point::new(1138.0, 338.0), iced::Size::new(50.0, 16.0)),
    });
    common::load_fixture_images(&app, &mut local);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_tags_card", &image, DEFAULT_TOLERANCE);
}

/// Community settings → Tag of Forked as its owner: the text FRKD with its count, the badge
/// 🍴, the invite "forked" and the preview chip.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn guild_settings_tag_matches_golden() {
    use flaxative_core::admin::{AdminAction, SettingsTabRef, guild::GuildTab};
    let mut app = serveradmin_guild_settings(SERVERADMIN_READY, false);
    app.session.guild_tags = true;
    forked_tag(&mut app);
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(GuildTab::Tag))),
    );
    serveradmin_invites(&mut app);
    let local = tags_local(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("guild_settings_tag", &image, DEFAULT_TOLERANCE);
}

/// Settings → My Profile scrolled to its end: "Community tag" with "None" and Forked's row
/// (its icon, name and FRKD chip), Forked's checked: the user wears it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn settings_profile_community_tag_matches_golden() {
    use iced::{Event, Point, mouse};
    let mut app = tags_scene_app();
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let local = tags_local(&app);
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu();
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -3000.0 },
    });
    offscreen.event(view(&app, &local), SIZE, Point::new(800.0, 400.0), &wheel);
    let image = offscreen.render_at(view(&app, &local), SIZE, mouse::Cursor::Unavailable);
    assert_matches_golden("settings_profile_community_tag", &image, DEFAULT_TOLERANCE);
}

// ---- Voice messages: the plus menu row and the modal (sub-project 15, plan Task 11) ------

/// #general's plus menu, opened by its button (the composer's left end at 1280x720).
fn plus_menu_local(app: &App) -> Local {
    use flaxative_ui::screens::main::{self, composer, messages};
    let mut local = local_for(app);
    let _ = main::update(
        &mut local,
        main::Message::Messages(messages::Message::Composer(composer::Message::Plus(
            iced::Rectangle::new(iced::Point::new(36.0, 672.0), iced::Size::new(32.0, 32.0)),
        ))),
        app,
    );
    local
}

/// The plus menu of #general: "Upload file", then "Send voice message" with "Ctrl+Alt+V"
/// under it, then "Customize" (voice messages spec §5.3).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn plus_menu_voice_message_matches_golden() {
    let app = textchat_scenario();
    let local = plus_menu_local(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("plus_menu_voice_message", &image, DEFAULT_TOLERANCE);
}

/// The same where the user may send but not attach: "Upload file" gone, "Send voice
/// message" disabled with "You can't upload files in this channel." under it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn plus_menu_voice_message_no_attach_matches_golden() {
    let mut app = textchat_scenario();
    for record in app.guilds.by_id.values_mut() {
        for role in record.roles.values_mut() {
            role.permissions -= fluxer_proto::Permissions::ATTACH_FILES;
        }
    }
    let local = plus_menu_local(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "plus_menu_voice_message_no_attach",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// The voice message modal of #general, recording for `ms` with a speech-like live
/// waveform (one bar per 60 ms).
fn voice_modal_recording(ms: u64) -> App {
    use flaxative_core::chat::voice_note::{NoteId, VoiceNoteAction, VoiceNoteEvent};
    let mut app = textchat_scenario();
    user(
        &mut app,
        UserAction::VoiceNote(VoiceNoteAction::OpenModal {
            channel: TC_GENERAL,
        }),
    );
    app.apply(CoreEvent::VoiceNote(VoiceNoteEvent::Opened {
        session: NoteId(1),
    }));
    let meters = ms / 60;
    for n in 0..meters {
        #[allow(clippy::cast_precision_loss)]
        let amplitude =
            0.15 + 0.6 * ((n as f32 * 0.37).sin().abs() * (n as f32 * 0.11).cos().abs());
        app.apply(CoreEvent::VoiceNote(VoiceNoteEvent::Meter {
            session: NoteId(1),
            elapsed: (n + 1) * 60 * 48,
            amplitude,
        }));
    }
    app
}

/// The modal reviewing a 4.2 s recording with 600 speech-like peaks, the selection
/// `start_ms..end_ms`.
fn voice_modal_reviewing(start_ms: u64, end_ms: u64) -> App {
    use flaxative_core::chat::voice_note::{NoteId, VoiceNoteAction, VoiceNoteEvent};
    let mut app = voice_modal_recording(4_200);
    user(&mut app, UserAction::VoiceNote(VoiceNoteAction::Stop));
    #[allow(clippy::cast_precision_loss)]
    let peaks: Vec<f32> = (0..600)
        .map(|n| {
            let n = n as f32;
            (0.1 + 0.8 * ((n * 0.05).sin().abs() * (n * 0.013).cos().abs())).min(1.0)
        })
        .collect();
    app.apply(CoreEvent::VoiceNote(VoiceNoteEvent::Stopped {
        session: NoteId(1),
        total: 4_200 * 48,
        peaks,
    }));
    user(
        &mut app,
        UserAction::VoiceNote(VoiceNoteAction::SetSelection {
            start: start_ms * 48,
            end: end_ms * 48,
        }),
    );
    app
}

/// Recording for 12.3 s: "Recording", 0:12.3, the live bars (the newest 8 in the brand
/// colour), the hint, Cancel and Stop (`VoiceMessageComposerModal.tsx`).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_message_modal_recording_matches_golden() {
    let app = voice_modal_recording(12_300);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_message_modal_recording", &image, DEFAULT_TOLERANCE);
}

/// [`voice_message_modal_recording_matches_golden`] in Light.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_voice_message_modal_recording_matches_golden() {
    let app = voice_modal_recording(12_300);
    let local = local_for(&app);
    let image = render_light(&app, &local);
    assert_matches_golden(
        "light_voice_message_modal_recording",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// Reviewing, 0.40 s to 3.10 s selected: the trim waveform with its handles, "Selection:
/// 2.70s", "0.40s → 3.10s", Play, Re-record, the hint, Cancel and Send.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_message_modal_reviewing_matches_golden() {
    let app = voice_modal_reviewing(400, 3_100);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_message_modal_reviewing", &image, DEFAULT_TOLERANCE);
}

/// [`voice_message_modal_reviewing_matches_golden`] in Light.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_voice_message_modal_reviewing_matches_golden() {
    let app = voice_modal_reviewing(400, 3_100);
    let local = local_for(&app);
    let image = render_light(&app, &local);
    assert_matches_golden(
        "light_voice_message_modal_reviewing",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// A 0.3 s selection: "Selection must be at least 0.5s." and Send disabled.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_message_modal_too_short_matches_golden() {
    let app = voice_modal_reviewing(1_000, 1_300);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_message_modal_too_short", &image, DEFAULT_TOLERANCE);
}

/// The microphone could not be opened: the denied text and "Start recording".
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_message_modal_permission_matches_golden() {
    use flaxative_core::chat::voice_note::{NoteId, VoiceNoteAction, VoiceNoteEvent};
    let mut app = textchat_scenario();
    user(
        &mut app,
        UserAction::VoiceNote(VoiceNoteAction::OpenModal {
            channel: TC_GENERAL,
        }),
    );
    app.apply(CoreEvent::VoiceNote(VoiceNoteEvent::OpenFailed {
        session: NoteId(1),
    }));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_message_modal_permission", &image, DEFAULT_TOLERANCE);
}

/// Reviewing while #general's slowmode counts down: Send disabled, "Slowmode is active
/// (00:42)" beside it (spec §5.2).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_message_modal_slowmode_matches_golden() {
    let mut app = voice_modal_reviewing(400, 3_100);
    if let Some(channel) = app.channels.by_id.get_mut(&TC_GENERAL) {
        channel.rate_limit_per_user = Some(60);
    }
    app.chat.composer.slowmode.insert(TC_GENERAL, 42);
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_message_modal_slowmode", &image, DEFAULT_TOLERANCE);
}

// ---- Voice messages: "Muted while recording" (sub-project 15, plan Task 12) --------------

/// The call of `voice_panel_connected` while a voice message records in #general's voice
/// message modal: "Muted while recording" with the microphone-off icon under the connection
/// line; the user area's mute button shows the user's own choice (unmuted).
fn voice_panel_recording_scene() -> (App, Local) {
    use flaxative_core::chat::voice_note::{NoteId, VoiceNoteAction, VoiceNoteEvent};
    let (mut app, _) = voice_panel_connected_scene();
    user(&mut app, UserAction::SelectChannel(GENERAL));
    user(
        &mut app,
        UserAction::VoiceNote(VoiceNoteAction::OpenModal { channel: GENERAL }),
    );
    app.apply(CoreEvent::VoiceNote(VoiceNoteEvent::Opened {
        session: NoteId(1),
    }));
    let mut local = local_for(&app);
    local.sidebar.toggle_voice_details();
    (app, local)
}

/// See [`voice_panel_recording_scene`].
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_panel_muted_while_recording_matches_golden() {
    let (app, local) = voice_panel_recording_scene();
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden(
        "voice_panel_muted_while_recording",
        &image,
        DEFAULT_TOLERANCE,
    );
}

/// [`voice_panel_muted_while_recording_matches_golden`] in Light.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_voice_panel_muted_while_recording_matches_golden() {
    let (app, local) = voice_panel_recording_scene();
    let image = render_light(&app, &local);
    assert_matches_golden(
        "light_voice_panel_muted_while_recording",
        &image,
        DEFAULT_TOLERANCE,
    );
}

// ---- Voice messages: the player's bars (#635, plan Task 13) -------------------------------

/// The showcase's audio message made a voice message (flag 8192, a 4 s `.m4a` with a
/// waveform) and playing, the media player at `at`.
fn voice_message_playing(at: Duration) -> (App, Local) {
    let (mut app, local) = with_showcase(&[SHOWCASE_AUDIO]);
    let message_id = Snowflake(SHOWCASE_AUDIO);
    let channel = app.messages.by_channel.get_mut(&GENERAL).expect("#general");
    let record = channel
        .items
        .get_mut(&message_id)
        .expect("the audio message");
    record.message.flags |= 1 << 13;
    record.message.content = String::new();
    let attachment = &mut record.message.attachments[0];
    attachment.duration = Some(4.0);
    attachment.filename = "voice-message-1764806400000.m4a".to_owned();
    attachment.title = Some("voice-message-1764806400000.m4a".to_owned());
    attachment.content_type = Some("audio/mp4".to_owned());
    // 40 points of a speech-like envelope.
    let bytes: Vec<u8> = (0..40u32)
        .map(|n| u8::try_from((40 + (n * 37) % 200 + (n * 11) % 15).min(255)).unwrap_or(255))
        .collect();
    attachment.waveform = Some(base64_encode(&bytes));
    let attachment_id = attachment.id;
    app.apply(CoreEvent::User(UserAction::PlayAttachment {
        message_id,
        attachment_id,
    }));
    let player = app.chat.media.playing.as_ref().expect("playing").player;
    app.apply(CoreEvent::Media(flaxative_core::chat::MediaEvent::Opened {
        id: player,
        duration: Some(Duration::from_secs(4)),
        width: 0,
        height: 0,
        has_audio: true,
    }));
    app.apply(CoreEvent::Media(
        flaxative_core::chat::MediaEvent::Position {
            id: player,
            position: at,
        },
    ));
    (app, local)
}

/// Standard base64 (the scenes have no base64 crate of their own).
fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A voice message playing at 0:02 of 0:04 (#635): the 32 bars of its waveform, the first
/// half in the brand colour, the time left "0:02", the rate button.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_message_player_matches_golden() {
    let (app, local) = voice_message_playing(Duration::from_secs(2));
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_message_player", &image, DEFAULT_TOLERANCE);
}

/// [`voice_message_player_matches_golden`] in Light.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_voice_message_player_matches_golden() {
    let (app, local) = voice_message_playing(Duration::from_secs(2));
    let image = render_light(&app, &local);
    assert_matches_golden("light_voice_message_player", &image, DEFAULT_TOLERANCE);
}

/// The user's voice message whose upload failed: the pending message in the failed state
/// with "Try again" (spec §9.2).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn voice_message_failed_matches_golden() {
    use flaxative_core::chat::voice_note::{NoteId, VoiceNote, VoiceNoteEvent};
    let mut app = textchat_scenario();
    app.chat.voice_note.note = VoiceNote::Encoding {
        channel: TC_GENERAL,
        session: NoteId(1),
        range: (0, 3 * 48_000),
    };
    app.apply(CoreEvent::VoiceNote(VoiceNoteEvent::Encoded {
        session: NoteId(1),
        file: flaxative_core::chat::FileRef {
            id: 1,
            source: flaxative_core::chat::FileSource::Path(
                "/nonexistent/voice-message-1.m4a".into(),
            ),
            name: "voice-message-1764806400000.m4a".to_owned(),
            size: 48_213,
            content_type: "audio/mp4".to_owned(),
        },
        duration_s: 3.0,
        waveform: base64_encode(&[40, 120, 200, 255, 180, 90, 60, 140, 220, 160]),
    }));
    let nonce = app
        .chat
        .uploads
        .jobs
        .keys()
        .next()
        .expect("the voice message's job")
        .clone();
    app.apply(CoreEvent::Upload(
        flaxative_core::chat::UploadEvent::Failed {
            nonce,
            error: flaxative_core::CoreError::Network("refused".to_owned()),
        },
    ));
    let local = local_for(&app);
    let image = render(view(&app, &local), SIZE);
    assert_matches_golden("voice_message_failed", &image, DEFAULT_TOLERANCE);
}

/// A small community's member list in slots (member list ranges spec §5.1, §11): two hoisted
/// roles ("Moderators", the owner with the crown; "Helpers"), "Online" (a custom status, a
/// game alone, a plain row) and "Offline" (faded), each member row in a 44 px slot and each
/// header in a 32 px one, nothing between them. Built from row models; default avatars.
fn member_list_slots_groups() -> Vec<flaxative_ui::screens::main::MemberGroupModel> {
    use flaxative_ui::screens::main::{MemberGroupModel, MemberModel, member_list::GameBlock};
    let row = |i: u64, name: &str, status: fluxer_proto::UserStatus| MemberModel {
        user_id: Snowflake(1_554_260_000_000_000_000 + i),
        name: name.to_owned(),
        status,
        owner: false,
        role_color: None,
        bot: false,
        avatar: flaxative_core::Avatar::Default(flaxative_core::media_urls::default_avatar_index(
            Snowflake(1_554_260_000_000_000_000 + i),
        )),
        custom_status: None,
        game: None,
        cosmetics: None,
    };
    let online = fluxer_proto::UserStatus::Online;
    let offline = fluxer_proto::UserStatus::Offline;
    let group = |label: &str, members: Vec<MemberModel>| MemberGroupModel {
        label: label.to_owned(),
        count: members.len() as u64,
        members,
        icon: None,
    };
    let status = |text: &str| flaxative_core::presence::CustomStatusView {
        text: Some(text.to_owned()),
        emoji: None,
        expires_at: None,
    };
    let game = |name: &str| GameBlock {
        name: name.to_owned(),
        clock: None,
        since: None,
        icon: None,
        key: flaxative_core::games::groups::PlayKey::of(name, None),
    };
    vec![
        group(
            "Moderators",
            vec![
                MemberModel {
                    owner: true,
                    ..row(0, "Avery", online.clone())
                },
                MemberModel {
                    custom_status: Some(status("reviewing patches")),
                    ..row(1, "Blake", fluxer_proto::UserStatus::Idle)
                },
            ],
        ),
        group(
            "Helpers",
            vec![row(2, "Casey", fluxer_proto::UserStatus::Dnd)],
        ),
        group(
            "Online",
            vec![
                MemberModel {
                    custom_status: Some(status("heads down")),
                    ..row(3, "Devon", online.clone())
                },
                MemberModel {
                    game: Some(game("Example Quest")),
                    ..row(4, "Emery", online.clone())
                },
                row(5, "Finley", online),
            ],
        ),
        group(
            "Offline",
            vec![row(6, "Harper", offline.clone()), row(7, "Jordan", offline)],
        ),
    ]
}

/// [`member_list_slots_groups`]' list alone, 264 x 720, in `theme`.
fn render_member_list_slots(theme: flaxative_ui::theme::Theme) -> image::RgbaImage {
    use flaxative_ui::screens::main::member_list::{self, ListKind};
    let mut app = common::dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    user(&mut app, UserAction::SelectChannel(common::GENERAL));
    let local = local_for(&app);
    let groups = member_list_slots_groups();
    let list = member_list::view_groups(
        &app,
        &groups,
        ListKind::Community,
        &local.media,
        &local.fonts,
        &local.member_list,
        Some(common::GUILD),
        Some(common::GENERAL),
    );
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu().with_theme(theme);
    offscreen.render(list.map(UiMessage::Main), (264, 720))
}

/// A community's member list in 44 px slots, 32 px headers (member list ranges spec §5.1).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_slots_matches_golden() {
    let image = render_member_list_slots(flaxative_ui::theme::Theme::DARK);
    assert_matches_golden("member_list_slots", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_slots_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_slots_matches_golden() {
    let image = render_member_list_slots(flaxative_ui::theme::Theme::LIGHT);
    assert_matches_golden("light_member_list_slots", &image, DEFAULT_TOLERANCE);
}

/// A community row with a custom status and a game (member list ranges spec §5.2): grace's
/// row keeps one line, "heads down", and the 12 px muted controller glyph sits at its end;
/// the game and its clock are on the Activity card above the groups. The list alone.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_row_status_and_game_matches_golden() {
    let app = member_block_scene(
        "Example Quest",
        Some(PLAYED_OVER_AN_HOUR),
        Some("heads down"),
    );
    let local = local_for(&app);
    let image = render_member_list(&app, &local);
    assert_matches_golden("member_list_row_status_and_game", &image, DEFAULT_TOLERANCE);
}

/// Member list ranges 7 (#195): a header and eight placeholder rows in the member column,
/// as the list draws the rows it does not hold yet: a circle and two bars of seeded widths
/// in each 44 px slot (`MemberListSkeleton.tsx`; spec §3.6, §5.4).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_placeholders_matches_golden() {
    let image = render(
        member_list_placeholders_view(),
        MEMBER_LIST_PLACEHOLDERS_SIZE,
    );
    assert_matches_golden("member_list_placeholders", &image, DEFAULT_TOLERANCE);
}

/// `member_list_placeholders` in the light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_placeholders_matches_golden() {
    let mut offscreen =
        flaxative_ui::testing::Offscreen::wgpu().with_theme(flaxative_ui::theme::Theme::LIGHT);
    let image = offscreen.render(
        member_list_placeholders_view(),
        MEMBER_LIST_PLACEHOLDERS_SIZE,
    );
    assert_matches_golden("light_member_list_placeholders", &image, DEFAULT_TOLERANCE);
}

/// The member column's width and a header slot and eight member slots, with room under them.
const MEMBER_LIST_PLACEHOLDERS_SIZE: (u32, u32) = (264, 420);

/// The member column of `member_list_placeholders`: the "Online — 1,234" header in its 32 px
/// slot (`.groupHeader`), then list rows 1 to 8 as placeholders, drawn with the member list's
/// metrics.
fn member_list_placeholders_view() -> flaxative_ui::Element<'static, UiMessage> {
    use flaxative_ui::screens::main::member_list::{ROW_WIDTH, TEXT_LEFT};
    use flaxative_ui::theme::fonts::FONT_SANS_SEMIBOLD;
    use flaxative_ui::theme::{DARK, Theme, palette};
    use flaxative_ui::widgets::skeleton::{self, RowMetrics};
    use iced::widget::{Column, container, text};
    use iced::{Fill, Padding, Pixels};

    // `--member-list-item-padding-inline: 0.5rem`, the 2 rem avatar, and the content gap
    // between them and the text (`TEXT_LEFT`).
    let padding_x = 8.0;
    let avatar = 32.0;
    let metrics = RowMetrics {
        slot: 44.0,
        padding_x,
        avatar,
        gap: TEXT_LEFT - padding_x - avatar,
        name_line: 20.0,
        status_line: 14.0,
        width: ROW_WIDTH,
    };
    let header = container(
        text("Online — 1,234")
            .size(14.0)
            .line_height(Pixels(16.0))
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .width(Fill)
    .padding(Padding {
        top: 12.0,
        right: 8.0,
        bottom: 4.0,
        left: 8.0,
    });
    let rows = (1..=8u64).fold(Column::new().push(header), |rows, row| {
        rows.push(skeleton::member_row(row, metrics))
    });
    container(container(rows).padding(Padding {
        top: 0.0,
        right: 8.0,
        bottom: 8.0,
        left: 8.0,
    }))
    .width(DARK.layout.member_list_width)
    .height(Fill)
    .style(palette::container::secondary)
    .into()
}

/// Member list ranges 8 (#195): a community of 6,000 members as the virtual list draws it
/// (spec §11). Three hoisted roles and "Online" (Staff 29, Regulars 2,470, Moderators 41 (the
/// fixture's role), Online 460: 3,000 online, the 3,000 offline left out by the server's
/// threshold), so that
/// the "Moderators" header is row 2,501, in the window around row 2,500. Built here from
/// generated members ("Member 0001", default avatars), sent as the server sends them: one
/// `GUILD_MEMBER_LIST_UPDATE` with a `SYNC` op per 100 rows of `held` (inclusive ranges); the
/// members of rows 3, 8 and 15 play a game (the Activity section, rows 0–99).
const LARGE_STAFF: u64 = 1_554_245_932_155_928_901;
const LARGE_REGULARS: u64 = 1_554_245_932_155_928_902;
const LARGE_GROUPS: [(&str, u64); 4] = [
    ("1554245932155928901", 29),
    ("1554245932155928902", 2_470),
    ("1554245932155928576", 41),
    ("online", 460),
];
/// The member list ranges 8 scenes' window: the member list alone, 264 x 720.
const LARGE_LIST_SIZE: (u32, u32) = (264, 720);
const LARGE_FIRST: u64 = 1_554_280_000_000_000_000;

/// The item the server sends for `row` of `groups`: its group's, or a member's.
fn large_item(groups: &[(&str, u64)], row: u64) -> Value {
    let mut header = 0;
    let mut before = 0;
    for (id, count) in groups {
        if row == header {
            return json!({"group": {"id": id, "count": count}});
        }
        if row <= header + count {
            let k = before + row - header;
            let user_id = (LARGE_FIRST + k).to_string();
            let status = if *id == "offline" {
                "offline"
            } else {
                "online"
            };
            let activities = match row {
                3 => vec![
                    json!({"type": 0, "name": "Example Quest", "started_at": 1_763_141_000_000_i64}),
                ],
                8 => vec![
                    json!({"type": 0, "name": "Example Racer", "started_at": 1_763_138_000_000_i64}),
                ],
                15 => vec![
                    json!({"type": 0, "name": "Example Quest", "started_at": 1_763_139_500_000_i64}),
                ],
                _ => Vec::new(),
            };
            return json!({"member": {
                "user": {
                    "id": user_id, "username": format!("member{k:04}"), "discriminator": "0000",
                    "global_name": format!("Member {k:04}"), "avatar": null,
                    "bot": false, "system": false, "flags": 0,
                },
                "nick": null, "avatar": null, "roles": [],
                "joined_at": "2026-10-02T18:04:11.000Z", "mute": false, "deaf": false,
                "presence": {
                    "user": {"id": user_id}, "status": status, "custom_status": null,
                    "activities": activities,
                },
            }});
        }
        header += count + 1;
        before += count;
    }
    json!({})
}

/// "Forked" with #general open and the list of `groups`, the rows of `held` received, the
/// list scrolled to `at` (as [`large_viewport`]; `None`: the top). As the client gets them:
/// the list arrives, its viewport is reported to the core
/// (`member_list::report_shown`, `UserAction::MemberListViewport`) and the ranges settle
/// (`SETTLE_AFTER`), then the server's `SYNC` of `held` arrives; the core keeps only the rows
/// inside the ranges it asked for (member list ranges plan Task 2).
fn large_list_scene(groups: &[(&str, u64)], held: &[(u64, u64)], at: Option<(u64, f32)>) -> App {
    let mut app = common::app_with_history(Vec::new());
    status_clock(&mut app);
    for (id, name, position) in [(LARGE_STAFF, "Staff", 3), (LARGE_REGULARS, "Regulars", 2)] {
        let frame = json!({
            "op": 0,
            "t": "GUILD_ROLE_CREATE",
            "d": {
                "guild_id": common::GUILD.0.to_string(),
                "role": {
                    "id": id.to_string(), "name": name, "color": 3_447_003,
                    "position": position, "hoist_position": null, "permissions": "0",
                    "hoist": true, "mentionable": false, "icon": null, "unicode_emoji": null,
                },
            },
        });
        app.apply(CoreEvent::Gateway(common::dispatch(&frame.to_string())));
    }
    let total: u64 = groups.iter().map(|(_, count)| count).sum();
    let ops: Vec<Value> = held
        .iter()
        .flat_map(|&(start, end)| {
            (start..=end)
                .step_by(100)
                .map(move |from| (from, (from + 99).min(end)))
        })
        .map(|(start, end)| {
            let items: Vec<Value> = (start..=end).map(|row| large_item(groups, row)).collect();
            json!({"op": "SYNC", "range": [start, end], "items": items})
        })
        .collect();
    let frame = json!({
        "op": 0,
        "t": "GUILD_MEMBER_LIST_UPDATE",
        "d": {
            "guild_id": common::GUILD.0.to_string(),
            "id": common::GENERAL.0.to_string(),
            "channel_id": common::GENERAL.0.to_string(),
            "member_count": 6_000,
            "online_count": total,
            "groups": groups
                .iter()
                .map(|(id, count)| json!({"id": id, "count": count}))
                .collect::<Vec<_>>(),
            "ops": ops,
        },
    })
    .to_string();
    app.apply(CoreEvent::Gateway(common::dispatch(&frame)));
    report_large_viewport(&mut app, at);
    app.apply(CoreEvent::Gateway(common::dispatch(&frame)));
    app
}

/// Tells the core of `app` the viewport of its list scrolled to `at` ([`large_viewport`]) as
/// the shell does, and fires the settle timer: the ranges of that viewport are then desired.
fn report_large_viewport(app: &mut App, at: Option<(u64, f32)>) {
    use flaxative_ui::screens::main::{self, member_list};

    let mut state = member_list::State::default();
    state.scrolled(large_viewport(app, at));
    let model = main::model_with(app, &state);
    let Some(action) = member_list::report_shown(app, model.members.as_ref(), &mut state) else {
        panic!("the community's list reports its viewport");
    };
    let effects = app.apply(CoreEvent::User(action));
    for effect in effects {
        if let flaxative_core::Effect::Schedule { id, after } = effect
            && after == flaxative_core::member_list::SETTLE_AFTER
        {
            app.apply(CoreEvent::Timer(id));
        }
    }
}

/// The viewport of the member list of `app` scrolled so that `row`'s top is at `at` px from
/// the list's top (the last screen for a row past it; `None`: the top), in a list
/// [`LARGE_LIST_SIZE`] high.
fn large_viewport(
    app: &App,
    at: Option<(u64, f32)>,
) -> flaxative_ui::screens::main::member_list::MemberViewport {
    use flaxative_ui::screens::main::{self, member_list};

    let height = LARGE_LIST_SIZE.1 as f32;
    let Some((row, at)) = at else {
        return member_list::MemberViewport {
            offset_y: 0.0,
            height,
        };
    };
    let Some(main::Members::Community(list)) = main::model(app).members else {
        panic!("the community's member list");
    };
    let metrics = list.metrics(false);
    let offset = (metrics.row_top(row) - at)
        .min(metrics.content_height() - height)
        .max(0.0);
    member_list::MemberViewport {
        offset_y: offset,
        height,
    }
}

/// The scenes of the 6,000-member list (and the 1,500-member one) hold the rows they show,
/// without a GPU: each viewport's member rows are members, but for the rows the scene leaves
/// out on purpose (`_loading`: all of them; `_boundary`: from row 1,500), which are
/// placeholders.
#[test]
fn large_list_scenes_hold_the_rows_they_show() {
    use flaxative_ui::screens::main::{self, RowModel, member_list};

    let offline: [(&str, u64); 2] = [("online", 600), ("offline", 900)];
    /// A scene: its name, groups, held rows, where it is scrolled, and the first row it
    /// leaves out on purpose.
    type Scene<'a> = (
        &'a str,
        &'a [(&'a str, u64)],
        &'a [(u64, u64)],
        (u64, f32),
        u64,
    );
    let scenes: [Scene<'_>; 5] = [
        (
            "scrolled",
            &LARGE_GROUPS,
            &[(0, 99), (2_400, 2_599)],
            (2_501, 344.0),
            u64::MAX,
        ),
        ("loading", &LARGE_GROUPS, &[(0, 99)], (2_501, 344.0), 0),
        (
            "boundary",
            &LARGE_GROUPS,
            &[(0, 99), (1_400, 1_499)],
            (1_500, 344.0),
            1_500,
        ),
        (
            "end",
            &LARGE_GROUPS,
            &[(0, 99), (2_900, 3_003)],
            (3_003, 0.0),
            u64::MAX,
        ),
        (
            "offline",
            &offline,
            &[(0, 99), (500, 799)],
            (601, 200.0),
            u64::MAX,
        ),
    ];
    for (name, groups, held, at, held_below) in scenes {
        let app = large_list_scene(groups, held, Some(at));
        let mut state = member_list::State::default();
        let viewport = large_viewport(&app, Some(at));
        state.scrolled(viewport);
        let Some(main::Members::Community(list)) = main::model_with(&app, &state).members else {
            panic!("{name}: the community's member list");
        };
        let (first, last) = list.metrics(state.expansion()).visible(viewport);
        assert!(
            first > 99,
            "{name}: scrolled past the resident rows ({first})"
        );
        let mut members = 0;
        for row in first..=last {
            match list.row(row) {
                Some(RowModel::Header(_)) => {}
                Some(RowModel::Member(_)) if row < held_below => members += 1,
                Some(RowModel::Placeholder) if row >= held_below => {}
                other => panic!("{name}: row {row} is {other:?}"),
            }
        }
        if held_below > first {
            assert!(members > 0, "{name}: no member row in the viewport");
        }
    }
}

/// The member list of `app` alone in `theme`, scrolled so that `row`'s top is at `at` px
/// from the list's top (the last screen for a row past it; `None`: the top): the list's
/// scrollable moved by a wheel, the list's state told the viewport it reported.
fn render_large_list(
    app: &App,
    row: Option<(u64, f32)>,
    theme: flaxative_ui::theme::Theme,
) -> image::RgbaImage {
    use flaxative_ui::screens::main::{self, member_list};
    use iced::{Event, Point, mouse};

    let mut local = local_for(app);
    let view = |local: &Local| {
        let model = main::model_with(app, &local.member_list);
        let members = model
            .members
            .unwrap_or(main::Members::Community(main::MemberListModel::default()));
        member_list::view(
            app,
            &members,
            &local.media,
            &local.fonts,
            &local.member_list,
            Some(common::GUILD),
            Some(common::GENERAL),
        )
        .map(UiMessage::Main)
    };
    let mut offscreen = flaxative_ui::testing::Offscreen::wgpu().with_theme(theme);
    if row.is_some() {
        let member_list::MemberViewport {
            offset_y: offset,
            height,
        } = large_viewport(app, row);
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -offset },
        });
        let _ = offscreen.event(
            view(&local),
            LARGE_LIST_SIZE,
            Point::new(130.0, 360.0),
            &wheel,
        );
        local.member_list.scrolled(member_list::MemberViewport {
            offset_y: offset,
            height,
        });
    }
    offscreen.render_at(
        view(&local),
        LARGE_LIST_SIZE,
        iced::mouse::Cursor::Unavailable,
    )
}

/// The 6,000-member list at the top, rows 0–99 held: the Activity section (two games of
/// rows 0–99), "Staff — 29" and the start of "Regulars", and the scrollbar's small thumb.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_large_top_matches_golden() {
    let app = large_list_scene(&LARGE_GROUPS, &[(0, 99)], None);
    let image = render_large_list(&app, None, flaxative_ui::theme::Theme::DARK);
    assert_matches_golden("member_list_large_top", &image, DEFAULT_TOLERANCE);
}

/// [`member_list_large_top_matches_golden`] in the Light theme.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_member_list_large_top_matches_golden() {
    let app = large_list_scene(&LARGE_GROUPS, &[(0, 99)], None);
    let image = render_large_list(&app, None, flaxative_ui::theme::Theme::LIGHT);
    assert_matches_golden("light_member_list_large_top", &image, DEFAULT_TOLERANCE);
}

/// Scrolled to row 2,500, every row there held: "Moderators — 41" (row 2,501) in the middle
/// of the window, Regulars above it.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_large_scrolled_matches_golden() {
    let app = large_list_scene(
        &LARGE_GROUPS,
        &[(0, 99), (2_400, 2_599)],
        Some((2_501, 344.0)),
    );
    let image = render_large_list(&app, Some((2_501, 344.0)), flaxative_ui::theme::Theme::DARK);
    assert_matches_golden("member_list_large_scrolled", &image, DEFAULT_TOLERANCE);
}

/// The same place before its range arrived (rows 0–99 held only): placeholders, and the
/// "Moderators — 41" header, which is never one.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_large_loading_matches_golden() {
    let app = large_list_scene(&LARGE_GROUPS, &[(0, 99)], Some((2_501, 344.0)));
    let image = render_large_list(&app, Some((2_501, 344.0)), flaxative_ui::theme::Theme::DARK);
    assert_matches_golden("member_list_large_loading", &image, DEFAULT_TOLERANCE);
}

/// A page boundary: rows up to 1,499 held, placeholders from row 1,500 (in the middle of the
/// window).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_large_boundary_matches_golden() {
    let app = large_list_scene(
        &LARGE_GROUPS,
        &[(0, 99), (1_400, 1_499)],
        Some((1_500, 344.0)),
    );
    let image = render_large_list(&app, Some((1_500, 344.0)), flaxative_ui::theme::Theme::DARK);
    assert_matches_golden("member_list_large_boundary", &image, DEFAULT_TOLERANCE);
}

/// The end of the list: its last rows (row 3,003 the last) and the bottom padding.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_large_end_matches_golden() {
    let app = large_list_scene(
        &LARGE_GROUPS,
        &[(0, 99), (2_900, 3_003)],
        Some((3_003, 0.0)),
    );
    let image = render_large_list(&app, Some((3_003, 0.0)), flaxative_ui::theme::Theme::DARK);
    assert_matches_golden("member_list_large_end", &image, DEFAULT_TOLERANCE);
}

/// A community of 1,500 members, 600 online: "Offline — 900" (row 601) reached by scrolling,
/// its rows faded.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn member_list_large_offline_matches_golden() {
    let app = large_list_scene(
        &[("online", 600), ("offline", 900)],
        &[(0, 99), (500, 799)],
        Some((601, 200.0)),
    );
    let image = render_large_list(&app, Some((601, 200.0)), flaxative_ui::theme::Theme::DARK);
    assert_matches_golden("member_list_large_offline", &image, DEFAULT_TOLERANCE);
}

// Unread counts plan Task 14: the count tab in place of the rail's pill (spec §8, §11). The
// worlds are `common::unread_counts`'s; `tests/unread_count_tab.rs` reads the same rails.

/// The rail of a server that counts unread messages: "All Read" (nothing), "Three New" (3),
/// "Forty Two" (42), "Firehose" (99+), "Pings" (7, the mention badge 2), "Back Room" (one
/// channel not counted: the plain pill), the selected "Lounge" (its bar, no number) and the
/// muted "Hushed" (nothing).
fn rail_unread_counts() -> flaxative_core::ClientSnapshot {
    common::client_with(vec![common::unread_counts::rail_app(true)], 0)
}

/// The count tabs on the rail (unread counts spec §8, §11).
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_unread_counts_matches_golden() {
    assert_matches_golden(
        "rail_unread_counts",
        &render_client(&rail_unread_counts()),
        DEFAULT_TOLERANCE,
    );
}

/// [`rail_unread_counts_matches_golden`] in the Light theme: the same two tokens, so the tab
/// is dark on light.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn light_rail_unread_counts_matches_golden() {
    assert_matches_golden(
        "light_rail_unread_counts",
        &render_client_light(&rail_unread_counts()),
        DEFAULT_TOLERANCE,
    );
}

/// "Voice Night": the count tab (12), the mention badge (3) and the voice badge at once;
/// "Quiet", read, only the voice badge.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_unread_counts_voice_matches_golden() {
    let client = common::client_with(vec![common::unread_counts::voice_app()], 0);
    assert_matches_golden(
        "rail_unread_counts_voice",
        &render_client(&client),
        DEFAULT_TOLERANCE,
    );
}

/// Three accounts: `fluxer.example` with count tabs, `upstream.example` (no counts) with
/// plain pills, `third.example` collapsed, its DM button's plain pill.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn rail_unread_counts_accounts_matches_golden() {
    assert_matches_golden(
        "rail_unread_counts_accounts",
        &render_client(&common::unread_counts::accounts_client()),
        DEFAULT_TOLERANCE,
    );
}
