//! The voice part of the channel sidebar (Voice plan, Task 16): the participants under a
//! voice channel, their state icons and speaking rings, the grouped devices of one user and
//! what clicking does. The store is driven through `App::apply` with the fixtures; the
//! widgets run through iced's widget protocol (layout, events, draw) with the software
//! renderer: no window, no GPU.
//!
//! The rules that need no renderer are also unit tests of `voice_participants` and of the two
//! widgets, which run everywhere.

use flaxative_core::selectors::{VoiceParticipantRow, voice_channel_participants};
use flaxative_core::{App, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::voice_participants::{self, ParticipantModel};
use flaxative_ui::screens::main::{self, Message};
use flaxative_ui::widgets::avatar;
use flaxative_ui::widgets::speaking_ring;
use flaxative_ui::widgets::voice_state_icons::{StateIcon, Tone};
use fluxer_proto::Snowflake;
use iced::widget::container;
use iced::{Point, mouse};

mod common;
use common::{
    ADA, BOB, CHARLIE, GENERAL, GUILD, HANGOUT, app_with_history, voice_state, voice_update,
};

mod headless;

use headless::Harness;

const ADA_ID: Snowflake = Snowflake(ADA);
const BOB_ID: Snowflake = Snowflake(BOB);
const CHARLIE_ID: Snowflake = Snowflake(CHARLIE);

/// Nowhere near the sidebar.
const AWAY: Point = Point::new(880.0, 580.0);

/// Logged in as charlie, "Forked" selected, #general open.
fn app() -> App {
    app_with_history(Vec::new())
}

/// The participants shown under #Hangout.
fn participants(app: &App, local: &Local) -> Vec<ParticipantModel> {
    voice_participants::channel(app, HANGOUT, &local.sidebar.voice).participants
}

/// Clicks `button` on a grid of points over the channel sidebar (which starts right of the
/// 72 px guild rail and is 320 px wide) and returns every point with what it published,
/// except the user area's right-click.
/// Every click is on a frame no other click changed (`Harness::click_each`).
fn probe(
    harness: &mut Harness,
    app: &App,
    local: &Local,
    button: mouse::Button,
) -> Vec<(Point, Message)> {
    let mut hits = Vec::new();
    let model = main::model(app);
    let clicks = harness.click_each(
        || main::view(&model, &main::RailModel::solo(app), local, app),
        headless::grid((76u16..392).step_by(6), (4u16..600).step_by(8)),
        button,
    );
    for (at, published) in clicks {
        for message in published {
            // The user area's microphone and speaker buttons open the voice settings
            // on a right-click (Voice plan, Task 17); that is not the sidebar's. Avatars
            // report the pointer (they play while hovered), and so do channel rows (the
            // 220 ms hover preload, #1259), and participants (the profile preload, #218); that is
            // not a click.
            if message != Message::OpenVoiceSettings
                && !matches!(
                    message,
                    Message::Hover(_)
                        | Message::Unhover(_)
                        | Message::ChannelRowHover { .. }
                        | Message::HoverProfile { .. }
                )
            {
                hits.push((at, message));
            }
        }
    }
    hits
}

/// One click of `button` at `at` on the main screen of `app`.
fn click_at(
    harness: &mut Harness,
    app: &App,
    local: &Local,
    at: Point,
    button: mouse::Button,
) -> Vec<Message> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.click(&mut frame, at, button)
}

/// Draws the main screen of `app` with the cursor at `cursor`.
fn draw(harness: &mut Harness, app: &App, local: &Local, cursor: Point, name: &str) {
    let model = main::model(app);
    let frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.draw(&frame, cursor, name);
}

/// A row as the selector reports it, with nothing set.
fn row(user_id: Snowflake, connection_id: &str) -> VoiceParticipantRow {
    VoiceParticipantRow {
        user_id,
        connection_id: connection_id.to_owned(),
        display_name: format!("user {user_id}"),
        avatar: None,
        self_mute: false,
        self_deaf: false,
        server_mute: false,
        server_deaf: false,
        suppress: false,
        video: false,
        stream: false,
        is_mobile: false,
        speaking: false,
        devices: 1,
    }
}

#[test]
fn rows_show_state_icons() {
    let mut app = app();
    // Ada: muted herself, shares her screen.
    let mut ada = voice_state(ADA, "amber-kestrel");
    ada["self_mute"] = true.into();
    ada["self_stream"] = true.into();
    voice_update(&mut app, ada);
    // Bob: muted and deafened by a moderator, camera on.
    let mut bob = voice_state(BOB, "quiet-otter");
    bob["mute"] = true.into();
    bob["deaf"] = true.into();
    bob["self_video"] = true.into();
    voice_update(&mut app, bob);
    // Charlie: nothing to show.
    voice_update(&mut app, voice_state(CHARLIE, "plain-heron"));

    let local = Local::default();
    let shown: Vec<(Snowflake, Vec<StateIcon>)> = participants(&app, &local)
        .iter()
        .map(|participant| (participant.user_id, participant.icons.shown()))
        .collect();
    // In the selector's order: by display name.
    assert_eq!(
        voice_channel_participants(&app, HANGOUT)
            .iter()
            .map(|row| row.user_id)
            .collect::<Vec<_>>(),
        shown.iter().map(|(user, _)| *user).collect::<Vec<_>>()
    );
    let of = |user: Snowflake| {
        shown
            .iter()
            .find(|(id, _)| *id == user)
            .map(|(_, icons)| icons.clone())
            .expect("the user is listed")
    };
    assert_eq!(
        of(ADA_ID),
        [StateIcon::Microphone(Tone::Muted), StateIcon::Live]
    );
    assert_eq!(
        of(BOB_ID),
        [
            StateIcon::Camera,
            StateIcon::Microphone(Tone::GuildAction),
            StateIcon::Speaker(Tone::GuildAction),
        ]
    );
    assert_eq!(of(CHARLIE_ID), []);

    // Deafened by oneself: both icons, in the muted tone.
    let mut ada = voice_state(ADA, "amber-kestrel");
    ada["self_mute"] = true.into();
    ada["self_deaf"] = true.into();
    voice_update(&mut app, ada);
    // Not allowed to speak: the microphone in the moderation colour.
    let mut charlie = voice_state(CHARLIE, "plain-heron");
    charlie["suppress"] = true.into();
    voice_update(&mut app, charlie);
    let after = participants(&app, &local);
    let of = |user: Snowflake| {
        after
            .iter()
            .find(|participant| participant.user_id == user)
            .map(|participant| participant.icons.shown())
            .expect("the user is listed")
    };
    assert_eq!(
        of(ADA_ID),
        [
            StateIcon::Microphone(Tone::Muted),
            StateIcon::Speaker(Tone::Muted)
        ]
    );
    assert_eq!(of(CHARLIE_ID), [StateIcon::Microphone(Tone::GuildAction)]);

    // The rows draw, hovered or not.
    let mut harness = Harness::new();
    draw(&mut harness, &app, &local, AWAY, "voice_sidebar_icons");
    for y in [150u16, 170, 190, 210, 230, 250] {
        let cursor = Point::new(200.0, f32::from(y));
        draw(
            &mut harness,
            &app,
            &local,
            cursor,
            "voice_sidebar_icons_hovered",
        );
    }
}

#[test]
fn speaking_ring_follows_selector() {
    // The model takes `speaking` from the selector's row...
    let quiet = row(ADA_ID, "a");
    let speaking = VoiceParticipantRow {
        speaking: true,
        ..row(BOB_ID, "b")
    };
    // ...unless the row says the user cannot be heard (the original's
    // `resolveVoiceParticipantSpeaking`).
    let self_muted = VoiceParticipantRow {
        speaking: true,
        self_mute: true,
        ..row(CHARLIE_ID, "c")
    };
    let server_muted = VoiceParticipantRow {
        speaking: true,
        server_mute: true,
        ..row(Snowflake(4), "d")
    };
    let suppressed = VoiceParticipantRow {
        speaking: true,
        suppress: true,
        ..row(Snowflake(5), "e")
    };
    let models = voice_participants::participants(
        &[quiet, speaking, self_muted, server_muted, suppressed],
        None,
    );
    assert_eq!(
        models
            .iter()
            .map(|participant| participant.speaking)
            .collect::<Vec<_>>(),
        [false, true, false, false, false]
    );

    // Through the store: nobody speaks until the live room reports it (Voice plan, Task 8).
    let mut app = app();
    voice_update(&mut app, voice_state(ADA, "amber-kestrel"));
    let rows = voice_channel_participants(&app, HANGOUT);
    assert_eq!(rows.len(), 1);
    let local = Local::default();
    assert_eq!(participants(&app, &local)[0].speaking, rows[0].speaking);

    // The ring is `min(3px, 10 % of the avatar)` wide, around the avatar.
    assert!((speaking_ring::ring_width(24.0) - 2.4).abs() < 1e-6);
    assert!((speaking_ring::ring_width(28.0) - 2.8).abs() < 1e-6);
    assert!((speaking_ring::ring_width(40.0) - 3.0).abs() < 1e-6);

    // Drawn: a 24 px avatar at (40, 40); the ring is the 2.4 px outside of it.
    let mut harness = Harness::new();
    let mut ring_pixel = |speaking: bool| {
        let avatar = avatar::view::<()>(avatar::Source::Placeholder, 24.0, None);
        let frame = harness
            .frame(container(speaking_ring::speaking_ring(avatar, 24.0, speaking)).padding(40));
        let pixels = harness.draw(&frame, AWAY, if speaking { "ring_on" } else { "ring_off" });
        // One pixel left of the avatar, at half its height.
        headless::pixel(&pixels, 38, 52)
    };
    assert_eq!(
        ring_pixel(true),
        [0x22, 0xc5, 0x5e, 0xff],
        "the speaking colour"
    );
    assert_eq!(
        ring_pixel(false),
        [0, 0, 0, 0xff],
        "nothing around a quiet avatar"
    );
}

#[test]
fn click_joins_then_second_click_selects() {
    let mut app = app();
    let local = Local::default();
    let mut harness = Harness::new();

    // Not in the channel: a click joins it.
    let hits = probe(&mut harness, &app, &local, mouse::Button::Left);
    let join = Message::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    };
    let (at, _) = hits
        .iter()
        .find(|(_, message)| *message == join)
        .expect("a click on the voice channel joins it");
    assert!(
        !hits.contains(&(*at, Message::SelectChannel(HANGOUT))),
        "the first click does not open the channel"
    );
    // Text channels are opened, as before.
    assert!(
        hits.iter()
            .any(|(_, message)| *message == Message::SelectChannel(GENERAL))
    );
    assert!(matches!(
        join.clone().into_action(),
        Some(UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        })
    ));

    // In the channel from another device only: this client is not, so a click joins
    // (#111).
    voice_update(&mut app, voice_state(CHARLIE, "plain-heron"));
    assert_eq!(
        click_at(&mut harness, &app, &local, *at, mouse::Button::Left),
        std::slice::from_ref(&join)
    );

    // Somebody else being there does not make it "connected".
    voice_update(&mut app, voice_state(ADA, "amber-kestrel"));
    assert_eq!(
        click_at(&mut harness, &app, &local, *at, mouse::Button::Left),
        [join]
    );

    // This client's own connection is in the channel: the same click opens it.
    let app = joined_hangout();
    assert!(voice_participants::client_in(&app, HANGOUT));
    assert_eq!(
        click_at(&mut harness, &app, &local, *at, mouse::Button::Left),
        [Message::SelectChannel(HANGOUT)]
    );
}

/// `.participantRowCurrentConnection` (#111): the row of this client's own connection, not
/// the user's other devices.
#[test]
fn the_own_connection_is_marked() {
    let mut app = joined_hangout();
    let local = Local::default();
    let charlie = |app: &App| {
        participants(app, &local)
            .into_iter()
            .find(|participant| participant.user_id == Snowflake(CHARLIE))
            .expect("charlie is in #Hangout")
    };
    let row = charlie(&app);
    assert_eq!(row.devices.len(), 1);
    assert!(row.devices[0].current, "this client's connection");
    // A second device of the same user: only this client's device is marked.
    voice_update(&mut app, voice_state(CHARLIE, "plain-heron"));
    let row = charlie(&app);
    let current: Vec<(&str, bool)> = row
        .devices
        .iter()
        .map(|device| (device.connection_id.as_str(), device.current))
        .collect();
    assert_eq!(
        current,
        [("amber-kestrel", true), ("plain-heron", false)],
        "{current:?}"
    );
    // Nobody else's row is.
    voice_update(&mut app, voice_state(ADA, "quiet-otter"));
    let ada = participants(&app, &local)
        .into_iter()
        .find(|participant| participant.user_id == ADA_ID)
        .expect("ada");
    assert!(ada.devices.iter().all(|device| !device.current));
}

#[test]
fn grouped_devices_expand() {
    let mut app = app();
    let mut local = Local::default();
    let mut harness = Harness::new();

    // Ada from a desktop and a phone, Bob from one device.
    voice_update(&mut app, voice_state(ADA, "amber-kestrel"));
    let mut phone = voice_state(ADA, "brisk-marten");
    phone["is_mobile"] = true.into();
    phone["self_mute"] = true.into();
    voice_update(&mut app, phone);
    voice_update(&mut app, voice_state(BOB, "quiet-otter"));

    let listed = participants(&app, &local);
    assert_eq!(listed.len(), 2, "one row per user");
    let ada = listed
        .iter()
        .find(|participant| participant.user_id == ADA_ID)
        .expect("ada is listed");
    assert!(!ada.expanded);
    assert_eq!(
        ada.devices
            .iter()
            .map(|device| (device.connection_id.as_str(), device.mobile))
            .collect::<Vec<_>>(),
        [("amber-kestrel", false), ("brisk-marten", true)]
    );
    // Only one of her devices is muted, so she is not shown as muted.
    assert_eq!(ada.icons.shown(), []);
    assert_eq!(
        ada.devices[1].icons.shown(),
        [StateIcon::Microphone(Tone::Muted)]
    );

    // A right-click asks for the participant menu where the cursor is: for the user as a
    // whole on the group's row, for the one connection on a single user's row.
    let menus = |hits: &[(Point, Message)]| {
        let mut menus: Vec<(Snowflake, Option<String>)> = Vec::new();
        for (at, message) in hits {
            if let Message::OpenParticipantMenu {
                user_id,
                connection_id,
                position,
            } = message
            {
                assert_eq!(position, at, "the menu opens at the cursor");
                if !menus.contains(&(*user_id, connection_id.clone())) {
                    menus.push((*user_id, connection_id.clone()));
                }
            }
        }
        menus.sort();
        menus
    };
    let collapsed = probe(&mut harness, &app, &local, mouse::Button::Right);
    assert_eq!(
        menus(&collapsed),
        [(ADA_ID, None), (BOB_ID, Some("quiet-otter".to_owned())),]
    );
    assert!(
        collapsed
            .iter()
            .all(|(_, message)| message.clone().into_action().is_none()),
        "the menu is view state; the store is not told"
    );

    // The "(2)" beside her name shows her devices.
    let toggle = Message::ToggleDevices {
        channel_id: HANGOUT,
        user_id: ADA_ID,
    };
    let hits = probe(&mut harness, &app, &local, mouse::Button::Left);
    assert!(
        hits.iter().any(|(_, message)| *message == toggle),
        "the device count is a button"
    );
    assert_eq!(
        main::update(&mut local, toggle.clone(), &app).len(),
        0,
        "expanding is view-local"
    );
    let listed = participants(&app, &local);
    assert!(listed.iter().any(|p| p.user_id == ADA_ID && p.expanded));
    assert!(listed.iter().all(|p| p.user_id == ADA_ID || !p.expanded));

    // Expanded: one more row per device, each with its own menu.
    let expanded = probe(&mut harness, &app, &local, mouse::Button::Right);
    assert_eq!(
        menus(&expanded),
        [
            (ADA_ID, None),
            (ADA_ID, Some("amber-kestrel".to_owned())),
            (ADA_ID, Some("brisk-marten".to_owned())),
            (BOB_ID, Some("quiet-otter".to_owned())),
        ]
    );
    draw(&mut harness, &app, &local, AWAY, "voice_sidebar_devices");

    // And back.
    assert_eq!(main::update(&mut local, toggle, &app).len(), 0);
    assert!(participants(&app, &local).iter().all(|p| !p.expanded));
}

#[test]
fn collapsed_category_shows_who_is_in_its_voice_channels() {
    let mut app = app();
    let mut local = Local::default();
    let mut harness = Harness::new();
    voice_update(&mut app, voice_state(ADA, "amber-kestrel"));
    voice_update(&mut app, voice_state(ADA, "brisk-marten"));
    voice_update(&mut app, voice_state(BOB, "quiet-otter"));

    // One avatar per user, however many devices.
    let stack = voice_participants::stack(&app, &[HANGOUT]);
    assert_eq!(stack.avatars.len(), 2);
    assert_eq!(stack.remaining, 0);

    // Several voice channels: their users sorted together by name, not channel by channel
    // (#111). Bob in #Hangout, Ada in another voice channel listed after it.
    let mut pooled = self::app();
    let other = Snowflake(1_554_245_927_860_961_299);
    voice_update(&mut pooled, voice_state(BOB, "quiet-otter"));
    voice_update(&mut pooled, {
        let mut elsewhere = voice_state(ADA, "amber-kestrel");
        elsewhere["channel_id"] = other.to_string().into();
        elsewhere
    });
    let names = |ids: &[Snowflake]| -> Vec<String> {
        ids.iter()
            .flat_map(|channel| voice_channel_participants(&pooled, *channel))
            .map(|row| row.display_name)
            .collect()
    };
    assert_eq!(names(&[HANGOUT, other]).len(), 2, "both are in a channel");
    let order: Vec<Snowflake> = voice_participants::stack(&pooled, &[HANGOUT, other])
        .avatars
        .iter()
        .map(|avatar| avatar.user_id)
        .collect();
    assert_eq!(order, [ADA_ID, BOB_ID], "{:?}", names(&[HANGOUT, other]));

    // Clicking the category collapses it (in the store since Daily use 17): its rows go, the
    // avatars of the people in its voice channels stay.
    let hits = probe(&mut harness, &app, &local, mouse::Button::Left);
    let toggle = hits
        .iter()
        .find_map(|(_, message)| match message {
            Message::ToggleCategory(_) => Some(message.clone()),
            _ => None,
        })
        .expect("a category row is a button");
    for action in main::update(&mut local, toggle.clone(), &app) {
        app.apply(flaxative_core::CoreEvent::User(action));
    }

    let hits = probe(&mut harness, &app, &local, mouse::Button::Left);
    assert!(
        hits.iter()
            .all(|(_, message)| !matches!(message, Message::JoinVoice { .. })),
        "the voice channel of a collapsed category is hidden"
    );
    assert!(
        hits.iter()
            .any(|(_, message)| *message == Message::SelectChannel(GENERAL)),
        "the open channel stays"
    );
    // (A right press on the category and channel rows opens their own menus, Daily use 29.)
    assert!(
        probe(&mut harness, &app, &local, mouse::Button::Right)
            .iter()
            .all(|(_, message)| !matches!(message, Message::OpenParticipantMenu { .. })),
        "no participant rows in a collapsed category"
    );
    draw(&mut harness, &app, &local, AWAY, "voice_sidebar_collapsed");

    // And expands again.
    for action in main::update(&mut local, toggle, &app) {
        app.apply(flaxative_core::CoreEvent::User(action));
    }
    let hits = probe(&mut harness, &app, &local, mouse::Button::Left);
    assert!(
        hits.iter()
            .any(|(_, message)| matches!(message, Message::JoinVoice { .. }))
    );
}

const EFFECT_SEND: &str = include_str!("../../../fixtures/gateway/voice_channel_effect_send.json");
const EFFECT_SEND_CUSTOM: &str =
    include_str!("../../../fixtures/gateway/voice_channel_effect_send_custom_emoji.json");

/// Charlie in #Hangout, with #general still open: joined, the server answered, the room is
/// up and the gateway reported the own voice state.
fn joined_hangout() -> App {
    use flaxative_core::CoreEvent;
    use flaxative_core::voice::VoiceEvent;

    let mut app = app();
    common::user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    app.apply(CoreEvent::Gateway(common::dispatch(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, "amber-kestrel"));
    app
}

/// `SoundboardEffectEmoji variant="inline"` (`VoiceParticipantItem.tsx:290`): the emoji
/// of the sound a participant just played after their name in the sidebar, with the
/// sound's name for a tooltip once the list is loaded; only on a one-device row, as in the
/// original (a group's head and its device rows have none). Its 16 px image is asked for.
#[test]
fn row_shows_the_emoji_of_a_sound_just_played() {
    use flaxative_core::media_urls::{CUSTOM_EMOJI_IMAGE_RUNG, custom_emoji, twemoji};
    use flaxative_core::{ApiResult, CoreEvent};
    use flaxative_ui::widgets::emoji::EmojiRef;
    use fluxer_proto::SoundboardSound;

    let mut app = joined_hangout();
    voice_update(&mut app, voice_state(ADA, "brisk-marten"));
    voice_update(&mut app, voice_state(BOB, "quiet-otter"));
    let mut phone = voice_state(BOB, "calm-heron");
    phone["is_mobile"] = true.into();
    voice_update(&mut app, phone);
    // The guild's sounds are known: the effect has the sound's name.
    common::user(&mut app, UserAction::OpenSoundboard);
    let sounds: serde_json::Value = serde_json::from_str(include_str!(
        "../../../fixtures/rest/soundboard_sounds.json"
    ))
    .expect("the soundboard_sounds fixture");
    let sounds: Vec<SoundboardSound> =
        serde_json::from_value(sounds["items"].clone()).expect("sounds");
    app.apply(CoreEvent::Api(ApiResult::GuildSounds {
        guild_id: GUILD,
        sounds,
    }));
    let endpoints = match &app.session.auth {
        flaxative_core::Auth::LoggedIn { endpoints, .. } => endpoints.clone(),
        _ => panic!("logged in"),
    };

    let local = Local::default();
    let before = participants(&app, &local);
    assert!(before.iter().all(|row| row.effect.is_none()));

    app.apply(CoreEvent::Gateway(common::dispatch(EFFECT_SEND)));
    app.apply(CoreEvent::Gateway(common::dispatch(EFFECT_SEND_CUSTOM)));
    let rows = participants(&app, &local);
    let of = |user: Snowflake| rows.iter().find(|row| row.user_id == user).expect("a row");
    let ada = of(ADA_ID).effect.clone().expect("ada's airhorn");
    assert_eq!(ada.sound_name.as_deref(), Some("airhorn"));
    let emoji = ada.emoji.expect("an emoji");
    assert_eq!(emoji.emoji, EmojiRef::Unicode("📯".to_owned()));
    assert_eq!(emoji.url, twemoji(&endpoints, "📯"));
    // Relay plays from two devices: a group, which shows none.
    assert_eq!(of(BOB_ID).devices.len(), 2);
    assert_eq!(of(BOB_ID).effect, None);
    assert_eq!(of(CHARLIE_ID).effect, None);

    // Its 16 px image is asked for although the call view is not open; so is a custom
    // emoji's, at the small rung, for whoever plays it on one device.
    let (still, _) = main::media::wanted(&main::model(&app), &app, &local);
    assert!(
        still.contains(emoji.url.as_ref().expect("a url")),
        "{still:?}"
    );
    let custom = custom_emoji(
        &endpoints,
        Snowflake(1_554_250_000_000_000_777),
        false,
        CUSTOM_EMOJI_IMAGE_RUNG,
    )
    .expect("a url");
    let mut d = common::dispatch(EFFECT_SEND_CUSTOM);
    if let fluxer_proto::GatewayEvent::VoiceChannelEffectSend(effect) = &mut d {
        effect.user_id = ADA_ID;
    }
    app.apply(CoreEvent::Gateway(d));
    let (still, _) = main::media::wanted(&main::model(&app), &app, &local);
    assert!(still.contains(&custom), "{still:?}");

    // Drawn: something appears right of ada's name, where the row was empty before.
    let mut harness = Harness::new();
    let mut loaded = Local::default();
    common::load_emoji_images(&app, &mut loaded);
    let model = main::model(&app);
    let frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &loaded,
        &app,
    ));
    let with = harness.draw(&frame, AWAY, "sidebar_effect");
    let quiet = joined_hangout();
    let mut quiet = quiet;
    voice_update(&mut quiet, voice_state(ADA, "brisk-marten"));
    voice_update(&mut quiet, voice_state(BOB, "quiet-otter"));
    let mut phone = voice_state(BOB, "calm-heron");
    phone["is_mobile"] = true.into();
    voice_update(&mut quiet, phone);
    let model = main::model(&quiet);
    let frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&quiet),
        &loaded,
        &quiet,
    ));
    let without = harness.draw(&frame, AWAY, "sidebar_no_effect");
    assert_ne!(with, without, "the sidebar draws the effect");
}

#[test]
fn participant_hover_and_profile_share_the_channel_edges() {
    let mut app = app();
    voice_update(&mut app, voice_state(ADA, "amber-kestrel"));
    let local = Local::default();
    let rows = participants(&app, &local);
    let ada = rows.iter().find(|p| p.user_id == ADA_ID).expect("Ada");
    let list = voice_participants::list(
        HANGOUT,
        Some(GUILD),
        std::slice::from_ref(ada),
        &local.media,
    )
    .expect("one participant");
    let mut harness = Harness::new();
    let mut frame = harness.frame(container(list).width(320));
    let (_, name) = harness
        .placed_texts(&mut frame)
        .into_iter()
        .find(|(text, _)| text == &ada.name)
        .expect("voice participant name");
    // The avatar still starts at 32 px and takes 24 px, then a 6 px gap.
    assert!((name.x - 62.0).abs() < 0.1, "{name:?}");

    let at = Point::new(12.0, 20.0);
    let idle = harness.draw(&frame, AWAY, "participant_idle");
    let entered = harness.event(&mut frame, at, &iced::Event::Mouse(mouse::Event::CursorMoved {
        position: at,
    }));
    assert!(entered.iter().any(|event| matches!(event,
        Message::HoverProfile { user_id: ADA_ID, hovered: true, .. }
    )));
    let hover = harness.draw(&frame, at, "participant_hover");
    for x in [5, 12, 308, 315] {
        assert_eq!(
            headless::pixel(&idle, x, 20) != headless::pixel(&hover, x, 20),
            (8..312).contains(&x),
            "hover at x={x}"
        );
    }
    let click = harness.click(&mut frame, at, mouse::Button::Left);
    assert!(click.iter().any(|event| matches!(event,
        Message::OpenProfile { user_id: ADA_ID, guild_id: Some(GUILD), bounds }
            if (bounds.x - 8.0).abs() < 0.1 && (bounds.width - 304.0).abs() < 0.1
    )), "{click:?}");
    let menu = harness.click(&mut frame, at, mouse::Button::Right);
    assert!(menu.iter().any(|event| matches!(event,
        Message::OpenParticipantMenu { user_id: ADA_ID, connection_id: Some(id), .. }
            if id == "amber-kestrel"
    )));
    let outside = harness.click(&mut frame, Point::new(5.0, 20.0), mouse::Button::Left);
    assert!(!outside.iter().any(|event| matches!(event, Message::OpenProfile { .. })));
}

#[test]
fn voice_row_inline_actions_are_permission_checked_and_do_not_join() {
    use flaxative_core::CoreEvent;
    use fluxer_proto::{GatewayEvent, Permissions};
    use main::VoiceChannelAction;
    let mut app = app();
    // Synthetic user-specific permission grant for the three actions.
    let mut voice = serde_json::to_value(&app.channels.by_id[&HANGOUT]).expect("channel");
    let grant = Permissions::VIEW_CHANNEL
        | Permissions::CONNECT
        | Permissions::SEND_MESSAGES
        | Permissions::CREATE_INSTANT_INVITE
        | Permissions::MANAGE_CHANNELS;
    voice["permission_overwrites"] = serde_json::json!([{"id":CHARLIE.to_string(),"type":1,"allow":grant.bits().to_string(),"deny":"0"}]);
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("CHANNEL_UPDATE", voice).expect("channel update"),
    ));
    let model = main::model(&app);
    let row = model
        .sidebar
        .sections
        .iter()
        .flat_map(|section| &section.channels)
        .find(|channel| channel.id == HANGOUT)
        .expect("voice row");
    let allowed = row.voice_actions.expect("voice actions");
    assert!(
        allowed.chat && allowed.invite && allowed.edit,
        "{allowed:?}"
    );
    let mut local = Local::default();
    local
        .media
        .hover(main::media::Hovered::VoiceChannel(HANGOUT));
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let center = harness
        .placed_texts(&mut frame)
        .into_iter()
        .find(|(text, _)| text == &row.name)
        .expect("voice row name")
        .1
        .center();
    drop(frame);
    let presses = harness.click_each(
        || main::view(&model, &main::RailModel::solo(&app), &local, &app),
        (310u16..392)
            .step_by(3)
            .map(|x| Point::new(f32::from(x), center.y)),
        mouse::Button::Left,
    );
    let mut seen = Vec::new();
    for (_, messages) in presses {
        for message in &messages {
            if let Message::VoiceChannelAction { channel_id, action } = message {
                assert_eq!(*channel_id, HANGOUT);
                assert!(!messages.iter().any(|m| matches!(
                    m,
                    Message::JoinVoice { .. } | Message::AskJoinVoice { .. }
                )));
                if !seen.contains(action) {
                    seen.push(*action);
                }
            }
        }
    }
    for action in [
        VoiceChannelAction::OpenChat,
        VoiceChannelAction::Invite,
        VoiceChannelAction::Edit,
    ] {
        assert!(seen.contains(&action), "missing {action:?}: {seen:?}");
    }
    let actions = main::update(
        &mut local,
        Message::VoiceChannelAction {
            channel_id: HANGOUT,
            action: VoiceChannelAction::OpenChat,
        },
        &app,
    );
    assert!(matches!(actions.as_slice(), [UserAction::SelectChannel(id)] if *id == HANGOUT));
    for action in actions {
        let _ = app.apply(CoreEvent::User(action));
    }
    assert!(
        app.voice.connection.target().is_none(),
        "opening text chat must not join voice"
    );
    assert_eq!(local.account.voice_chat_preview, Some(HANGOUT));
    assert!(local.call.server_voice_chat_open);
    local.account.messages.sync(&app);
    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    assert!(
        harness
            .placed_texts(&mut frame)
            .iter()
            .any(|(label, _)| label == "Join voice"),
        "the text pane stays beside the disconnected call stage"
    );
    assert!(harness.has_focusable(&mut frame, flaxative_ui::widgets::composer::EDITOR_ID));
    drop(frame);
    // Revoke the permissions while the row is open. The actual action must recheck,
    // not trust the old button model or perform a privileged action on stale input.
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.guild.owner_id = ADA_ID;
    for role in guild.roles.values_mut() {
        role.permissions = Permissions::VIEW_CHANNEL | Permissions::CONNECT;
    }
    let mut voice = serde_json::to_value(&app.channels.by_id[&HANGOUT]).expect("channel");
    let deny = Permissions::CREATE_INSTANT_INVITE
        | Permissions::MANAGE_CHANNELS
        | Permissions::UPDATE_RTC_REGION;
    voice["permission_overwrites"] = serde_json::json!([{"id":CHARLIE.to_string(),"type":1,"allow":grant.difference(deny).bits().to_string(),"deny":deny.bits().to_string()}]);
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("CHANNEL_UPDATE", voice).expect("channel update"),
    ));
    assert!(!flaxative_core::invites::can_invite(&app, HANGOUT));
    assert!(!flaxative_core::menus::can_edit_channel(&app, HANGOUT));
    for action in [VoiceChannelAction::Invite, VoiceChannelAction::Edit] {
        assert!(
            main::update(
                &mut local,
                Message::VoiceChannelAction {
                    channel_id: HANGOUT,
                    action
                },
                &app
            )
            .is_empty()
        );
    }
    // An unknown/stale voice row cannot open either privileged action.
    for action in [
        VoiceChannelAction::Invite,
        VoiceChannelAction::Edit,
        VoiceChannelAction::OpenChat,
    ] {
        assert!(
            main::update(
                &mut local,
                Message::VoiceChannelAction {
                    channel_id: Snowflake(1),
                    action
                },
                &app
            )
            .is_empty()
        );
    }
}
