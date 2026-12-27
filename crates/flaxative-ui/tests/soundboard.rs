//! The soundboard popout of the call's control bar (Voice plan, Task 19; Text chat 59):
//! search, the favourites row, a section per guild with three sounds per row, the star, the
//! preview button, guild icons and custom emoji, the live cooldown, the reason sounds cannot
//! be played, the sound menu with its edit dialog and delete confirmation, and the upload
//! dialog with its trimmer. The store is driven through
//! `App::apply` with the fixtures; the widgets run through iced's widget protocol with the
//! software renderer.

use std::time::Duration;

use flaxative_core::voice::{SoundBytes, SoundEmoji, SoundboardBlock, favourite_key};
use flaxative_core::{ApiRequest, ApiResult, App, CoreError, CoreEvent, Effect, UserAction};
use flaxative_ui::Local;
use flaxative_ui::files::{FileError, SoundFileReader, SoundOutline};
use flaxative_ui::images::Images;
use flaxative_ui::screens::main::soundboard::{
    self, Message, State, confirm, edit, picker, trimmer, upload,
};
use flaxative_ui::screens::main::{self, call};
use flaxative_ui::widgets::emoji::EmojiRef;
use fluxer_proto::{GatewayEvent, Snowflake, SoundboardSound};
use iced::widget::container;
use iced::{Point, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{
    CHARLIE, GUILD, HANGOUT, app_with_history, dispatch, user, voice_state, voice_update,
};
use headless::Harness;

const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
/// The guild of `fixtures/gateway/guild_create.json`.
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);
const MINE: &str = "amber-kestrel";

fn sound(guild: Snowflake, id: u64, name: &str, emoji: &str) -> SoundboardSound {
    serde_json::from_value(json!({
        "sound_id": id.to_string(),
        "guild_id": guild.to_string(),
        "name": name,
        "volume": 1.0,
        "emoji_id": null,
        "emoji_name": emoji,
        "user_id": CHARLIE.to_string(),
        "available": true,
        "duration_ms": 1200,
        "content_type": "audio/ogg",
        "url": format!("https://media.fluxer.test/soundboard-sounds/{}/{id}.ogg", guild.0),
    }))
    .expect("a sound")
}

/// Five sounds of "Forked", the guild of #Hangout.
fn forked_sounds() -> Vec<SoundboardSound> {
    [
        ("airhorn", "📯"),
        ("applause", "👏"),
        ("drumroll", "🥁"),
        ("sad trombone", "🎺"),
        ("tada", "🎉"),
    ]
    .into_iter()
    .zip(101..)
    .map(|((name, emoji), id)| sound(GUILD, id, name, emoji))
    .collect()
}

/// In #Hangout and looking at it, with the second guild available; the soundboard opened
/// and every list it asked for answered: Forked's five sounds, the second guild's two.
fn in_call() -> App {
    let mut app = app_with_history(Vec::new());
    app.apply(CoreEvent::Gateway(dispatch(GUILD_CREATE)));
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
    app.apply(CoreEvent::Voice(
        flaxative_core::voice::VoiceEvent::Connected,
    ));
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    user(&mut app, UserAction::OpenSoundboard);
    for (guild_id, sounds) in [
        (GUILD, forked_sounds()),
        (
            SECOND,
            vec![
                sound(SECOND, 201, "bonk", "🔨"),
                sound(SECOND, 202, "airplane", "✈"),
            ],
        ),
    ] {
        app.apply(CoreEvent::Api(ApiResult::GuildSounds { guild_id, sounds }));
    }
    app.apply(CoreEvent::Api(ApiResult::DefaultSounds(Vec::new())));
    app
}

fn names(section: &picker::SectionModel) -> Vec<String> {
    section
        .rows
        .iter()
        .flatten()
        .map(|tile| tile.name.clone())
        .collect()
}

/// Every message a click anywhere over the popout publishes, with where it was first hit
/// (scanning rows top to bottom, each row left to right).
fn click_scan(app: &App, state: &State) -> Vec<(Message, Point)> {
    let model = picker::model(app, state);
    let mut harness = Harness::new();
    // One frame for every click: a click changes no layout here.
    let images = Images::default();
    let mut frame =
        harness.frame(container(picker::view(&model, state, &images, Duration::ZERO)).padding(10));
    let mut hits: Vec<(Message, Point)> = Vec::new();
    for y in (0u16..470).step_by(6) {
        for x in (0u16..560).step_by(8) {
            let at = Point::new(f32::from(x), f32::from(y));
            for message in harness.click(&mut frame, at, mouse::Button::Left) {
                if !hits.iter().any(|(known, _)| *known == message) {
                    hits.push((message, at));
                }
            }
        }
    }
    hits
}

fn plays(hits: &[(Message, Point)]) -> Vec<(Snowflake, Point)> {
    hits.iter()
        .filter_map(|(message, at)| match message {
            Message::Play { sound_id, .. } => Some((*sound_id, *at)),
            _ => None,
        })
        .collect()
}

#[test]
fn three_per_row() {
    let app = in_call();
    let state = State::default();
    let model = picker::model(&app, &state);
    assert_eq!(picker::COLUMNS, 3);
    let forked = model
        .sections
        .iter()
        .find(|section| section.title == "Forked")
        .expect("the section of the current guild");
    let widths: Vec<usize> = forked.rows.iter().map(Vec::len).collect();
    assert_eq!(widths, [3, 2]);

    // Drawn: the first three tiles side by side, the fourth under the first.
    let hits = click_scan(&app, &state);
    let at = |id: u64| {
        plays(&hits)
            .into_iter()
            .find(|(sound, _)| *sound == Snowflake(id))
            .map(|(_, at)| at)
            .unwrap_or_else(|| panic!("sound {id} was not hit: {hits:?}"))
    };
    let (first, second, third, fourth) = (at(101), at(102), at(103), at(104));
    assert!((first.y - second.y).abs() < 1.0 && (first.y - third.y).abs() < 1.0);
    assert!(first.x < second.x && second.x < third.x);
    assert!(fourth.y > first.y + 20.0, "{first:?} {fourth:?}");
    assert!((fourth.x - first.x).abs() < 1.0);
}

#[test]
fn search_filters_across_guilds() {
    let app = in_call();
    let mut state = State::default();
    // Favourites (empty), Forked, the second guild (it has sounds and the owner may use
    // external ones), the defaults (empty): only sections with sounds or the current
    // guild's show.
    let titles = |state: &State| -> Vec<String> {
        picker::model(&app, state)
            .sections
            .iter()
            .map(|section| section.title.clone())
            .collect()
    };
    assert_eq!(titles(&state), ["Forked", "Second Guild"]);

    let told = soundboard::update(&mut state, Message::Search("AIR".to_owned()), &app);
    assert!(told.is_empty());
    let model = picker::model(&app, &state);
    let found: Vec<Vec<String>> = model.sections.iter().map(names).collect();
    assert_eq!(found, [vec!["airhorn"], vec!["airplane"]]);
    assert!(!model.empty_search);

    // By emoji too.
    soundboard::update(&mut state, Message::Search("🔨".to_owned()), &app);
    let model = picker::model(&app, &state);
    let found: Vec<Vec<String>> = model.sections.iter().map(names).collect();
    assert_eq!(found, [Vec::<String>::new(), vec!["bonk".to_owned()]]);

    // Nothing: the current guild's section stays, empty, and the empty search says so.
    soundboard::update(&mut state, Message::Search("zzz".to_owned()), &app);
    let model = picker::model(&app, &state);
    assert!(model.empty_search);
    assert_eq!(soundboard::NO_SOUNDS_FOUND, "No sounds match your search.");
}

#[test]
fn favourite_toggle_emits() {
    let mut app = in_call();
    let mut state = State::default();
    let key = favourite_key(Some(GUILD), Snowflake(102));

    // The star of "applause" is clicked.
    let hits = click_scan(&app, &state);
    assert!(
        hits.iter()
            .any(|(message, _)| *message == Message::ToggleFavourite(key.clone())),
        "{hits:?}"
    );
    let told = soundboard::update(&mut state, Message::ToggleFavourite(key.clone()), &app);
    assert_eq!(
        told.iter()
            .map(|action| format!("{action:?}"))
            .collect::<Vec<_>>(),
        [format!(
            "{:?}",
            UserAction::ToggleFavouriteSound(key.clone())
        )]
    );
    for action in told {
        user(&mut app, action);
    }

    // Starred: in the favourites row, and starred where it was.
    let model = picker::model(&app, &state);
    assert_eq!(model.sections[0].title, soundboard::FAVOURITES);
    assert_eq!(names(&model.sections[0]), ["applause"]);
    let tile = model.sections[1]
        .rows
        .iter()
        .flatten()
        .find(|tile| tile.name == "applause")
        .expect("applause");
    assert!(tile.favourite);

    // A sound plays from a click on it.
    let told = soundboard::update(
        &mut state,
        Message::Play {
            sound_id: Snowflake(101),
            source_guild_id: Some(GUILD),
        },
        &app,
    );
    let expected = UserAction::PlaySound {
        sound_id: Snowflake(101),
        source_guild_id: Some(GUILD),
    };
    assert_eq!(
        told.iter()
            .map(|action| format!("{action:?}"))
            .collect::<Vec<_>>(),
        [format!("{expected:?}")]
    );
}

#[test]
fn cooldown_disables_buttons() {
    let mut app = in_call();
    let effects = app.apply(CoreEvent::User(UserAction::PlaySound {
        sound_id: Snowflake(101),
        source_guild_id: Some(GUILD),
    }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::SendSound { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the sound is sent");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::RateLimited {
            retry_after: Duration::from_millis(2400),
        },
    });

    let state = State::default();
    let model = picker::model(&app, &state);
    assert!(model.disabled);
    assert_eq!(
        model.notice.as_deref(),
        Some("Slow down! You can play another sound in 3 seconds.")
    );
    assert!(
        model
            .sections
            .iter()
            .flatten_tiles()
            .all(|tile| tile.disabled)
    );
    assert_eq!(
        soundboard::block_notice(SoundboardBlock::Cooldown, Some(Duration::from_millis(900))),
        "Slow down! You can play another sound in 1 second."
    );

    // No tile plays; the stars still work.
    let hits = click_scan(&app, &state);
    assert!(plays(&hits).is_empty(), "{hits:?}");
    assert!(
        hits.iter()
            .any(|(message, _)| matches!(message, Message::ToggleFavourite(_)))
    );
}

#[test]
fn no_permission_shows_reason() {
    let mut app = in_call();
    // Somebody else owns Forked; the fixture's roles grant neither USE_SOUNDBOARD nor
    // CREATE_EXPRESSIONS.
    let record = app.guilds.by_id.get_mut(&GUILD).expect("Forked");
    record.guild.owner_id = Snowflake(common::ADA);

    let state = State::default();
    let model = picker::model(&app, &state);
    assert!(model.disabled);
    assert_eq!(
        model.notice.as_deref(),
        Some("You don't have permission to use the soundboard in this channel.")
    );
    assert!(!model.can_upload);
    assert!(plays(&click_scan(&app, &state)).is_empty());

    // Muted: "Unmute to play sounds."
    let mut muted = in_call();
    user(&mut muted, UserAction::ToggleSelfMute);
    assert_eq!(
        picker::model(&muted, &state).notice.as_deref(),
        Some("Unmute to play sounds.")
    );
}

#[test]
fn control_bar_button_opens_and_closes_the_popout() {
    let app = in_call();
    let mut local = Local::default();
    let told = main::update(
        &mut local,
        main::Message::Call(call::Message::OpenSoundboard),
        &app,
    );
    assert!(local.soundboard.open);
    assert_eq!(
        told.iter()
            .map(|action| format!("{action:?}"))
            .collect::<Vec<_>>(),
        ["OpenSoundboard"]
    );
    // Again: closed, nothing for the store.
    let told = main::update(
        &mut local,
        main::Message::Call(call::Message::OpenSoundboard),
        &app,
    );
    assert!(!local.soundboard.open && told.is_empty());
}

#[test]
fn upload_dialog_reads_the_file_then_uploads() {
    let app = in_call();
    let mut state = State::default();
    soundboard::update(&mut state, Message::OpenUpload, &app);
    let form = state.upload.as_ref().expect("the dialog");
    assert_eq!(form.guild_id, GUILD);
    assert_eq!(form.volume, 100);

    for message in [
        upload::Message::Dropped("/tmp/boing.ogg".into()),
        upload::Message::Name("boing".to_owned()),
        upload::Message::Volume(50),
        upload::Message::Emoji(edit::EmojiMessage::Pick(
            flaxative_core::voice::SoundEmoji::Unicode("🔔".to_owned()),
        )),
        upload::Message::Submit,
    ] {
        let told = soundboard::update(&mut state, Message::Upload(message), &app);
        assert!(told.is_empty());
    }
    // The shell is asked for the file; the dialog waits for it.
    let request = state.take_file_request().expect("a file request");
    assert_eq!(request.path, std::path::PathBuf::from("/tmp/boing.ogg"));
    assert_eq!(state.take_file_request(), None);

    let told = soundboard::update(
        &mut state,
        Message::Upload(request.answer(Ok(b"OggS\0\x02rest".to_vec().into()))),
        &app,
    );
    assert!(told.is_empty());
    // The file goes through the trimmer first; its selection is what is uploaded.
    let request = state
        .take_outline_request()
        .expect("the trimmer outlines the file");
    let trim = through_the_trimmer(&mut state, &app, request, Duration::from_secs(4));
    let bytes = wav();
    let told = soundboard::update(
        &mut state,
        Message::Upload(upload::Message::Trimmer(trim.answer(Ok(bytes.clone())))),
        &app,
    );
    let expected = UserAction::UploadSound {
        guild_id: GUILD,
        name: "boing".to_owned(),
        bytes,
        volume: 0.5,
        emoji: Some(flaxative_core::voice::SoundEmoji::Unicode("🔔".to_owned())),
    };
    assert_eq!(
        told.iter()
            .map(|action| format!("{action:?}"))
            .collect::<Vec<_>>(),
        [format!("{expected:?}")]
    );

    // A file that could not be read is said in the dialog, nothing is uploaded.
    soundboard::update(&mut state, Message::Upload(upload::Message::Submit), &app);
    let request = state.take_file_request().expect("asked again");
    let told = soundboard::update(
        &mut state,
        Message::Upload(request.answer(Err("No such file".to_owned()))),
        &app,
    );
    assert!(told.is_empty());
    assert_eq!(
        upload::model(state.upload.as_ref().expect("still open"), &app)
            .error
            .as_deref(),
        Some("No such file")
    );
}

#[test]
fn browse_opens_the_system_dialog_and_takes_the_picked_file() {
    let app = in_call();
    let mut state = State::default();
    soundboard::update(&mut state, Message::OpenUpload, &app);
    soundboard::update(&mut state, Message::Upload(upload::Message::Browse), &app);
    let request = state
        .take_pick_request()
        .expect("the open dialog is asked for");
    assert_eq!(state.take_pick_request(), None);

    // Cancelled: nothing changes.
    soundboard::update(&mut state, Message::Upload(request.answer(None)), &app);
    let form = state.upload.as_ref().expect("still open");
    assert!(form.path.is_empty() && form.name.is_empty());

    // Picked: as a dropped file, the path and (none typed yet) the name.
    soundboard::update(&mut state, Message::Upload(upload::Message::Browse), &app);
    let request = state.take_pick_request().expect("asked again");
    soundboard::update(
        &mut state,
        Message::Upload(request.answer(Some("/music/airhorn.mp3".into()))),
        &app,
    );
    let form = state.upload.as_ref().expect("still open");
    assert_eq!(form.path, "/music/airhorn.mp3");
    assert_eq!(form.name, "airhorn");

    // An answer for an earlier opening of the dialog is ignored.
    soundboard::update(&mut state, Message::Upload(upload::Message::Cancel), &app);
    soundboard::update(&mut state, Message::OpenUpload, &app);
    soundboard::update(
        &mut state,
        Message::Upload(request.answer(Some("/music/late.mp3".into()))),
        &app,
    );
    assert!(state.upload.as_ref().expect("open").path.is_empty());

    // Closing the dialog drops a request the shell has not taken yet.
    soundboard::update(&mut state, Message::Upload(upload::Message::Browse), &app);
    state.escape();
    assert_eq!(state.take_pick_request(), None);
}

#[test]
fn a_late_file_read_does_not_reach_a_reopened_dialog() {
    let app = in_call();
    let mut state = State::default();
    soundboard::update(&mut state, Message::OpenUpload, &app);
    for message in [
        upload::Message::Dropped("/tmp/old.ogg".into()),
        upload::Message::Submit,
    ] {
        soundboard::update(&mut state, Message::Upload(message), &app);
    }
    let stale = state.take_file_request().expect("a file request");

    // Cancelled while the file is read, then opened again for another sound.
    soundboard::update(&mut state, Message::Upload(upload::Message::Cancel), &app);
    soundboard::update(&mut state, Message::OpenUpload, &app);
    for message in [
        upload::Message::Dropped("/tmp/new.ogg".into()),
        upload::Message::Name("new".to_owned()),
        upload::Message::Submit,
    ] {
        soundboard::update(&mut state, Message::Upload(message), &app);
    }
    let fresh = state.take_file_request().expect("a file request");

    // The old file arrives first: the new dialog ignores it and keeps waiting.
    let told = soundboard::update(
        &mut state,
        Message::Upload(stale.answer(Ok(b"OggS old".to_vec().into()))),
        &app,
    );
    assert!(told.is_empty());
    let form = state.upload.as_ref().expect("still open");
    assert!(form.reading && !form.submitted);

    // Its own file goes to the trimmer, then is uploaded.
    let told = soundboard::update(
        &mut state,
        Message::Upload(fresh.answer(Ok(b"OggS new".to_vec().into()))),
        &app,
    );
    assert!(told.is_empty());
    let request = state
        .take_outline_request()
        .expect("the trimmer outlines the file");
    assert_eq!(request.bytes.as_ref(), b"OggS new");
    let trim = through_the_trimmer(&mut state, &app, request, Duration::from_secs(2));
    let bytes = wav();
    let told = soundboard::update(
        &mut state,
        Message::Upload(upload::Message::Trimmer(trim.answer(Ok(bytes.clone())))),
        &app,
    );
    assert!(matches!(
        told.as_slice(),
        [UserAction::UploadSound { name, bytes: sent, .. }] if name == "new" && *sent == bytes
    ));

    // A result for nothing pending is ignored too.
    let told = soundboard::update(
        &mut state,
        Message::Upload(fresh.answer(Ok(b"OggS again".to_vec().into()))),
        &app,
    );
    assert!(told.is_empty());
}

/// The tiles of every section.
trait FlattenTiles<'a> {
    fn flatten_tiles(self) -> impl Iterator<Item = &'a picker::TileModel>;
}

impl<'a, I: Iterator<Item = &'a picker::SectionModel>> FlattenTiles<'a> for I {
    fn flatten_tiles(self) -> impl Iterator<Item = &'a picker::TileModel> {
        self.flat_map(|section| section.rows.iter().flatten())
    }
}

#[test]
fn escape_closes_the_innermost_layer_first() {
    let app = in_call();
    let mut state = State::default();
    soundboard::toggle(&mut state);
    soundboard::update(
        &mut state,
        Message::OpenMenu {
            guild_id: Some(GUILD),
            sound_id: Snowflake(1),
        },
        &app,
    );
    soundboard::update(&mut state, Message::OpenUpload, &app);
    assert!(state.upload.is_some());

    // The upload dialog first (opening it closed the menu).
    state.escape();
    assert!(state.open && state.upload.is_none());

    soundboard::update(
        &mut state,
        Message::OpenMenu {
            guild_id: Some(GUILD),
            sound_id: Snowflake(1),
        },
        &app,
    );
    // Then the sound menu, then the popout.
    state.escape();
    assert!(state.open && state.menu.is_none());
    state.escape();
    assert!(!state.open);
}

/// A WAV file as the trimmer answers it.
fn wav() -> SoundBytes {
    b"RIFF\x24\0\0\0WAVEfmt trimmed".to_vec().into()
}

/// The outline of a sound of `duration`.
fn outline(duration: Duration) -> SoundOutline {
    SoundOutline {
        duration,
        channels: 2,
        peaks: (0..trimmer::BUCKETS)
            .map(|n| (n % 10) as f32 / 10.0)
            .collect(),
        truncated: false,
    }
}

/// Answers the upload dialog's trimmer with the outline of a sound of `duration` and uses
/// the whole selection it starts with: the trim it then asks for.
fn through_the_trimmer(
    state: &mut State,
    app: &App,
    request: trimmer::OutlineRequest,
    duration: Duration,
) -> trimmer::TrimRequest {
    let told = soundboard::update(
        state,
        Message::Upload(upload::Message::Trimmer(
            request.answer(Ok(outline(duration))),
        )),
        app,
    );
    assert!(told.is_empty());
    let told = soundboard::update(
        state,
        Message::Upload(upload::Message::Trimmer(trimmer::Message::Use)),
        app,
    );
    assert!(told.is_empty());
    let trim = state.take_trim_request().expect("the selection is trimmed");
    assert_eq!(
        trim.range,
        Duration::ZERO..duration.min(Duration::from_secs(30))
    );
    assert!(!trim.mono, "the soundboard keeps stereo");
    trim
}

fn debug(actions: &[UserAction]) -> Vec<String> {
    actions.iter().map(|action| format!("{action:?}")).collect()
}

/// The menu of `sound_id`, opened with a right-click.
fn open_menu(state: &mut State, app: &App, guild_id: Snowflake, sound_id: u64) {
    soundboard::update(
        state,
        Message::OpenMenu {
            guild_id: Some(guild_id),
            sound_id: Snowflake(sound_id),
        },
        app,
    );
}

/// Every message a click anywhere over the whole soundboard view (popout, menu, dialogs)
/// publishes.
fn click_scan_all(app: &App, state: &State) -> Vec<Message> {
    let images = Images::default();
    let mut harness = Harness::new();
    let popout = soundboard::view(app, state, &images, Duration::ZERO);
    let layers = match soundboard::dialog(app, state, &images, Duration::ZERO) {
        Some(dialog) => iced::widget::stack![popout, container(dialog).center(iced::Fill)]
            .width(iced::Fill)
            .height(iced::Fill)
            .into(),
        None => popout,
    };
    let mut frame = harness.frame(container(layers).width(800).height(700));
    let mut hits: Vec<Message> = Vec::new();
    for y in (0u16..700).step_by(6) {
        for x in (0u16..800).step_by(8) {
            let at = Point::new(f32::from(x), f32::from(y));
            for message in harness.click(&mut frame, at, mouse::Button::Left) {
                if !hits.contains(&message) {
                    hits.push(message);
                }
            }
        }
    }
    hits
}

#[test]
fn preview_button_on_available_tiles_only() {
    let mut app = in_call();
    let mut gone = sound(GUILD, 106, "gone", "👻");
    gone.available = false;
    let mut sounds = forked_sounds();
    sounds.push(gone);
    app.apply(CoreEvent::Api(ApiResult::GuildSounds {
        guild_id: GUILD,
        sounds,
    }));
    let state = State::default();
    let model = picker::model(&app, &state);
    let tiles: Vec<&picker::TileModel> = model.sections.iter().flatten_tiles().collect();
    assert!(
        tiles.iter().all(|tile| tile.preview == !tile.unavailable),
        "{tiles:?}"
    );
    assert_eq!(soundboard::preview_label("airhorn"), "Preview airhorn");

    // Drawn: each available tile's play button previews it; the unavailable one has none.
    let previews: Vec<Snowflake> = click_scan(&app, &state)
        .into_iter()
        .filter_map(|(message, _)| match message {
            Message::Preview { sound_id, .. } => Some(sound_id),
            _ => None,
        })
        .collect();
    for id in [101, 102, 103, 104, 105, 201, 202] {
        assert!(previews.contains(&Snowflake(id)), "{id}: {previews:?}");
    }
    assert!(!previews.contains(&Snowflake(106)));

    // A preview works while no sound can be sent (here: muted).
    user(&mut app, UserAction::ToggleSelfMute);
    let model = picker::model(&app, &state);
    assert!(model.disabled);
    assert!(
        model
            .sections
            .iter()
            .flatten_tiles()
            .any(|tile| tile.preview)
    );
}

#[test]
fn preview_sends_preview_sound_with_the_sound_volume() {
    let mut app = in_call();
    let mut quiet = sound(GUILD, 107, "quiet", "🤫");
    quiet.volume = 0.4;
    let mut sounds = forked_sounds();
    sounds.push(quiet);
    app.apply(CoreEvent::Api(ApiResult::GuildSounds {
        guild_id: GUILD,
        sounds,
    }));
    let mut state = State::default();
    let told = soundboard::update(
        &mut state,
        Message::Preview {
            guild_id: Some(GUILD),
            sound_id: Snowflake(107),
        },
        &app,
    );
    let expected = UserAction::PreviewSound {
        guild_id: Some(GUILD),
        sound_id: Snowflake(107),
        volume: Some(0.4),
    };
    assert_eq!(debug(&told), [format!("{expected:?}")]);
}

#[test]
fn guild_sections_ask_for_their_icons() {
    let mut app = in_call();
    let record = app.guilds.by_id.get_mut(&GUILD).expect("Forked");
    record.guild.icon = Some("0f1e2d3c".to_owned());
    let guild = record.guild.clone();
    app.guilds
        .by_id
        .get_mut(&SECOND)
        .expect("the second guild")
        .guild
        .icon = None;
    let mut state = State::default();
    soundboard::toggle(&mut state);

    let endpoints = endpoints(&app);
    let icon = flaxative_core::media_urls::guild_icon_url(&endpoints, &guild, 16).expect("an icon");
    let model = picker::model(&app, &state);
    let forked = model
        .sections
        .iter()
        .find(|section| section.title == "Forked")
        .expect("Forked");
    assert_eq!(
        forked.icon,
        picker::SectionIcon::Guild {
            url: Some(icon.clone()),
            acronym: "F".to_owned(),
        }
    );
    // Without an icon: the acronym.
    let second = model
        .sections
        .iter()
        .find(|section| section.title == "Second Guild")
        .expect("the second guild");
    assert_eq!(
        second.icon,
        picker::SectionIcon::Guild {
            url: None,
            acronym: "SG".to_owned(),
        }
    );

    assert!(soundboard::wanted(&app, &state).contains(&icon));
    // The main screen asks for it while the popout is open, and only then.
    let mut local = Local {
        soundboard: state.clone(),
        ..Local::default()
    };
    let (still, _) = main::media::wanted(&main::model(&app), &app, &local);
    assert!(still.contains(&icon));
    local.soundboard.close();
    let (still, _) = main::media::wanted(&main::model(&app), &app, &local);
    assert!(!still.contains(&icon));
}

/// The instance's endpoints the fixtures log in with.
fn endpoints(app: &App) -> fluxer_proto::Endpoints {
    match &app.session.auth {
        flaxative_core::Auth::LoggedIn { endpoints, .. } => endpoints.clone(),
        _ => panic!("logged in"),
    }
}

/// The custom emoji of Forked, as `GUILD_EMOJIS_UPDATE` gives them
/// (`fixtures/gateway/guild_emojis_update.json`).
const BLOBWAVE: Snowflake = Snowflake(1_539_982_384_693_272_577);
const PARTYPARROT: Snowflake = Snowflake(1_539_982_384_693_272_578);

fn with_forked_emoji(app: &mut App) {
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/guild_emojis_update.json"
    ))
    .expect("fixture frame");
    let mut data = frame["d"].clone();
    data["guild_id"] = json!(GUILD.to_string());
    let event = GatewayEvent::from_dispatch("GUILD_EMOJIS_UPDATE", data).expect("an emoji update");
    app.apply(CoreEvent::Gateway(event));
}

#[test]
fn custom_emoji_tiles_ask_for_their_images() {
    let mut app = in_call();
    with_forked_emoji(&mut app);
    let mut waving = sound(GUILD, 108, "wave", "");
    waving.emoji_id = Some(BLOBWAVE);
    waving.emoji_name = None;
    let mut sounds = forked_sounds();
    sounds.push(waving);
    app.apply(CoreEvent::Api(ApiResult::GuildSounds {
        guild_id: GUILD,
        sounds,
    }));
    let mut state = State::default();
    soundboard::toggle(&mut state);

    let model = picker::model(&app, &state);
    let tile = model
        .sections
        .iter()
        .flatten_tiles()
        .find(|tile| tile.name == "wave")
        .expect("the wave");
    let emoji = EmojiRef::Custom {
        id: BLOBWAVE,
        name: "blobwave".to_owned(),
        animated: false,
    };
    assert_eq!(tile.emoji, Some(emoji.clone()));
    let url =
        flaxative_ui::widgets::emoji::url(&emoji, &endpoints(&app), picker::EMOJI_SIZE, false)
            .expect("a custom emoji URL");
    assert!(
        url.path()
            .ends_with(&format!("/emojis/{}.webp", BLOBWAVE.0))
    );
    assert!(soundboard::wanted(&app, &state).contains(&url));
    // A Unicode emoji stays one.
    let airhorn = model
        .sections
        .iter()
        .flatten_tiles()
        .find(|tile| tile.name == "airhorn")
        .expect("the airhorn");
    assert_eq!(airhorn.emoji, Some(EmojiRef::Unicode("📯".to_owned())));

    // Closed: nothing is wanted.
    state.close();
    assert!(soundboard::wanted(&app, &state).is_empty());
}

#[test]
fn sound_menu_offers_edit_and_delete_for_other_guilds_when_allowed() {
    let mut app = in_call();
    // The second guild is the user's too: they may manage its sounds from Forked's call.
    let record = app.guilds.by_id.get_mut(&SECOND).expect("the second guild");
    record.guild.owner_id = Snowflake(CHARLIE);
    let mut state = State::default();
    open_menu(&mut state, &app, SECOND, 201);
    let menu = picker::model(&app, &state).menu.expect("the menu");
    assert!(menu.can_manage);
    assert_eq!(soundboard::EDIT_SOUND, "Edit sound");
    assert_eq!(soundboard::DELETE_SOUND, "Delete sound");

    let hits = click_scan_all(&app, &state);
    for wanted in [
        Message::ToggleFavourite(favourite_key(Some(SECOND), Snowflake(201))),
        Message::OpenEdit,
        Message::Delete,
    ] {
        assert!(hits.contains(&wanted), "{wanted:?} not in {hits:?}");
    }
}

#[test]
fn sound_menu_hides_edit_and_delete_without_permission() {
    let mut app = in_call();
    for guild in [GUILD, SECOND] {
        let record = app.guilds.by_id.get_mut(&guild).expect("a guild");
        record.guild.owner_id = Snowflake(common::ADA);
    }
    let mut state = State::default();
    open_menu(&mut state, &app, SECOND, 201);
    let menu = picker::model(&app, &state).menu.expect("the menu");
    assert!(!menu.can_manage);
    let hits = click_scan_all(&app, &state);
    assert!(!hits.contains(&Message::OpenEdit) && !hits.contains(&Message::Delete));
    assert!(
        hits.iter()
            .any(|message| matches!(message, Message::ToggleFavourite(_)))
    );
    // Asked for anyway: nothing.
    assert!(soundboard::update(&mut state, Message::OpenEdit, &app).is_empty());
    assert!(state.edit.is_none());
    open_menu(&mut state, &app, SECOND, 201);
    assert!(soundboard::update(&mut state, Message::Delete, &app).is_empty());
    assert!(state.confirm.is_none());
}

#[test]
fn delete_asks_for_confirmation_first() {
    let app = in_call();
    let mut state = State::default();
    open_menu(&mut state, &app, GUILD, 101);
    let told = soundboard::update(&mut state, Message::Delete, &app);
    assert!(told.is_empty());
    assert!(state.menu.is_none());
    let dialog = soundboard::confirm_model(&app, &state).expect("the confirmation");
    assert_eq!(
        dialog,
        confirm::Confirm {
            title: "Delete sound".to_owned(),
            body: "Delete airhorn? Members will no longer be able to play it.".to_owned(),
            confirm: "Delete".to_owned(),
            cancel: "Cancel".to_owned(),
            danger: true,
        }
    );
    let hits = click_scan_all(&app, &state);
    assert!(hits.contains(&Message::ConfirmDelete), "{hits:?}");
    assert!(hits.contains(&Message::CancelDelete), "{hits:?}");

    let told = soundboard::update(&mut state, Message::ConfirmDelete, &app);
    let expected = UserAction::DeleteSound {
        guild_id: GUILD,
        sound_id: Snowflake(101),
    };
    assert_eq!(debug(&told), [format!("{expected:?}")]);
    assert!(state.confirm.is_none());
}

#[test]
fn cancel_confirmation_sends_nothing() {
    let app = in_call();
    let mut state = State::default();
    open_menu(&mut state, &app, GUILD, 102);
    soundboard::update(&mut state, Message::Delete, &app);
    assert!(soundboard::update(&mut state, Message::CancelDelete, &app).is_empty());
    assert!(state.confirm.is_none());
    // Escape closes it too, before anything else.
    state.open = true;
    open_menu(&mut state, &app, GUILD, 102);
    soundboard::update(&mut state, Message::Delete, &app);
    state.escape();
    assert!(state.confirm.is_none() && state.open);
    assert!(soundboard::update(&mut state, Message::ConfirmDelete, &app).is_empty());
}

#[test]
fn cooldown_notice_follows_the_store() {
    let mut app = in_call();
    let effects = app.apply(CoreEvent::User(UserAction::PlaySound {
        sound_id: Snowflake(101),
        source_guild_id: Some(GUILD),
    }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::SendSound { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the sound is sent");
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::RateLimited {
            retry_after: Duration::from_millis(2400),
        },
    });
    let state = State::default();
    let notice = |app: &App| picker::model(app, &state).notice;
    assert_eq!(
        notice(&app).as_deref(),
        Some("Slow down! You can play another sound in 3 seconds.")
    );
    let tick = |effects: &[Effect], after: Duration| {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Schedule { id, after: at } if *at == after => Some(*id),
                _ => None,
            })
            .unwrap_or_else(|| panic!("a timer after {after:?}: {effects:?}"))
    };
    let first = tick(&effects, Duration::from_millis(400));
    let effects = app.apply(CoreEvent::Timer(first));
    assert_eq!(
        notice(&app).as_deref(),
        Some("Slow down! You can play another sound in 2 seconds.")
    );
    let second = tick(&effects, Duration::from_secs(1));
    app.apply(CoreEvent::Timer(second));
    assert_eq!(
        notice(&app).as_deref(),
        Some("Slow down! You can play another sound in 1 second.")
    );
}

/// The edit dialog of the airhorn, opened from its menu.
fn edit_airhorn(app: &App) -> State {
    let mut state = State::default();
    state.open = true;
    open_menu(&mut state, app, GUILD, 101);
    assert!(soundboard::update(&mut state, Message::OpenEdit, app).is_empty());
    assert!(state.menu.is_none());
    state
}

fn edit_msg(state: &mut State, app: &App, message: edit::Message) -> Vec<UserAction> {
    soundboard::update(state, Message::Edit(message), app)
}

#[test]
fn edit_dialog_prefills_and_sends_edit_sound() {
    let mut app = in_call();
    let mut state = edit_airhorn(&app);
    let form = state.edit.as_ref().expect("the edit dialog");
    assert_eq!(form.name, "airhorn");
    assert_eq!(form.volume, 100);
    assert_eq!(form.emoji.value, Some(SoundEmoji::Unicode("📯".to_owned())));
    assert_eq!(edit::TITLE, "Edit sound");

    // Preview uses the slider's volume.
    edit_msg(&mut state, &app, edit::Message::Volume(40));
    let told = edit_msg(&mut state, &app, edit::Message::Preview);
    let preview = UserAction::PreviewSound {
        guild_id: Some(GUILD),
        sound_id: Snowflake(101),
        volume: Some(0.4),
    };
    assert_eq!(debug(&told), [format!("{preview:?}")]);

    edit_msg(&mut state, &app, edit::Message::Name("air horn".to_owned()));
    let told = edit_msg(&mut state, &app, edit::Message::Save);
    let expected = UserAction::EditSound {
        guild_id: GUILD,
        sound_id: Snowflake(101),
        name: "air horn".to_owned(),
        volume: 0.4,
        emoji: Some(SoundEmoji::Unicode("📯".to_owned())),
    };
    assert_eq!(debug(&told), [format!("{expected:?}")]);
    for action in told {
        user(&mut app, action);
    }
    // Saving: the dialog waits.
    state.sync(&app);
    assert!(edit::model(state.edit.as_ref().expect("open"), &app).saving);

    // The server answers with the sound changed: the dialog closes.
    let mut updated = forked_sounds().remove(0);
    updated.name = "air horn".to_owned();
    updated.volume = 0.4;
    app.apply(CoreEvent::Api(ApiResult::SoundUpdated(Box::new(updated))));
    state.sync(&app);
    assert!(state.edit.is_none());

    // Nothing changed: closes without a word to the store.
    let mut state = edit_airhorn(&app);
    assert!(edit_msg(&mut state, &app, edit::Message::Save).is_empty());
    assert!(state.edit.is_none());
}

#[test]
fn edit_dialog_shows_the_original_failure() {
    let mut app = in_call();
    let mut state = edit_airhorn(&app);
    edit_msg(&mut state, &app, edit::Message::Name("fog horn".to_owned()));
    let effects = app.apply(CoreEvent::User(
        edit_msg(&mut state, &app, edit::Message::Save)
            .pop()
            .expect("an edit"),
    ));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::UpdateSound { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the update is sent");
    state.sync(&app);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    state.sync(&app);
    let model = edit::model(state.edit.as_ref().expect("still open"), &app);
    assert_eq!(
        model.failure,
        Some((
            "Couldn't save this sound",
            "Something went wrong while saving this sound. Try again in a moment."
        ))
    );
    assert!(!model.saving);
}

#[test]
fn edit_dialog_name_errors_match_the_original() {
    let app = in_call();
    let mut state = edit_airhorn(&app);
    for (name, error) in [
        ("", "Name is required"),
        ("a", "Name must be at least 2 characters"),
        (
            "a name that is far too long for it",
            "Name must be 32 characters or fewer",
        ),
    ] {
        edit_msg(&mut state, &app, edit::Message::Name(name.to_owned()));
        assert!(edit_msg(&mut state, &app, edit::Message::Save).is_empty());
        let form = state.edit.as_ref().expect("still open");
        assert_eq!(
            edit::model(form, &app).name_error.as_deref(),
            Some(error),
            "{name:?}"
        );
    }
    // Typing clears the error.
    edit_msg(&mut state, &app, edit::Message::Name("ok".to_owned()));
    let form = state.edit.as_ref().expect("still open");
    assert_eq!(edit::model(form, &app).name_error, None);
}

#[test]
fn emoji_picker_offers_guild_custom_emoji() {
    let mut app = in_call();
    with_forked_emoji(&mut app);
    let mut state = edit_airhorn(&app);
    edit_msg(
        &mut state,
        &app,
        edit::Message::Emoji(edit::EmojiMessage::Toggle),
    );
    let form = state.edit.as_ref().expect("open");
    let model = edit::model(form, &app);
    let choices = model.choices.expect("the picker is open");
    // The guild's own emoji first (newest first, as the picker), then Unicode ones.
    let firsts: Vec<SoundEmoji> = choices.iter().take(2).map(|c| c.emoji.clone()).collect();
    assert_eq!(
        firsts,
        [
            SoundEmoji::Custom(PARTYPARROT),
            SoundEmoji::Custom(BLOBWAVE)
        ]
    );
    assert!(
        choices
            .iter()
            .skip(2)
            .all(|choice| matches!(choice.emoji, SoundEmoji::Unicode(_)))
    );
    assert!(choices.len() > 10);
    // The grid's images are wanted while it is open.
    let wanted = soundboard::wanted(&app, &state);
    let url = flaxative_ui::widgets::emoji::url(
        &choices[1].display,
        &endpoints(&app),
        edit::CHOICE_SIZE,
        false,
    )
    .expect("a URL");
    assert!(wanted.contains(&url));

    // Typing searches; an emoji typed is offered as it is.
    edit_msg(
        &mut state,
        &app,
        edit::Message::Emoji(edit::EmojiMessage::Query("🔔".to_owned())),
    );
    let choices = edit::model(state.edit.as_ref().expect("open"), &app)
        .choices
        .expect("open");
    assert_eq!(choices[0].emoji, SoundEmoji::Unicode("🔔".to_owned()));
    edit_msg(
        &mut state,
        &app,
        edit::Message::Emoji(edit::EmojiMessage::Query("blob".to_owned())),
    );
    let choices = edit::model(state.edit.as_ref().expect("open"), &app)
        .choices
        .expect("open");
    assert_eq!(choices[0].emoji, SoundEmoji::Custom(BLOBWAVE));

    // Picking closes the grid and takes the emoji.
    edit_msg(
        &mut state,
        &app,
        edit::Message::Emoji(edit::EmojiMessage::Pick(SoundEmoji::Custom(BLOBWAVE))),
    );
    let form = state.edit.as_ref().expect("open");
    assert_eq!(form.emoji.value, Some(SoundEmoji::Custom(BLOBWAVE)));
    assert!(!form.emoji.open);
    let told = edit_msg(&mut state, &app, edit::Message::Save);
    assert!(matches!(
        told.as_slice(),
        [UserAction::EditSound { emoji: Some(SoundEmoji::Custom(id)), .. }] if *id == BLOBWAVE
    ));

    // The upload dialog has the same picker.
    let mut state = State::default();
    soundboard::update(&mut state, Message::OpenUpload, &app);
    soundboard::update(
        &mut state,
        Message::Upload(upload::Message::Emoji(edit::EmojiMessage::Toggle)),
        &app,
    );
    let form = state.upload.as_ref().expect("the upload dialog");
    let choices = edit::choices(&app, form.guild_id, &form.emoji.query);
    assert_eq!(choices[0].emoji, SoundEmoji::Custom(PARTYPARROT));
}

#[test]
fn remove_emoji_clears_it() {
    let app = in_call();
    let mut state = edit_airhorn(&app);
    let hits = click_scan_all(&app, &state);
    assert!(
        hits.contains(&Message::Edit(edit::Message::Emoji(
            edit::EmojiMessage::Remove
        ))),
        "{hits:?}"
    );
    edit_msg(
        &mut state,
        &app,
        edit::Message::Emoji(edit::EmojiMessage::Remove),
    );
    assert_eq!(state.edit.as_ref().expect("open").emoji.value, None);
    // Without an emoji there is nothing to remove.
    let hits = click_scan_all(&app, &state);
    assert!(!hits.contains(&Message::Edit(edit::Message::Emoji(
        edit::EmojiMessage::Remove
    ))));
    let told = edit_msg(&mut state, &app, edit::Message::Save);
    let expected = UserAction::EditSound {
        guild_id: GUILD,
        sound_id: Snowflake(101),
        name: "airhorn".to_owned(),
        volume: 1.0,
        emoji: None,
    };
    assert_eq!(debug(&told), [format!("{expected:?}")]);
}

#[test]
fn upload_goes_through_the_trimmer() {
    let app = in_call();
    let mut state = State::default();
    soundboard::update(&mut state, Message::OpenUpload, &app);
    for message in [
        upload::Message::Dropped("/tmp/long take.mp3".into()),
        upload::Message::Submit,
    ] {
        soundboard::update(&mut state, Message::Upload(message), &app);
    }
    let read = state.take_file_request().expect("the file is read");
    let told = soundboard::update(
        &mut state,
        Message::Upload(read.answer(Ok(b"ID3 a long take".to_vec().into()))),
        &app,
    );
    assert!(told.is_empty(), "nothing is uploaded before the trimmer");
    let request = state
        .take_outline_request()
        .expect("the trimmer outlines it");
    assert_eq!(request.bytes.as_ref(), b"ID3 a long take");
    assert_eq!(request.content_type.as_deref(), Some("audio/mpeg"));
    let form = state.upload.as_ref().expect("open");
    let trim = form.trimmer.as_ref().expect("the trimmer");
    let model = trimmer::model(trim, false);
    assert_eq!(model.title, "Trim sound");
    assert_eq!(model.help, None);
    assert_eq!(model.file_name, "long take.mp3");

    // A 45 s file: the selection starts as the first 30 s.
    let trim_request = through_the_trimmer(&mut state, &app, request, Duration::from_secs(45));
    assert_eq!(trim_request.content_type.as_deref(), Some("audio/mpeg"));
    let bytes = wav();
    let told = soundboard::update(
        &mut state,
        Message::Upload(upload::Message::Trimmer(
            trim_request.answer(Ok(bytes.clone())),
        )),
        &app,
    );
    assert!(matches!(
        told.as_slice(),
        [UserAction::UploadSound { name, bytes: sent, .. }] if name == "long take" && *sent == bytes
    ));
    let form = state.upload.as_ref().expect("open");
    assert!(form.trimmer.is_none() && form.submitted);

    // Cancelling the trimmer goes back to the dialog, nothing uploaded.
    soundboard::update(&mut state, Message::Upload(upload::Message::Submit), &app);
    let read = state.take_file_request().expect("read again");
    soundboard::update(
        &mut state,
        Message::Upload(read.answer(Ok(b"ID3 again".to_vec().into()))),
        &app,
    );
    let told = soundboard::update(
        &mut state,
        Message::Upload(upload::Message::Trimmer(trimmer::Message::Cancel)),
        &app,
    );
    assert!(told.is_empty());
    let form = state.upload.as_ref().expect("still open");
    assert!(form.trimmer.is_none() && !form.submitted);
}

/// A trimmer with `config` over a sound of `duration` whose outline has arrived.
fn trimmer_over(config: trimmer::Config, duration: Duration) -> trimmer::State {
    let (mut trim, request) = trimmer::State::new(
        config,
        "take.ogg".to_owned(),
        b"OggS take".to_vec().into(),
        Some("audio/ogg".to_owned()),
    );
    assert!(matches!(
        trimmer::update(&mut trim, request.answer(Ok(outline(duration)))),
        trimmer::Outcome::None
    ));
    trim
}

/// `seconds` (to the millisecond) as a duration.
fn secs(seconds: f64) -> Duration {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Duration::from_millis((seconds * 1000.0).round() as u64)
}

#[test]
fn trimmer_limits_selection_to_max_and_min() {
    assert_eq!(
        trimmer::ENTRANCE,
        trimmer::Config {
            title: "Trim entrance sound",
            max: Duration::from_millis(5200),
            max_bytes: 1024 * 1024,
            mono: true,
        }
    );
    assert_eq!(
        trimmer::SOUNDBOARD,
        trimmer::Config {
            title: "Trim sound",
            max: Duration::from_secs(30),
            max_bytes: 20 * 1024 * 1024,
            mono: false,
        }
    );

    let mut trim = trimmer_over(trimmer::ENTRANCE, secs(12.0));
    assert_eq!(
        trim.selection(),
        Duration::ZERO..Duration::from_millis(5200)
    );
    let model = trimmer::model(&trim, false);
    assert_eq!(
        model.help,
        Some(
            "Drag the handles to choose up to 5.2 seconds of audio. The selected region is what gets uploaded."
        )
    );
    assert_eq!(model.readout, "Selection: 5.20s (max 5.20s)");
    assert_eq!(model.range, "0.00s → 5.20s");
    assert_eq!(model.bars.len(), trimmer::BUCKETS);

    // The end cannot go further than the longest selection from the start...
    trimmer::update(&mut trim, trimmer::Message::MoveEnd(secs(10.0)));
    assert_eq!(
        trim.selection(),
        Duration::ZERO..Duration::from_millis(5200)
    );
    // ...nor past the sound, nor closer to the start than the shortest.
    trimmer::update(&mut trim, trimmer::Message::MoveStart(secs(4.0)));
    assert_eq!(trim.selection(), secs(4.0)..Duration::from_millis(5200));
    trimmer::update(&mut trim, trimmer::Message::MoveStart(secs(5.19)));
    assert_eq!(trim.selection(), secs(5.1)..Duration::from_millis(5200));
    trimmer::update(&mut trim, trimmer::Message::MoveEnd(secs(20.0)));
    assert_eq!(trim.selection(), secs(5.1)..secs(10.3));
    trimmer::update(&mut trim, trimmer::Message::MoveEnd(secs(1.0)));
    assert_eq!(trim.selection(), secs(5.1)..secs(5.2));
    // Dragging the start back keeps the longest selection.
    trimmer::update(&mut trim, trimmer::Message::MoveStart(Duration::ZERO));
    assert_eq!(trim.selection(), Duration::ZERO..secs(5.2));

    // A short sound: the whole of it.
    let trim = trimmer_over(trimmer::SOUNDBOARD, secs(3.5));
    assert_eq!(trim.selection(), Duration::ZERO..secs(3.5));
    // Shorter than the shortest selection: it cannot be used.
    let mut trim = trimmer_over(trimmer::ENTRANCE, Duration::from_millis(60));
    assert!(!trimmer::model(&trim, false).can_use);
    assert!(matches!(
        trimmer::update(&mut trim, trimmer::Message::Use),
        trimmer::Outcome::None
    ));
    assert_eq!(
        trimmer::model(&trim, false).error.as_deref(),
        Some("Selection must be at least 0.1 seconds.")
    );

    // Dragging with the pointer moves the nearer handle by as much as the pointer moved.
    let mut trim = trimmer_over(trimmer::ENTRANCE, secs(10.4));
    let x = |seconds: f64| (seconds / 10.4) as f32 * trimmer::WAVEFORM_WIDTH;
    trimmer::update(&mut trim, trimmer::Message::Pointer(x(5.0)));
    trimmer::update(&mut trim, trimmer::Message::Press);
    trimmer::update(&mut trim, trimmer::Message::Pointer(x(3.0)));
    trimmer::update(&mut trim, trimmer::Message::Release);
    let selection = trim.selection();
    assert_eq!(selection.start, Duration::ZERO);
    assert!(
        (selection.end.as_secs_f64() - 3.2).abs() < 0.05,
        "{selection:?}"
    );
}

#[test]
fn trimmer_play_selection_trims_then_previews() {
    let mut trim = trimmer_over(trimmer::SOUNDBOARD, secs(8.0));
    assert_eq!(trimmer::PLAY_SELECTION, "Play selection");
    let trimmer::Outcome::Trim(request) = trimmer::update(&mut trim, trimmer::Message::Play) else {
        panic!("the selection is trimmed first");
    };
    assert_eq!(request.range, Duration::ZERO..secs(8.0));
    let bytes = wav();
    let trimmer::Outcome::Action(action) =
        trimmer::update(&mut trim, request.answer(Ok(bytes.clone())))
    else {
        panic!("then previewed");
    };
    let expected = UserAction::PreviewLocalSound {
        bytes,
        content_type: "audio/wav".to_owned(),
        volume: 1.0,
    };
    assert_eq!(format!("{action:?}"), format!("{expected:?}"));
    assert!(trim.is_playing());
    // Playing (the store says a preview plays): the button stops it.
    let model = trimmer::model(&trim, true);
    assert!(model.playing);
    assert_eq!(trimmer::PAUSE, "Pause");
    let trimmer::Outcome::Action(action) = trimmer::update(&mut trim, trimmer::Message::Stop)
    else {
        panic!("stopped");
    };
    assert_eq!(format!("{action:?}"), "StopPreview");
    assert!(!trimmer::model(&trim, true).playing);
    // The preview ended by itself: the button plays again.
    let trimmer::Outcome::Trim(request) = trimmer::update(&mut trim, trimmer::Message::Play) else {
        panic!("trimmed");
    };
    trimmer::update(&mut trim, request.answer(Ok(wav())));
    assert!(!trimmer::model(&trim, false).playing);
}

#[test]
fn trimmer_over_size_shows_the_error() {
    let mut trim = trimmer_over(trimmer::ENTRANCE, secs(5.0));
    let trimmer::Outcome::Trim(request) = trimmer::update(&mut trim, trimmer::Message::Use) else {
        panic!("trimmed");
    };
    assert!(request.mono, "entrance sounds are mono");
    let big: SoundBytes = vec![0u8; 1024 * 1024 + 1].into();
    assert!(matches!(
        trimmer::update(&mut trim, request.answer(Ok(big))),
        trimmer::Outcome::None
    ));
    assert_eq!(
        trimmer::model(&trim, false).error.as_deref(),
        Some("Trimmed clip is over the 1MB size limit. Try a shorter selection.")
    );
    // Within the limit: done.
    let trimmer::Outcome::Trim(request) = trimmer::update(&mut trim, trimmer::Message::Use) else {
        panic!("trimmed");
    };
    let fits: SoundBytes = vec![0u8; 1024 * 1024].into();
    assert!(matches!(
        trimmer::update(&mut trim, request.answer(Ok(fits.clone()))),
        trimmer::Outcome::Done(done) if done == fits
    ));
    assert_eq!(trimmer::size_limit(20 * 1024 * 1024), "20MB");
}

#[test]
fn trimmer_decode_error_message() {
    let (mut trim, request) = trimmer::State::new(
        trimmer::SOUNDBOARD,
        "notes.txt".to_owned(),
        b"not a sound".to_vec().into(),
        None,
    );
    let model = trimmer::model(&trim, false);
    assert!(model.loading && !model.can_use);
    trimmer::update(&mut trim, request.answer(Err(FileError::Unsupported)));
    let model = trimmer::model(&trim, false);
    assert_eq!(
        model.error.as_deref(),
        Some("Could not decode this audio file.")
    );
    assert!(!model.loading && !model.can_use);
    assert!(matches!(
        trimmer::update(&mut trim, trimmer::Message::Use),
        trimmer::Outcome::None
    ));
    assert!(matches!(
        trimmer::update(&mut trim, trimmer::Message::Cancel),
        trimmer::Outcome::Cancel
    ));
    // An answer for another trimmer is ignored.
    let (mut other, _) = trimmer::State::new(
        trimmer::SOUNDBOARD,
        "x.ogg".to_owned(),
        b"OggS".to_vec().into(),
        None,
    );
    let (_, stale) = trimmer::State::new(
        trimmer::SOUNDBOARD,
        "y.ogg".to_owned(),
        b"OggS".to_vec().into(),
        None,
    );
    trimmer::update(&mut other, stale.answer(Ok(outline(secs(3.0)))));
    assert!(trimmer::model(&other, false).loading);
}

#[test]
fn default_reader_methods_are_unsupported() {
    struct ReadOnly;
    impl SoundFileReader for ReadOnly {
        fn read(
            &self,
            _path: std::path::PathBuf,
            _max_bytes: usize,
        ) -> iced::futures::future::BoxFuture<'static, Result<SoundBytes, FileError>> {
            Box::pin(async { Ok(SoundBytes::from(Vec::new())) })
        }
    }
    let reader = ReadOnly;
    let bytes: SoundBytes = b"OggS".to_vec().into();
    assert_eq!(
        iced::futures::executor::block_on(reader.outline(bytes.clone(), None)),
        Err(FileError::Unsupported)
    );
    assert_eq!(
        iced::futures::executor::block_on(reader.trim(
            bytes,
            Some("audio/ogg".to_owned()),
            Duration::ZERO..Duration::from_secs(1),
            true,
        )),
        Err(FileError::Unsupported)
    );
}

/// A soundboard dialog is drawn once (regression of #552's layers): the popout the call
/// view's control bar opened draws its delete confirm itself; the voice panel's layer of
/// the main screen adds none.
#[test]
fn a_dialog_of_the_call_view_popout_is_drawn_once() {
    use flaxative_ui::screens::main::soundboard::PendingDelete;
    let app = in_call();
    let mut local = Local::default();
    main::update(
        &mut local,
        main::Message::Call(call::Message::OpenSoundboard),
        &app,
    );
    local.soundboard.confirm = Some(PendingDelete {
        guild_id: GUILD,
        sound_id: Snowflake(101),
    });
    let model = main::model(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let texts = harness.texts(&mut frame);
    assert_eq!(
        texts
            .iter()
            .filter(|text| *text == confirm::DELETE_SOUND_TITLE)
            .count(),
        1,
        "{texts:?}"
    );
}

/// The upload dialog's trimmer in the main screen (the popout opened by `open`), over a
/// sound of 45 s whose outline has arrived (the selection is its first 30 s).
fn local_with_trimmer(app: &App, open: main::Message) -> Local {
    let mut local = Local::default();
    main::update(&mut local, open, app);
    let sb = main::Message::Soundboard;
    main::update(&mut local, sb(Message::OpenUpload), app);
    for message in [
        upload::Message::Dropped("/tmp/long take.mp3".into()),
        upload::Message::Submit,
    ] {
        main::update(&mut local, sb(Message::Upload(message)), app);
    }
    let read = local.soundboard.take_file_request().expect("read");
    main::update(
        &mut local,
        sb(Message::Upload(
            read.answer(Ok(b"ID3 long".to_vec().into())),
        )),
        app,
    );
    let request = local
        .soundboard
        .take_outline_request()
        .expect("the trimmer outlines it");
    main::update(
        &mut local,
        sb(Message::Upload(upload::Message::Trimmer(
            request.answer(Ok(outline(Duration::from_secs(45)))),
        ))),
        app,
    );
    local
}

fn trimmer_selection(local: &Local) -> std::ops::Range<Duration> {
    local
        .soundboard
        .upload
        .as_ref()
        .and_then(|form| form.trimmer.as_ref())
        .expect("the trimmer")
        .selection()
}

/// The window (the headless one, 900 × 600: the call view is narrower than the trimmer)
/// as the runtime drives it: each event on a frame of the current state, what it publishes
/// applied before the next frame, the widgets' state carried over.
struct Window {
    harness: Harness,
    tree: Option<iced::advanced::widget::Tree>,
}

impl Window {
    fn new() -> Self {
        Self {
            harness: Harness::new(),
            tree: None,
        }
    }

    fn frame<'a>(
        &mut self,
        app: &'a App,
        local: &'a Local,
    ) -> headless::Frame<'a, flaxative_ui::UiMessage> {
        let view = flaxative_ui::view(app, local);
        match self.tree.take() {
            Some(tree) => self.harness.frame_after(view, tree),
            None => self.harness.frame(view),
        }
    }

    fn event(&mut self, local: &mut Local, app: &App, at: Point, event: &iced::Event) {
        let published = {
            let mut frame = self.frame(app, local);
            let published = self.harness.event(&mut frame, at, event);
            self.tree = Some(frame.into_tree());
            published
        };
        for message in published {
            let flaxative_ui::UiMessage::Main(message) = message else {
                panic!("not the main screen's: {message:?}");
            };
            main::update(local, message, app);
        }
    }

    fn drag(&mut self, local: &mut Local, app: &App, points: &[Point]) {
        let (first, rest) = points.split_first().expect("a point");
        self.event(local, app, *first, &moved(*first));
        self.event(local, app, *first, &button(true));
        let mut last = *first;
        for at in rest {
            self.event(local, app, *at, &moved(*at));
            last = *at;
        }
        self.event(local, app, last, &button(false));
    }

    fn focus(&mut self, local: &Local, app: &App, id: &'static str) {
        let mut frame = self.frame(app, local);
        let mut focus =
            iced::advanced::widget::operation::focusable::focus::<()>(iced::widget::Id::new(id));
        self.harness.operate_with(&mut frame, &mut focus);
        self.tree = Some(frame.into_tree());
    }

    fn key(
        &mut self,
        local: &mut Local,
        app: &App,
        named: iced::keyboard::key::Named,
        shift: bool,
    ) {
        use iced::keyboard::{Event, Key, Location, Modifiers, key};
        let modifiers = if shift {
            Modifiers::SHIFT
        } else {
            Modifiers::empty()
        };
        let event = iced::Event::Keyboard(Event::KeyPressed {
            key: Key::Named(named),
            modified_key: Key::Named(named),
            physical_key: key::Physical::Code(key::Code::ArrowLeft),
            location: Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        });
        self.event(local, app, Point::ORIGIN, &event);
    }
}

fn moved(at: Point) -> iced::Event {
    iced::Event::Mouse(mouse::Event::CursorMoved { position: at })
}

fn button(down: bool) -> iced::Event {
    iced::Event::Mouse(if down {
        mouse::Event::ButtonPressed(mouse::Button::Left)
    } else {
        mouse::Event::ButtonReleased(mouse::Button::Left)
    })
}

/// Where the trimmer's waveform starts in the window: the first point (left to right, top
/// to bottom) over which a move reports the pointer to the trimmer, minus the x it reports.
fn waveform_origin(app: &App, local: &Local) -> Point {
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(app, local));
    for y in (0u16..600).step_by(4) {
        for x in (0u16..900).step_by(4) {
            let at = Point::new(f32::from(x), f32::from(y));
            let published = harness.event(&mut frame, at, &moved(at));
            if let Some(local_x) = published.iter().find_map(|message| match message {
                flaxative_ui::UiMessage::Main(main::Message::Soundboard(Message::Upload(
                    upload::Message::Trimmer(trimmer::Message::Pointer(x)),
                ))) => Some(*x),
                _ => None,
            }) {
                return Point::new(at.x - local_x, at.y);
            }
        }
    }
    panic!("no waveform in the window");
}

fn near(at: Duration, seconds: f32) -> bool {
    (at.as_secs_f32() - seconds).abs() < 0.3
}

/// #1574: the selection of the upload dialog's trimmer can be dragged in the window, also
/// where the call view is narrower than the dialog (which then was drawn in it, cut off,
/// the member list taking the pointer over the waveform's end), whichever button opened the
/// popout: the end handle, the start handle, the region, a handle beyond the waveform's
/// edge; and set with the keyboard.
#[test]
fn trimmer_selection_is_dragged_and_keyed_in_the_window() {
    let app = in_call();
    let control_bar = || main::Message::Call(call::Message::OpenSoundboard);
    let panel = || {
        main::Message::Voice(main::voice_panel::Message::OpenSoundboard(
            iced::Rectangle::new(Point::new(200.0, 560.0), iced::Size::new(32.0, 32.0)),
        ))
    };
    for (name, open, chat_open) in [
        ("control bar", control_bar(), false),
        ("control bar, chat open", control_bar(), true),
        ("voice panel", panel(), false),
    ] {
        let mut local = local_with_trimmer(&app, open);
        local.call.server_voice_chat_open = chat_open;
        assert_eq!(
            trimmer_selection(&local),
            Duration::ZERO..Duration::from_secs(30)
        );
        let origin = waveform_origin(&app, &local);
        // The whole waveform is in the window.
        assert!(
            origin.x >= 0.0 && origin.x + trimmer::WAVEFORM_WIDTH <= 900.0,
            "{name}: {origin:?}"
        );
        let y = origin.y + 20.0;
        let x = |seconds: f32| Point::new(origin.x + seconds / 45.0 * trimmer::WAVEFORM_WIDTH, y);
        let mut window = Window::new();

        // The end handle, from 30 s to 20 s.
        window.drag(&mut local, &app, &[x(30.0), x(25.0), x(20.0)]);
        let selection = trimmer_selection(&local);
        assert_eq!(selection.start, Duration::ZERO, "{name}");
        assert!(near(selection.end, 20.0), "{name}: {selection:?}");

        // The start handle, from 0 s to 5 s.
        window.drag(&mut local, &app, &[Point::new(x(0.0).x + 1.0, y), x(5.0)]);
        let selection = trimmer_selection(&local);
        assert!(
            near(selection.start, 5.0) && near(selection.end, 20.0),
            "{name}: {selection:?}"
        );

        // The region, 10 s to the right.
        window.drag(&mut local, &app, &[x(12.0), x(22.0)]);
        let selection = trimmer_selection(&local);
        assert!(
            near(selection.start, 15.0) && near(selection.end, 30.0),
            "{name}: {selection:?}"
        );

        // The start handle beyond the waveform's left edge (and below it): the press holds
        // the pointer, the handle goes to the sound's start; the end stays within 30 s.
        window.drag(
            &mut local,
            &app,
            &[x(15.0), x(5.0), Point::new(origin.x - 60.0, y + 200.0)],
        );
        let selection = trimmer_selection(&local);
        assert!(
            near(selection.start, 0.0) && near(selection.end, 30.0),
            "{name}: {selection:?}"
        );
        // Released out there, the drag is over: moving back over the waveform moves nothing.
        window.event(&mut local, &app, x(10.0), &moved(x(10.0)));
        assert_eq!(trimmer_selection(&local), selection, "{name}");

        // The keyboard: the end handle focused, ← takes 0.1 s off, Shift+← a second.
        use iced::keyboard::key::Named;
        window.focus(
            &local,
            &app,
            flaxative_ui::widgets::trim_waveform::END_HANDLE_ID,
        );
        window.key(&mut local, &app, Named::ArrowLeft, false);
        window.key(&mut local, &app, Named::ArrowLeft, true);
        let keyed = trimmer_selection(&local);
        assert_eq!(keyed.start, selection.start, "{name}");
        assert_eq!(
            keyed.end,
            selection.end - Duration::from_millis(1100),
            "{name}"
        );
        // The start handle: → by 0.1 s.
        window.focus(
            &local,
            &app,
            flaxative_ui::widgets::trim_waveform::START_HANDLE_ID,
        );
        window.key(&mut local, &app, Named::ArrowRight, false);
        assert_eq!(
            trimmer_selection(&local).start,
            selection.start + Duration::from_millis(100),
            "{name}"
        );
    }
}
