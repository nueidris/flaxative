//! Local settings in which every field differs from its default (the builder of
//! `settings_round_trip.rs`, shared with `apps/flaxative/tests/logout_keeps_local_data.rs`
//! through `#[path]`): every `Option` is `Some`, every list and map holds something. Each
//! struct is written as a literal without `..`, so a field added to any of them does not
//! compile here until it is given a value (and so a place in the tests that use it). The
//! opaque tables (`[keybinds]`, `[notifications.sounds]`, the forum filters) are filled
//! through their API.
// Each test binary that includes this uses part of it.
#![allow(dead_code, unused_imports)]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Debug;
use std::fs;
use std::time::Duration;

use flaxative_core::chat::search::{RecentSearch, RecentSearchScope};
use flaxative_core::chat::{
    ArchivedFilter, ChatSettings, ForumFilters, LocalChatSettings, MediaVolume, PlaybackRates,
};
use flaxative_core::client::AccountKey;
use flaxative_core::desktop_tabs::{DesktopTabs};
use flaxative_core::games::settings::{AddedGame, GameKey, GamesSettings, QuickShareProfile};
use flaxative_core::machine::settings::{AccountLocal, AccountRecord, AccountsStored};
use flaxative_core::overlay::settings::{
    OverlayCorner, OverlayList, OverlaySettings, OverlaySize, ShowWhen,
};
use flaxative_core::persist::{
    ChannelVisit, LastLocation, LocalSettings, NavigationStored, StatusApiSettings, VoiceRejoin,
    WindowSettings,
};
use flaxative_core::settings::{AccessibilityLocal, AppearanceLocal, ChatLocal, StreamerLocal};
use flaxative_core::shell::KeyCombo;
use flaxative_core::shell::settings::{
    InputHookMode, PortalConsent, ShellSettings, StoredKeybinds, StoredNotificationSounds,
};
use flaxative_core::update::UpdateSettings;
use flaxative_core::voice::port::DeviceId;
use flaxative_core::voice::stream::{StreamAudioPref, StreamAudioPrefs};
use flaxative_core::voice::{
    AudioSourceMatch, CallLayout, CameraResolution, CodecPreference, EntranceListenerPrefs,
    LinuxAudioCapture, LocalVoiceState, NoiseSuppressionBackend, ParticipantVolumes, PipCorner,
    ScreenShareAudioSourceMode, ScreenShareContentHint, ScreenShareEncoderMode,
    ScreenShareScalabilityMode, ScreenshareResolution, SoundboardPrefs, StoredValue, StreamingMode,
    TransmitMode, VideoSettings, VoiceProcessingMode, VoiceSettings, WindowShareAudioMode,
};
use flaxative_platform::accounts::{
    AccountIdentity, load_client, save_account_local, save_machine,
};
use flaxative_platform::upgrade::{UpgradeOutcome, upgrade_if_needed};
use flaxative_platform::{Paths, settings};
use fluxer_proto::Snowflake;
use fluxer_proto::Theme;
use fluxer_proto::stream::{StreamKey, StreamScope};
use fluxer_proto::update::Channel;
use url::Url;
use uuid::Uuid;

/// A table as names and values (`stored()`).
pub type Stored = Vec<(&'static str, StoredValue)>;

pub const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
pub const CHANNEL: Snowflake = Snowflake(1_554_245_923_565_993_984);
pub const USER: Snowflake = Snowflake(1_554_240_000_000_000_002);
pub const OTHER_USER: Snowflake = Snowflake(1_554_240_000_000_000_003);
pub const INSTANCE: &str = "http://127.0.0.1:4567/";

/// A value of `all` that is not `default`.
pub fn other<T: Copy + PartialEq + Debug>(all: &[T], default: T) -> T {
    all.iter()
        .copied()
        .find(|value| *value != default)
        .unwrap_or_else(|| panic!("{default:?} is the only value"))
}

/// `a`, unless that is the default; then `b`.
pub fn not<T: PartialEq>(default: T, a: T, b: T) -> T {
    if a == default { b } else { a }
}

pub fn sources(name: &str) -> Vec<AudioSourceMatch> {
    vec![AudioSourceMatch(BTreeMap::from([(
        "application.name".to_owned(),
        name.to_owned(),
    )]))]
}

pub fn voice_settings() -> VoiceSettings {
    let d = VoiceSettings::default();
    let v = VideoSettings::default();
    let l = LinuxAudioCapture::default();
    VoiceSettings {
        input_device: DeviceId("pipewire:input".to_owned()),
        output_device: DeviceId("pipewire:output".to_owned()),
        stream_output_device: Some(DeviceId("pipewire:test-device".to_owned())),
        video_device: DeviceId("v4l2:/dev/video2".to_owned()),
        input_volume: not(d.input_volume, 150, 140),
        output_volume: not(d.output_volume, 60, 70),
        echo_cancellation: !d.echo_cancellation,
        auto_gain_control: !d.auto_gain_control,
        noise_suppression: Some(NoiseSuppressionBackend::DeepFilter),
        stereo_microphone: Some(false),
        processing_mode: other(VoiceProcessingMode::ALL, d.processing_mode),
        vad_threshold: not(d.vad_threshold, 42, 43),
        vad_auto_sensitivity: !d.vad_auto_sensitivity,
        show_connection_avatar_stack: !d.show_connection_avatar_stack,
        show_connection_id: !d.show_connection_id,
        show_connection_volume_controls: !d.show_connection_volume_controls,
        soundboard_sounds_enabled: !d.soundboard_sounds_enabled,
        soundboard_volume: not(d.soundboard_volume, 55, 56),
        prioritize_speaking_participants: !d.prioritize_speaking_participants,
        transmit_mode: not(
            d.transmit_mode,
            TransmitMode::PushToTalk,
            TransmitMode::VoiceActivity,
        ),
        ptt_release_delay_ms: not(d.ptt_release_delay_ms, 450, 460),
        ptt_key: Some("F13".to_owned()),
        video: VideoSettings {
            camera_resolution: other(CameraResolution::ALL, v.camera_resolution),
            mirror_camera: !v.mirror_camera,
            screenshare_resolution: not(
                v.screenshare_resolution,
                ScreenshareResolution::High,
                ScreenshareResolution::Low480p,
            ),
            frame_rate: not(v.frame_rate, 60, 15),
            streaming_mode: other(StreamingMode::ALL, v.streaming_mode),
            hide_stream_preview: !v.hide_stream_preview,
            mute_stream_audio: !v.mute_stream_audio,
            share_app_audio: !v.share_app_audio,
            share_desktop_audio: !v.share_desktop_audio,
            share_device_audio: !v.share_device_audio,
            preferred_video_codec: other(CodecPreference::ALL, v.preferred_video_codec),
            preferred_screen_share_codec: other(
                CodecPreference::ALL,
                v.preferred_screen_share_codec,
            ),
            screen_share_av1: !v.screen_share_av1,
            screen_share_hevc_opt_in: !v.screen_share_hevc_opt_in,
            screen_share_bitrate: Some(4_000_000),
            show_my_own_screen_share: !v.show_my_own_screen_share,
            pause_own_preview_on_unfocus: !v.pause_own_preview_on_unfocus,
            disable_pip_popout: !v.disable_pip_popout,
            pip_corner: other(PipCorner::ALL, v.pip_corner),
            call_layout: other(CallLayout::ALL, v.call_layout),
            show_non_video_participants: !v.show_non_video_participants,
            content_hint: other(ScreenShareContentHint::ALL, v.content_hint),
            encoder_mode: other(ScreenShareEncoderMode::ALL, v.encoder_mode),
            encoder_gpu: Some("gpu-0".to_owned()),
            scalability_mode: other(ScreenShareScalabilityMode::ALL, v.scalability_mode),
            audio_source_mode: other(ScreenShareAudioSourceMode::ALL, v.audio_source_mode),
            audio_include_sources: sources("Game"),
            audio_exclude_sources: sources("Chat"),
            window_audio_mode: other(WindowShareAudioMode::ALL, v.window_audio_mode),
            window_audio_include_sources: sources("Player"),
            linux_capture: LinuxAudioCapture {
                only_speakers: !l.only_speakers,
                only_default_speakers: !l.only_default_speakers,
                ignore_input_media: !l.ignore_input_media,
                ignore_virtual: !l.ignore_virtual,
                ignore_devices: !l.ignore_devices,
                granular_select: !l.granular_select,
                device_select: !l.device_select,
            },
            show_my_own_camera: !v.show_my_own_camera,
            skip_hide_own_camera_confirm: !v.skip_hide_own_camera_confirm,
            device_audio_input: Some("pipewire:capture".to_owned()),
            device_audio_monitor: !v.device_audio_monitor,
            device_audio_mode: flaxative_core::voice::DeviceShareAudioMode::Microphone,
            device_audio_include_sources: sources("Browser"),
            device_audio_exclude_sources: sources("Music"),
        },
        experimental_e2ee: !d.experimental_e2ee,
        disable_stream_previews: !d.disable_stream_previews,
    }
}

pub fn chat_settings() -> ChatSettings {
    let d = ChatSettings::default();
    ChatSettings {
        convert_emoticons: !d.convert_emoticons,
        scroll_to_bottom_on_send: !d.scroll_to_bottom_on_send,
        auto_send_gifs: !d.auto_send_gifs,
        save_gif_favorites_as_saved_media: !d.save_gif_favorites_as_saved_media,
        keep_attachments_on_empty_edit: !d.keep_attachments_on_empty_edit,
        message_double_click_actions: !d.message_double_click_actions,
        show_message_action_bar: !d.show_message_action_bar,
        show_message_action_bar_only_more: !d.show_message_action_bar_only_more,
        show_message_action_bar_quick_reactions: !d.show_message_action_bar_quick_reactions,
        show_message_action_bar_shift_expand: !d.show_message_action_bar_shift_expand,
        show_gif_button: !d.show_gif_button,
        show_memes_button: !d.show_memes_button,
        show_stickers_button: !d.show_stickers_button,
        show_emoji_button: !d.show_emoji_button,
        show_send_button: !d.show_send_button,
        show_gif_indicator: !d.show_gif_indicator,
        show_attachment_expiry_indicator: !d.show_attachment_expiry_indicator,
        show_media_delete_button: !d.show_media_delete_button,
        show_media_download_button: !d.show_media_download_button,
        show_media_favorite_button: !d.show_media_favorite_button,
        show_suppress_embeds_button: !d.show_suppress_embeds_button,
        autocomplete_default_emojis: !d.autocomplete_default_emojis,
        autocomplete_custom_emojis: !d.autocomplete_custom_emojis,
        autocomplete_stickers: !d.autocomplete_stickers,
        autocomplete_memes: !d.autocomplete_memes,
        skip_mark_all_read_confirmation: !d.skip_mark_all_read_confirmation,
        upload_attachments_before_sending: Some(false),
    }
}

/// `show_tray_icon` is left on: off, it turns the three tray switches off
/// (`ShellSettings::normalize`), so they could not differ from their defaults. The round
/// trips run with it off too ([`every_field_set_tray_off`]).
pub fn shell_settings() -> ShellSettings {
    let d = ShellSettings::default();
    assert!(d.show_tray_icon, "the tray icon is on by default");
    ShellSettings {
        show_tray_icon: true,
        colored_tray_icon: !d.colored_tray_icon,
        dark_taskbar_badge: !d.dark_taskbar_badge,
        minimize_to_tray: !d.minimize_to_tray,
        close_to_tray: !d.close_to_tray,
        start_minimized: !d.start_minimized,
        remember_window_state: !d.remember_window_state,
        autostart: !d.autostart,
        unread_badge: !d.unread_badge,
        input_hook: other(&InputHookMode::ALL, d.input_hook),
        direct_input: !d.direct_input,
        portal_consent: other(&PortalConsent::ALL, d.portal_consent),
        status_api_control: !d.status_api_control,
        disable_builtin_keybinds: !d.disable_builtin_keybinds,
    }
}

pub fn combo(code: &str, key: &str) -> KeyCombo {
    KeyCombo {
        code: Some(code.to_owned()),
        key: key.to_owned(),
        ctrl: true,
        alt: true,
        shift: true,
        meta: true,
        mouse_button: None,
        modifier_only: false,
        both_sides: true,
        global: true,
    }
}

pub fn keybinds() -> StoredKeybinds {
    let mut keybinds = StoredKeybinds::default();
    keybinds.set("voice_push_to_talk", vec![combo("F13", "F13")]);
    keybinds.set(
        "voice_toggle_mute",
        vec![
            combo("KeyM", "m"),
            KeyCombo {
                code: None,
                key: String::new(),
                mouse_button: Some(4),
                ..KeyCombo::default()
            },
        ],
    );
    // Unbound, and an id this version does not know: both kept.
    keybinds.set("voice_toggle_deafen", Vec::new());
    keybinds.set("from_a_newer_version", vec![combo("KeyN", "n")]);
    keybinds
}

pub fn notification_sounds() -> StoredNotificationSounds {
    let mut sounds = StoredNotificationSounds::default();
    sounds.set("master_volume", StoredValue::Int(25));
    sounds.set("disabled", StoredValue::Bool(true));
    sounds.set("message", StoredValue::Bool(false));
    sounds.set("from_a_newer_version", StoredValue::Text("kept".to_owned()));
    sounds
}

pub fn overlay_settings() -> OverlaySettings {
    let d = OverlaySettings::default();
    OverlaySettings {
        enabled: !d.enabled,
        corner: other(&OverlayCorner::ALL, d.corner),
        size: other(&OverlaySize::ALL, d.size),
        opacity: not(d.opacity, 55, 56),
        list: other(&OverlayList::ALL, d.list),
        show_when: other(&ShowWhen::ALL, d.show_when),
        show_self: !d.show_self,
        media_marks: !d.media_marks,
        join_leave_notes: !d.join_leave_notes,
        in_captures: !d.in_captures,
        output: Some("DP-2".to_owned()),
        offset_x: not(d.offset_x, 120, 121),
        offset_y: not(d.offset_y, 40, 41),
    }
}

pub fn games_settings() -> GamesSettings {
    let d = GamesSettings::default();
    GamesSettings {
        detect: !d.detect,
        share: !d.share,
        show_elapsed: !d.show_elapsed,
        hidden: vec![
            GameKey::Steam(4_242_420),
            GameKey::Exe("quest.exe".to_owned()),
        ],
        added: vec![AddedGame::new("tool.exe", "A Tool").expect("an added game")],
        quick_share: !d.quick_share,
        quick_share_profile: other(&QuickShareProfile::ALL, d.quick_share_profile),
        notice_seen: !d.notice_seen,
    }
}

pub fn stream_audio() -> StreamAudioPrefs {
    StreamAudioPrefs {
        entries: BTreeMap::from([(
            StreamKey {
                scope: StreamScope::Guild(GUILD),
                channel_id: Some(CHANNEL),
                connection_id: "quiet-otter".to_owned(),
            },
            StreamAudioPref {
                volume: 50,
                muted: true,
                last_used: Duration::from_secs(3000),
            },
        )]),
        clock: Duration::from_secs(3600),
    }
}

pub fn navigation() -> NavigationStored {
    NavigationStored {
        selected_channels: BTreeMap::from([(Some(GUILD), CHANNEL), (None, Snowflake(77))]),
        recent_visits: vec![ChannelVisit {
            channel_id: CHANNEL,
            guild_id: Some(GUILD),
            ts: 1_763_100_000_000,
        }],
        last_location: Some(LastLocation {
            guild_id: Some(GUILD),
            channel_id: Some(CHANNEL),
        }),
    }
}

pub fn chat() -> LocalChatSettings {
    let mut forum_filters = ForumFilters::default();
    forum_filters.set(Snowflake(28), ArchivedFilter::Archived);
    forum_filters.set(Snowflake(29), ArchivedFilter::All);
    LocalChatSettings {
        settings: chat_settings(),
        drafts: BTreeMap::from([(CHANNEL, "half a thought\nand a line".to_owned())]),
        recent_searches: BTreeMap::from([
            (
                RecentSearchScope::Guild(GUILD),
                vec![RecentSearch {
                    query: "from:ada".to_owned(),
                    ts: 1_763_100_000_000,
                }],
            ),
            (
                RecentSearchScope::Channel(CHANNEL),
                vec![RecentSearch {
                    query: "has:link".to_owned(),
                    ts: 1_763_100_000_001,
                }],
            ),
        ]),
        trusted_domains: vec!["example.org".to_owned()],
        hide_crosspost_nudge: !LocalChatSettings::default().hide_crosspost_nudge,
        forum_filters,
    }
}

/// Settings in which every field differs from its default (see the module documentation).
#[allow(clippy::too_many_lines, reason = "one line per field of the settings")]
pub fn every_field_set() -> LocalSettings {
    let d = LocalSettings::new(Uuid::from_u128(1), "x".repeat(32));
    let window = WindowSettings::default();
    let access = AccessibilityLocal::default();
    let streamer = StreamerLocal::default();
    let appearance = AppearanceLocal::default();
    let update = UpdateSettings::default();
    let media = MediaVolume::default();
    let mut desktop_tabs = DesktopTabs::default();
    desktop_tabs.enabled = true;
    let first_tab = desktop_tabs.open(AccountKey::FIRST, Snowflake(101)).expect("first tab");
    let group = desktop_tabs
        .add_group("Work".to_owned(), "blue".to_owned())
        .expect("tab group");
    assert!(desktop_tabs.set_group(first_tab, Some(group)));
    assert!(desktop_tabs.toggle_pin(first_tab));
    let second_tab = desktop_tabs.open(AccountKey::FIRST, Snowflake(102)).expect("second tab");
    assert!(desktop_tabs.open_split(first_tab, second_tab));
    LocalSettings {
        instance_url: Url::parse(INSTANCE).expect("a URL"),
        installation_id: Uuid::from_u128(0x0b0e_6f0e_6a53_4c0e_9d0a_3f1f_8f1d_2c3b),
        sidebar_width: not(d.sidebar_width, 300, 310),
        window: WindowSettings {
            x: Some(40),
            y: Some(-20),
            w: not(window.w, 1440, 1450),
            h: not(window.h, 900, 910),
            maximized: !window.maximized,
        },
        desktop_tabs: Box::new(desktop_tabs),
        notifications_enabled: !d.notifications_enabled,
        status_api: StatusApiSettings {
            enabled: !d.status_api.enabled,
            token: "a-status-token-long-enough-and-set".to_owned(),
        },
        voice: LocalVoiceState {
            self_mute: true,
            self_deaf: true,
        },
        participant_volumes: Box::new(ParticipantVolumes {
            volumes: HashMap::from([(OTHER_USER, 150)]),
            local_mutes: HashSet::from([Snowflake(12)]),
        }),
        voice_settings: Box::new(voice_settings()),
        soundboard: Box::new(SoundboardPrefs {
            favourites: vec![format!("{}:{}", GUILD.0, 13), "default:14".to_owned()],
            listener_mutes: HashSet::from([Snowflake(15)]),
            synced: true,
        }),
        stream_audio: Box::new(stream_audio()),
        entrance: Box::new(EntranceListenerPrefs {
            volumes: BTreeMap::from([(OTHER_USER, 30)]),
            mutes: BTreeSet::from([Snowflake(18)]),
        }),
        chat: Box::new(chat()),
        media: MediaVolume {
            volume: if media.volume == 0.25 { 0.5 } else { 0.25 },
            muted: !media.muted,
        },
        media_rates: PlaybackRates {
            audio: 1.5,
            voice_message: 0.75,
        },
        update: UpdateSettings {
            channel: Some(Channel::Nightly),
            automatic: !update.automatic,
        },
        navigation: Box::new(navigation()),
        rejoin_voice: Some(Box::new(VoiceRejoin {
            user_id: USER,
            guild_id: Some(GUILD),
            channel_id: Snowflake(23),
            self_mute: true,
            self_deaf: true,
            at_ms: 1_763_100_000_000,
            account: Some(AccountKey::FIRST),
        })),
        // Never written: read from the system at every load (asserted on its own).
        utc_offset_minutes: 123,
        shell: Box::new(shell_settings()),
        keybinds: Box::new(keybinds()),
        notification_sounds: Box::new(notification_sounds()),
        overlay: Box::new(overlay_settings()),
        games: Box::new(games_settings()),
        appearance: Box::new(AppearanceLocal {
            zoom: not(appearance.zoom, 125, 150),
            theme_sync: !appearance.theme_sync,
            local_theme: other(&Theme::ALL, appearance.local_theme),
            system_title_bar: Some(!appearance.system_title_bar.unwrap_or(false)),
            app_font: if appearance.app_font == flaxative_core::settings::local::AppFontKind::System
            {
                flaxative_core::settings::local::AppFontKind::FluxerSans
            } else {
                flaxative_core::settings::local::AppFontKind::System
            },
        }),
        accessibility: Box::new(AccessibilityLocal {
            sync_reduced_motion: !access.sync_reduced_motion,
            reduced_motion: !access.reduced_motion,
            keep_animated_emoji: !access.keep_animated_emoji,
            keep_gif_auto_play: !access.keep_gif_auto_play,
            keep_sticker_animation: !access.keep_sticker_animation,
            show_member_name_styles: !access.show_member_name_styles,
            show_community_tags: !access.show_community_tags,
            smooth_scrolling: !access.smooth_scrolling,
        }),
        chat_local: Box::new(ChatLocal {
            hide_blocked_messages: !ChatLocal::default().hide_blocked_messages,
            popout_sizes: flaxative_core::settings::PopoutSizes {
                expression_picker: Some((640, 700)),
                pins: Some((500, 600)),
                inbox: Some((620, 880)),
            },
        }),
        streamer: Box::new(StreamerLocal {
            enabled: !streamer.enabled,
            auto_enable: !streamer.auto_enable,
            hide_personal_information: !streamer.hide_personal_information,
            hide_invite_links: !streamer.hide_invite_links,
            disable_sounds: !streamer.disable_sounds,
            disable_notifications: !streamer.disable_notifications,
        }),
        // Every read aloud key off its default (read aloud Task 10).
        read_aloud: flaxative_core::settings::ReadAloudLocal {
            natural_voice: false,
            narrator_voice: Some(flaxative_core::read_aloud::voices::NarratorVoice::BmFable),
            narration: flaxative_core::settings::Narration::CurrentChannel,
        },
        // A day after 2026-12-03 (#1352).
        age_block_until: fluxer_proto::Timestamp::from_unix_millis(1_764_806_400_000),
    }
}

/// [`every_field_set`] with the tray icon off (which turns the tray switches off).
pub fn every_field_set_tray_off() -> LocalSettings {
    let mut settings = every_field_set();
    settings.shell.show_tray_icon = false;
    settings.shell.minimize_to_tray = false;
    settings.shell.close_to_tray = false;
    settings.shell.start_minimized = false;
    settings
}

/// The other half of the variants: the `Option`s that are `Some` in [`every_field_set`] set
/// to their other value where one exists, so a `Some(true)` and a `Some(false)` both pass.
pub fn every_field_set_flipped() -> LocalSettings {
    let mut settings = every_field_set();
    settings.voice_settings.stereo_microphone = Some(true);
    settings.voice_settings.noise_suppression = Some(NoiseSuppressionBackend::None);
    settings.chat.settings.upload_attachments_before_sending = Some(true);
    settings.update.channel = Some(Channel::Stable);
    settings
}
