//! `settings.toml` on disk (Foundation plan, Task 12), in a temporary directory.

use std::fs;
use std::time::Duration;

use flaxative_core::client::AccountKey;
use flaxative_core::desktop_tabs::DesktopTabSide;
use flaxative_core::voice::stream::StreamAudioPref;
use flaxative_core::voice::{
    DeviceId, EntranceListenerPrefs, NoiseSuppressionBackend, ParticipantVolumes, TransmitMode,
    VoiceProcessingMode, VoiceSettings,
};
use flaxative_platform::{Paths, settings};
use fluxer_proto::Snowflake;
use url::Url;

fn paths(dir: &tempfile::TempDir) -> Paths {
    Paths::under(dir.path())
}

fn file(paths: &Paths) -> std::path::PathBuf {
    settings::file(paths)
}

#[test]
fn desktop_tabs_opt_in_defaults_off_and_persists() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    // A prior native build persisted tabs without an opt-in bit. That state now migrates
    // to the stable single-pane default while retaining its saved tab data.
    fs::write(
        file(&paths),
        "[desktop_tabs]\nnext_id = \"2\"\nactive = \"1\"\n[[desktop_tabs.tabs]]\nid = \"1\"\naccount = 1\nchannel = \"100\"\npinned = true\n",
    )
    .expect("legacy settings");
    let mut loaded = settings::load(&paths);
    assert!(!loaded.desktop_tabs.enabled);
    assert_eq!(loaded.desktop_tabs.tabs.len(), 1);
    assert!(loaded.desktop_tabs.tabs[0].pinned);

    loaded.desktop_tabs.enabled = true;
    settings::save(&paths, &loaded).expect("save opt-in");
    let reloaded = settings::load(&paths);
    assert!(reloaded.desktop_tabs.enabled);
    assert_eq!(reloaded.desktop_tabs.tabs, loaded.desktop_tabs.tabs);
}

#[test]
fn desktop_tab_group_and_split_restore_with_transient_focus_reset() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let mut loaded = settings::load(&paths);
    loaded.desktop_tabs.enabled = true;
    let left = loaded.desktop_tabs.open(AccountKey::FIRST, Snowflake(100)).expect("left tab");
    let right = loaded.desktop_tabs.open(AccountKey::FIRST, Snowflake(200)).expect("right tab");
    let group = loaded.desktop_tabs.add_group("Work".to_owned(), "blue".to_owned()).expect("group");
    assert!(loaded.desktop_tabs.set_group(right, Some(group)));
    assert!(loaded.desktop_tabs.open_split(left, right));
    assert!(loaded.desktop_tabs.set_split_ratio(640));
    loaded.desktop_tabs.groups[0].collapsed = true;
    loaded.desktop_tabs.split_focus = DesktopTabSide::Right;
    loaded.desktop_tabs.split_is_narrow = true;
    loaded.desktop_tabs.split_narrow_right = true;

    settings::save(&paths, &loaded).expect("save");
    let reloaded = settings::load(&paths);
    assert_eq!(reloaded.desktop_tabs.tabs, loaded.desktop_tabs.tabs);
    assert_eq!(reloaded.desktop_tabs.groups, loaded.desktop_tabs.groups);
    assert_eq!(reloaded.desktop_tabs.active, loaded.desktop_tabs.active);
    assert_eq!(reloaded.desktop_tabs.split, loaded.desktop_tabs.split);
    assert_eq!(reloaded.desktop_tabs.split.unwrap().ratio, 640);
    assert_eq!(reloaded.desktop_tabs.split_focus, DesktopTabSide::Left);
    assert!(!reloaded.desktop_tabs.split_is_narrow);
    assert!(!reloaded.desktop_tabs.split_narrow_right);
}

#[test]
fn desktop_tab_restore_rejects_cross_account_split_pair() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(
        file(&paths),
        "[desktop_tabs]\nenabled = true\nnext_id = \"3\"\nactive = \"1\"\n\
         [[desktop_tabs.tabs]]\nid = \"1\"\naccount = 1\nchannel = \"100\"\npinned = false\n\
         [[desktop_tabs.tabs]]\nid = \"2\"\naccount = 2\nchannel = \"200\"\npinned = false\n\
         [desktop_tabs.split]\nleft = \"1\"\nright = \"2\"\nratio = 500\n",
    )
    .expect("settings with cross-account split");

    let loaded = settings::load(&paths);
    assert_eq!(loaded.desktop_tabs.tabs.len(), 2);
    assert_eq!(loaded.desktop_tabs.split, None);
}

#[test]
fn settings_default_when_missing_and_bad_file_renamed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);

    // Missing: defaults, written at once so the installation id survives the next start.
    let first = settings::load(&paths);
    // No default instance (#1556), and none is written.
    assert!(flaxative_core::is_no_instance(&first.instance_url));
    assert_eq!(first.sidebar_width, 320);
    assert!(first.notifications_enabled);
    assert!(!first.status_api.enabled);
    assert!(file(&paths).is_file());
    let written = fs::read_to_string(file(&paths)).expect("the written file");
    assert!(!written.contains("instance_url"), "{written}");
    assert_eq!(settings::load(&paths), first);

    // Invalid: defaults again, and the bad file is kept aside for the user.
    fs::write(file(&paths), b"this is = not [valid toml").expect("write");
    let second = settings::load(&paths);
    assert_eq!(second.sidebar_width, 320);
    assert_ne!(second.installation_id, first.installation_id);
    let bad = file(&paths).with_extension("toml.bad");
    assert_eq!(
        fs::read(&bad).expect("the renamed file"),
        b"this is = not [valid toml"
    );
    // The replacement is valid, so the next load keeps it.
    assert_eq!(settings::load(&paths), second);
}

#[test]
fn wrong_types_count_as_invalid() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(file(&paths), "sidebar_width = \"wide\"\n").expect("write");

    let loaded = settings::load(&paths);
    assert_eq!(loaded.sidebar_width, 320);
    assert!(file(&paths).with_extension("toml.bad").is_file());
}

#[test]
fn status_token_is_24_random_bytes_base64url() {
    let dir = tempfile::tempdir().expect("temp dir");
    let a = settings::load(&paths(&dir));
    let other = tempfile::tempdir().expect("temp dir");
    let b = settings::load(&paths(&other));

    for token in [&a.status_api.token, &b.status_api.token] {
        assert_eq!(token.len(), 32, "24 bytes are 32 base64 characters");
        assert!(
            token
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "{token}"
        );
    }
    assert_ne!(a.status_api.token, b.status_api.token);
    assert_ne!(a.installation_id, b.installation_id);
    assert_eq!(a.installation_id.get_version_num(), 4);
}

#[test]
fn save_then_load_roundtrips_every_field() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let mut local = settings::load(&paths);
    local.instance_url = Url::parse("https://chat.example.org").expect("url");
    local.sidebar_width = 256;
    local.window.x = Some(-40);
    local.window.y = Some(12);
    local.window.w = 1600;
    local.window.h = 900;
    local.window.maximized = true;
    local.notifications_enabled = false;
    local.status_api.enabled = true;
    local.voice.self_mute = true;
    local.voice.self_deaf = true;
    local.participant_volumes.volumes.insert(Snowflake(3), 150);
    local
        .participant_volumes
        .volumes
        .insert(Snowflake(u64::MAX), 0);
    local.participant_volumes.local_mutes.insert(Snowflake(2));
    local.participant_volumes.local_mutes.insert(Snowflake(1));
    local.soundboard.favourites = vec!["7:9".to_owned(), "default:3".to_owned()];
    local.soundboard.listener_mutes.insert(Snowflake(5));
    local.soundboard.synced = true;
    local.stream_audio.clock = Duration::from_secs(3600);
    local.stream_audio.entries.insert(
        "1554245914976059392:1554245927860961280:quiet-otter"
            .parse()
            .expect("a stream key"),
        StreamAudioPref {
            volume: 50,
            muted: true,
            last_used: Duration::from_secs(3000),
        },
    );
    {
        let voice = &mut *local.voice_settings;
        voice.input_device = DeviceId("alsa:usb-mic".to_owned());
        voice.output_device = DeviceId("alsa:headset".to_owned());
        voice.input_volume = 130;
        voice.output_volume = 0;
        voice.echo_cancellation = false;
        voice.auto_gain_control = false;
        voice.noise_suppression = Some(NoiseSuppressionBackend::Speex);
        voice.stereo_microphone = Some(true);
        voice.processing_mode = VoiceProcessingMode::Custom;
        voice.vad_threshold = 80;
        voice.vad_auto_sensitivity = false;
        voice.show_connection_id = false;
        voice.soundboard_sounds_enabled = false;
        voice.soundboard_volume = 40;
        voice.transmit_mode = TransmitMode::PushToTalk;
        voice.ptt_release_delay_ms = 500;
        voice.ptt_key = Some("F8".to_owned());
        voice.video.frame_rate = 60;
        voice.video.mirror_camera = false;
        voice.video.screen_share_bitrate = Some(4_000_000);
    }
    // Bound already: the key is not copied into `[keybinds]` again (Desktop shell 7).
    local.keybinds.set(
        "voice_push_to_talk",
        vec![flaxative_core::shell::KeyCombo {
            code: Some("F8".to_owned()),
            key: "F8".to_owned(),
            ..Default::default()
        }],
    );

    settings::save(&paths, &local).expect("save");
    assert_eq!(settings::load(&paths), local);
    assert!(!file(&paths).with_extension("toml.bad").exists());
}

#[test]
fn a_file_from_before_voice_loads_unmuted_and_deaf_implies_mute() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let first = settings::load(&paths);

    // The file as the Foundation release wrote it: no `[voice]` section.
    let text = fs::read_to_string(file(&paths)).expect("settings file");
    let (before_voice, _) = text.split_once("[voice]").expect("a [voice] section");
    fs::write(file(&paths), before_voice).expect("write");
    let loaded = settings::load(&paths);
    assert_eq!(loaded, first);
    assert!(!loaded.voice.self_mute && !loaded.voice.self_deaf);
    assert!(!file(&paths).with_extension("toml.bad").exists());

    // Hand-edited into a state the client never writes.
    fs::write(
        file(&paths),
        format!("{before_voice}[voice]\nself_mute = false\nself_deaf = true\n"),
    )
    .expect("write");
    let loaded = settings::load(&paths);
    assert!(loaded.voice.self_mute && loaded.voice.self_deaf);
}

#[test]
fn volumes_and_local_mutes_survive_what_a_hand_can_write() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let first = settings::load(&paths);
    // Nothing chosen: neither key is written, and a file without them loads.
    let text = fs::read_to_string(file(&paths)).expect("settings file");
    assert!(
        !text.contains("volumes") && !text.contains("local_mutes"),
        "{text}"
    );
    assert_eq!(*first.participant_volumes, ParticipantVolumes::default());

    let (before_voice, _) = text.split_once("[voice]").expect("a [voice] section");
    fs::write(
        file(&paths),
        format!(
            "{before_voice}[voice]\nlocal_mutes = [\"7\", \"not a user\", \"-1\"]\n\n\
             [voice.volumes]\n3 = 150\n4 = 999\n5 = -20\nsomeone = 50\n"
        ),
    )
    .expect("write");
    let loaded = settings::load(&paths);
    assert!(!file(&paths).with_extension("toml.bad").exists());
    let volumes = &loaded.participant_volumes;
    assert_eq!(volumes.volumes.len(), 3, "{volumes:?}");
    assert_eq!(volumes.volume(Snowflake(3)), 150);
    assert_eq!(volumes.volume(Snowflake(4)), 200);
    assert_eq!(volumes.volume(Snowflake(5)), 0);
    assert_eq!(volumes.local_mutes.len(), 1, "{volumes:?}");
    assert!(volumes.is_locally_muted(Snowflake(7)));
    // The rest of the file is untouched by it.
    assert_eq!(loaded.installation_id, first.installation_id);

    // Written back, the mutes are sorted and the volumes keyed by user id.
    settings::save(&paths, &loaded).expect("save");
    let text = fs::read_to_string(file(&paths)).expect("settings file");
    assert!(text.contains("local_mutes = [\"7\"]"), "{text}");
    assert!(text.contains("[voice.volumes]"), "{text}");
    assert_eq!(settings::load(&paths), loaded);
}

#[test]
fn voice_settings_survive_old_files_and_what_a_hand_can_write() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let first = settings::load(&paths);
    assert_eq!(*first.voice_settings, VoiceSettings::default());
    let text = fs::read_to_string(file(&paths)).expect("settings file");
    assert!(text.contains("[voice.settings]"), "{text}");
    assert!(
        text.contains("transmit_mode = \"voice_activity\""),
        "{text}"
    );
    // A choice that was never made is not written.
    assert!(!text.contains("noise_suppression"), "{text}");

    // The file as it was written before the voice settings existed: the defaults.
    let (before, _) = text
        .split_once("[voice.settings]")
        .expect("a [voice.settings] table");
    fs::write(file(&paths), before).expect("write");
    assert_eq!(settings::load(&paths), first);
    assert!(!file(&paths).with_extension("toml.bad").exists());

    // Edited by hand: a value of the wrong type or out of range, a name from another
    // version and a table where a value belongs cost that setting only.
    fs::write(
        file(&paths),
        format!(
            "{before}[voice.settings]\noutput_volume = 999\ninput_volume = \"loud\"\n\
             processing_mode = \"studio\"\ntransmit_mode = \"shouting\"\n\
             ptt_release_delay_ms = 1.5\nvad_threshold = 70\nfrom_the_future = [1, 2]\n\
             input_device = \"alsa:usb-mic\"\n\n[voice.settings.nested]\nx = 1\n"
        ),
    )
    .expect("write");
    let loaded = settings::load(&paths);
    assert!(!file(&paths).with_extension("toml.bad").exists());
    let voice = &loaded.voice_settings;
    assert_eq!(voice.output_volume, 200);
    assert_eq!(voice.input_volume, 100);
    assert_eq!(voice.processing_mode, VoiceProcessingMode::Studio);
    assert_eq!(voice.transmit_mode, TransmitMode::VoiceActivity);
    assert_eq!(voice.ptt_release_delay_ms, 20);
    assert_eq!(voice.vad_threshold, 70);
    assert_eq!(voice.input_device, DeviceId("alsa:usb-mic".to_owned()));
    // The rest of the file is untouched by it.
    assert_eq!(loaded.installation_id, first.installation_id);
    assert_eq!(loaded.voice, first.voice);

    settings::save(&paths, &loaded).expect("save");
    assert_eq!(settings::load(&paths), loaded);
}

/// An older build wrote its default instance out (#1556): that file keeps it, and so does
/// the next save.
#[test]
fn a_stored_former_default_instance_is_kept() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(
        file(&paths),
        "instance_url = \"https://fluxer.forked.io/\"\n",
    )
    .expect("write");

    let loaded = settings::load(&paths);
    assert_eq!(loaded.instance_url.as_str(), "https://fluxer.forked.io/");
    settings::save(&paths, &loaded).expect("saved");
    assert_eq!(settings::load(&paths).instance_url, loaded.instance_url);
}

#[test]
fn missing_and_unknown_keys_are_tolerated() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(
        file(&paths),
        "sidebar_width = 9000\nfrom_a_newer_version = true\n\n[window]\nmaximized = true\n",
    )
    .expect("write");

    let loaded = settings::load(&paths);
    assert_eq!(loaded.sidebar_width, 480, "clamped to the resizable range");
    assert!(loaded.window.maximized);
    assert!(flaxative_core::is_no_instance(&loaded.instance_url));
    assert!(!file(&paths).with_extension("toml.bad").exists());
    // The generated id and token were written back: the next load sees the same ones.
    assert_eq!(settings::load(&paths), loaded);
}

#[test]
fn unusable_values_fall_back_per_field() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(
        file(&paths),
        "instance_url = \"ftp://nope\"\ninstallation_id = \"not-a-uuid\"\nnotifications_enabled = false\n\n[status_api]\nenabled = true\ntoken = \"short\"\n",
    )
    .expect("write");

    let loaded = settings::load(&paths);
    assert!(flaxative_core::is_no_instance(&loaded.instance_url));
    assert_eq!(loaded.installation_id.get_version_num(), 4);
    assert!(!loaded.notifications_enabled);
    assert!(loaded.status_api.enabled);
    assert_eq!(loaded.status_api.token.len(), 32);
}

#[test]
fn status_token_length_counts_characters_like_javascript() {
    // The Electron client keeps a token when `token.length >= 16`, counted in UTF-16 units:
    // eight `é` are 16 bytes but only 8 characters, so the token is replaced.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    let short = "é".repeat(8);
    fs::write(
        file(&paths),
        format!("[status_api]\nenabled = true\ntoken = \"{short}\"\n"),
    )
    .expect("write");
    let loaded = settings::load(&paths);
    assert_ne!(loaded.status_api.token, short);
    assert_eq!(loaded.status_api.token.len(), 32);

    let exact = "é".repeat(16);
    fs::write(
        file(&paths),
        format!("[status_api]\nenabled = true\ntoken = \"{exact}\"\n"),
    )
    .expect("write");
    assert_eq!(settings::load(&paths).status_api.token, exact);
}

#[cfg(unix)]
#[test]
fn settings_file_is_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let _ = settings::load(&paths);
    let mode = fs::metadata(file(&paths))
        .expect("metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "it holds the status API token");
}

#[test]
fn media_volume_round_trips_and_old_files_load() {
    use flaxative_core::chat::video::MediaVolume;

    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let first = settings::load(&paths);
    assert_eq!(first.media, MediaVolume::default());

    let mut changed = first.clone();
    changed.media = MediaVolume {
        volume: 0.25,
        muted: true,
    };
    settings::save(&paths, &changed).expect("save");
    let text = fs::read_to_string(file(&paths)).expect("settings file");
    assert!(text.contains("[media]"), "{text}");
    assert!(text.contains("volume = 0.25"), "{text}");
    assert!(text.contains("muted = true"), "{text}");
    assert_eq!(settings::load(&paths), changed);

    // A file from before video playback: no `[media]` table, the defaults.
    let without: String = {
        let (head, tail) = text.split_once("[media]").expect("a [media] table");
        // The table's own lines end at the next table or the end of the file.
        let rest = tail.split_once("\n[").map_or("", |(_, rest)| rest);
        if rest.is_empty() {
            head.to_owned()
        } else {
            format!("{head}[{rest}")
        }
    };
    fs::write(file(&paths), &without).expect("write");
    let loaded = settings::load(&paths);
    assert_eq!(loaded.media, MediaVolume::default());
    assert!(!file(&paths).with_extension("toml.bad").exists());

    // Hand-edited: an integer volume is read, one out of range is brought into 0–1, and a
    // value of the wrong type costs only that value.
    for (table, expected) in [
        (
            "volume = 0\nmuted = false\n",
            MediaVolume {
                volume: 0.0,
                muted: false,
            },
        ),
        (
            "volume = 7.5\n",
            MediaVolume {
                volume: 1.0,
                muted: false,
            },
        ),
        (
            "volume = -2\nmuted = true\n",
            MediaVolume {
                volume: 0.0,
                muted: true,
            },
        ),
        ("volume = \"loud\"\nmuted = 3\n", MediaVolume::default()),
    ] {
        fs::write(file(&paths), format!("{without}\n[media]\n{table}")).expect("write");
        assert_eq!(settings::load(&paths).media, expected, "{table}");
        assert!(!file(&paths).with_extension("toml.bad").exists(), "{table}");
    }
}

/// The playback rates of audio files and voice messages (#575): saved in `[media]`, 1 and
/// 1 in a file without them, and a hand-edited rate out of 0.25–4 or of the wrong type is 1.
#[test]
fn playback_rates_round_trip_and_old_files_load() {
    use flaxative_core::chat::PlaybackRates;

    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let first = settings::load(&paths);
    assert_eq!(first.media_rates, PlaybackRates::default());

    let mut changed = first.clone();
    changed.media_rates = PlaybackRates {
        audio: 1.5,
        voice_message: 0.75,
    };
    settings::save(&paths, &changed).expect("save");
    let text = fs::read_to_string(file(&paths)).expect("settings file");
    assert!(text.contains("audio_rate = 1.5"), "{text}");
    assert!(text.contains("voice_message_rate = 0.75"), "{text}");
    assert_eq!(settings::load(&paths), changed);

    // A `[media]` table from before the rates: 1 and 1.
    let media_only = "\n[media]\nvolume = 1.0\nmuted = false\n";
    let without: String = {
        let (head, tail) = text.split_once("[media]").expect("a [media] table");
        let rest = tail.split_once("\n[").map_or("", |(_, rest)| rest);
        if rest.is_empty() {
            head.to_owned()
        } else {
            format!("{head}[{rest}")
        }
    };
    fs::write(file(&paths), format!("{without}{media_only}")).expect("write");
    assert_eq!(settings::load(&paths).media_rates, PlaybackRates::default());

    for (lines, expected) in [
        (
            "audio_rate = 2\nvoice_message_rate = 0.25\n",
            PlaybackRates {
                audio: 2.0,
                voice_message: 0.25,
            },
        ),
        (
            "audio_rate = 9.0\nvoice_message_rate = \"fast\"\n",
            PlaybackRates::default(),
        ),
    ] {
        fs::write(file(&paths), format!("{without}{media_only}{lines}")).expect("write");
        assert_eq!(settings::load(&paths).media_rates, expected, "{lines}");
        assert!(!file(&paths).with_extension("toml.bad").exists(), "{lines}");
    }
}

#[test]
fn entrance_prefs_round_trip_and_old_files_load() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let first = settings::load(&paths);
    // Nothing chosen: no `[voice.entrance]` table, and a file without one loads.
    let text = fs::read_to_string(file(&paths)).expect("settings file");
    assert!(!text.contains("[voice.entrance]"), "{text}");
    assert_eq!(*first.entrance, EntranceListenerPrefs::default());

    // Round trip.
    let mut local = first.clone();
    local.entrance.volumes.insert(Snowflake(3), 150);
    local.entrance.volumes.insert(Snowflake(4), 0);
    local.entrance.mutes.insert(Snowflake(9));
    local.entrance.mutes.insert(Snowflake(2));
    settings::save(&paths, &local).expect("save");
    let text = fs::read_to_string(file(&paths)).expect("settings file");
    assert!(text.contains("[voice.entrance]"), "{text}");
    assert!(text.contains("mutes = [\"2\", \"9\"]"), "{text}");
    assert_eq!(settings::load(&paths), local);

    // What a hand can write: non-id keys dropped, volumes brought into 0–200 %.
    let (before_voice, _) = text.split_once("[voice]").expect("a [voice] section");
    fs::write(
        file(&paths),
        format!(
            "{before_voice}[voice]\n\n[voice.entrance]\nmutes = [\"7\", \"nobody\"]\n\n\
             [voice.entrance.volumes]\n3 = 150\n4 = 999\n5 = -20\nsomeone = 50\n"
        ),
    )
    .expect("write");
    let loaded = settings::load(&paths);
    assert!(!file(&paths).with_extension("toml.bad").exists());
    let entrance = &loaded.entrance;
    assert_eq!(entrance.volumes.len(), 3, "{entrance:?}");
    assert_eq!(entrance.volume(Snowflake(3)), 150);
    assert_eq!(entrance.volume(Snowflake(4)), 200);
    assert_eq!(entrance.volume(Snowflake(5)), 0);
    assert_eq!(entrance.mutes.len(), 1, "{entrance:?}");
    assert!(entrance.is_muted(Snowflake(7)));
    assert_eq!(loaded.installation_id, first.installation_id);
}

#[test]
fn update_table_round_trips() {
    use flaxative_core::update::UpdateSettings;
    use fluxer_proto::update::Channel;

    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let mut local = settings::load(&paths);
    local.update = UpdateSettings {
        channel: Some(Channel::Stable),
        automatic: false,
    };
    settings::save(&paths, &local).expect("save");
    let text = fs::read_to_string(file(&paths)).expect("read");
    assert!(text.contains("[update]"), "{text}");
    assert!(text.contains("channel = \"stable\""), "{text}");
    assert!(text.contains("automatic = false"), "{text}");
    assert_eq!(settings::load(&paths), local);

    // The build's channel (`None`) writes no `channel` key.
    local.update = UpdateSettings {
        channel: None,
        automatic: true,
    };
    settings::save(&paths, &local).expect("save");
    let text = fs::read_to_string(file(&paths)).expect("read");
    assert!(!text.contains("channel ="), "{text}");
    assert_eq!(settings::load(&paths), local);
}

#[test]
fn missing_update_table_loads_defaults() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let first = settings::load(&paths);
    let text = fs::read_to_string(file(&paths)).expect("read");
    // A file from before the updater: drop the table the first load wrote.
    let without: String = text
        .split("\n[")
        .filter(|section| !section.starts_with("update]"))
        .collect::<Vec<_>>()
        .join("\n[");
    assert!(!without.contains("[update]"), "{without}");
    fs::write(file(&paths), without).expect("write");
    let loaded = settings::load(&paths);
    assert_eq!(
        loaded.update,
        flaxative_core::update::UpdateSettings::default()
    );
    assert_eq!(loaded, first);
}

#[test]
fn unknown_channel_loads_default() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let _ = settings::load(&paths);
    let mut text = fs::read_to_string(file(&paths)).expect("read");
    text = text.replace("[update]", "[update]\nchannel = \"beta\"");
    fs::write(file(&paths), &text).expect("write");
    let loaded = settings::load(&paths);
    assert_eq!(loaded.update.channel, None);
    assert!(loaded.update.automatic);

    // A value of the wrong type costs only that value.
    let text = text
        .replace("channel = \"beta\"", "channel = \"nightly\"")
        .replace("automatic = true", "automatic = \"yes\"");
    fs::write(file(&paths), text).expect("write");
    let loaded = settings::load(&paths);
    assert_eq!(
        loaded.update.channel,
        Some(fluxer_proto::update::Channel::Nightly)
    );
    assert!(loaded.update.automatic);
    assert_eq!(loaded.sidebar_width, 320);
}
