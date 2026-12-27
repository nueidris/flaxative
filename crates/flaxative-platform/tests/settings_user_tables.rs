//! The user settings' local tables of `settings.toml` (Settings spec §5.4; Settings plan Task 5,
//! written since Task 14): `[appearance]`, `[accessibility]`, `[streamer]` and the `[chat]` key
//! `hide_blocked_messages`, in a temporary directory: written by name, read value by value.

use std::fs;

use flaxative_core::settings::{AccessibilityLocal, AppearanceLocal, ChatLocal, StreamerLocal};
use flaxative_platform::{Paths, settings};
use fluxer_proto::Theme;

const INSTALLATION: &str = "0b0e6f0e-6a53-4c0e-9d0a-3f1f8f1d2c3b";
const TOKEN: &str = "abcdefghijklmnopqrstuvwxyz012345";

fn write(paths: &Paths, text: &str) {
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(settings::file(paths), text).expect("write");
}

fn read(paths: &Paths) -> String {
    fs::read_to_string(settings::file(paths)).expect("read")
}

/// A file with the generated values, so loading it writes nothing back by itself.
fn header() -> String {
    format!("installation_id = \"{INSTALLATION}\"\n\n[status_api]\ntoken = \"{TOKEN}\"\n\n")
}

#[test]
fn file_without_the_tables_loads_defaults() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!("{}[chat]\nhide_crosspost_nudge = true\n", header()),
    );
    let local = settings::load(&paths);
    assert_eq!(*local.appearance, AppearanceLocal::default());
    assert_eq!(*local.accessibility, AccessibilityLocal::default());
    assert_eq!(*local.chat_local, ChatLocal::default());
    assert_eq!(*local.streamer, StreamerLocal::default());
    assert!(local.chat.hide_crosspost_nudge, "[chat] is still read");
}

#[test]
fn round_trip() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let mut local = settings::load(&paths);
    let appearance = AppearanceLocal {
        zoom: 125,
        theme_sync: false,
        local_theme: Theme::Coal,
        // #1500: written only once chosen.
        system_title_bar: Some(true),
        app_font: flaxative_core::settings::local::AppFontKind::System,
    };
    // The three keep switches (Settings plan Task 19) travel with the table.
    let accessibility = AccessibilityLocal {
        sync_reduced_motion: false,
        reduced_motion: true,
        keep_animated_emoji: true,
        keep_gif_auto_play: true,
        keep_sticker_animation: true,
        // Member cosmetics plan Task 23: written only while off.
        show_member_name_styles: false,
        show_community_tags: false,
        smooth_scrolling: false,
    };
    let streamer = StreamerLocal {
        enabled: true,
        auto_enable: true,
        hide_personal_information: false,
        hide_invite_links: false,
        disable_sounds: false,
        disable_notifications: false,
    };
    *local.appearance = appearance;
    *local.accessibility = accessibility;
    local.chat_local.hide_blocked_messages = true;
    local.chat.hide_crosspost_nudge = true;
    *local.streamer = streamer;
    settings::save(&paths, &local).expect("save");
    let text = read(&paths);
    assert!(text.contains("[appearance]"), "{text}");
    assert!(text.contains("zoom = 125"), "{text}");
    assert!(text.contains("local_theme = \"coal\""), "{text}");
    assert!(text.contains("system_title_bar = true"), "{text}");
    assert!(text.contains("app_font = \"system\""), "{text}");
    assert!(text.contains("[accessibility]"), "{text}");
    assert!(
        text.contains("keep_animated_emoji_under_reduced_motion = true"),
        "{text}"
    );
    assert!(text.contains("show_member_name_styles = false"), "{text}");
    assert!(text.contains("smooth_scrolling = false"), "{text}");
    assert!(text.contains("[streamer]"), "{text}");
    assert!(text.contains("hide_blocked_messages = true"), "{text}");

    let loaded = settings::load(&paths);
    assert_eq!(*loaded.appearance, appearance);
    assert_eq!(*loaded.accessibility, accessibility);
    assert!(loaded.chat_local.hide_blocked_messages);
    assert!(
        loaded.chat.hide_crosspost_nudge,
        "the other [chat] keys stay"
    );
    assert_eq!(*loaded.streamer, streamer);

    // "Show member name styles" turned back on (its default) leaves the file without the key.
    let mut on = loaded;
    on.appearance.app_font = flaxative_core::settings::local::AppFontKind::FluxerSans;
    on.accessibility.show_member_name_styles = true;
    on.accessibility.smooth_scrolling = true;
    settings::save(&paths, &on).expect("save");
    let text = read(&paths);
    assert!(!text.contains("show_member_name_styles"), "{text}");
    assert!(!text.contains("smooth_scrolling"), "{text}");
    assert!(!text.contains("app_font"), "{text}");
    assert!(settings::load(&paths).accessibility.show_member_name_styles);
}

#[test]
fn values_are_read_one_by_one() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!(
            "{}[appearance]\nzoom = 900\ntheme_sync = \"no\"\nlocal_theme = \"sepia\"\n\
             from_the_future = true\n\n[accessibility]\nreduced_motion = true\n\n\
             [streamer]\nenabled = 1\nhide_invite_links = false\n",
            header()
        ),
    );
    let local = settings::load(&paths);
    assert_eq!(
        *local.appearance,
        AppearanceLocal {
            zoom: 200,
            ..AppearanceLocal::default()
        },
        "clamped; a wrong type and an unknown theme keep the defaults"
    );
    assert!(local.accessibility.reduced_motion);
    assert!(local.accessibility.sync_reduced_motion);
    assert_eq!(
        *local.streamer,
        StreamerLocal {
            hide_invite_links: false,
            ..StreamerLocal::default()
        }
    );
}

#[test]
fn a_table_that_is_not_a_table_is_the_defaults() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!("appearance = 3\nstreamer = \"on\"\n{}", header()),
    );
    let local = settings::load(&paths);
    assert_eq!(*local.appearance, AppearanceLocal::default());
    assert_eq!(*local.streamer, StreamerLocal::default());
}

/// The resizable popouts' sizes (#414, #395): written to `[chat]` once resized, read back,
/// and a size with a missing or unusable side is not taken.
#[test]
fn popout_sizes_round_trip() {
    use flaxative_core::settings::Popout;
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let mut local = settings::load(&paths);
    settings::save(&paths, &local).expect("save");
    assert!(
        !read(&paths).contains("popout_width"),
        "nothing resized, nothing written"
    );
    local
        .chat_local
        .popout_sizes
        .set(Popout::ExpressionPicker, (640, 700));
    local.chat_local.popout_sizes.set(Popout::Inbox, (620, 880));
    settings::save(&paths, &local).expect("save");
    let text = read(&paths);
    assert!(text.contains("expression_picker_width = 640"), "{text}");
    assert!(text.contains("inbox_popout_height = 880"), "{text}");
    assert!(!text.contains("pins_popout_width"), "{text}");
    let loaded = settings::load(&paths);
    assert_eq!(
        loaded.chat_local.popout_sizes,
        local.chat_local.popout_sizes
    );

    write(
        &paths,
        &format!(
            "{}[chat]\npins_popout_width = 500\ninbox_popout_width = 600\ninbox_popout_height = \"tall\"\n",
            header()
        ),
    );
    let loaded = settings::load(&paths);
    assert_eq!(loaded.chat_local.popout_sizes.pins, None, "no height");
    assert_eq!(
        loaded.chat_local.popout_sizes.inbox, None,
        "a height of the wrong type"
    );
}
