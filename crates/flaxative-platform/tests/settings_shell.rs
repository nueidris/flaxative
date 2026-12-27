//! The `[shell]`, `[keybinds]` and `[notifications]` tables of `settings.toml` (Desktop shell
//! spec §5.4, plan Task 7), in a temporary directory.

use std::fs;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, OnceLock};

use flaxative_core::shell::KeyCombo;
use flaxative_core::shell::settings::{
    InputHookMode, PortalConsent, ShellSettings, StoredKeybinds, StoredNotificationSounds,
};
use flaxative_core::voice::StoredValue;
use flaxative_platform::{Paths, settings};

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

fn combo(code: &str, key: &str) -> KeyCombo {
    KeyCombo {
        code: Some(code.to_owned()),
        key: key.to_owned(),
        ..KeyCombo::default()
    }
}

#[test]
fn file_without_tables_loads_defaults() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(&paths, &format!("sidebar_width = 300\n{}", header()));
    let loaded = settings::load(&paths);
    assert_eq!(*loaded.shell, ShellSettings::default());
    assert_eq!(*loaded.keybinds, StoredKeybinds::default());
    assert_eq!(
        *loaded.notification_sounds,
        StoredNotificationSounds::default()
    );

    // A fresh profile: the same, and the file it writes has the shell's switches.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let fresh = settings::load(&paths);
    assert_eq!(*fresh.shell, ShellSettings::default());
    assert!(fresh.keybinds.stored().is_empty());
    let text = read(&paths);
    assert!(text.contains("[shell]"), "{text}");
    assert!(text.contains("close_to_tray = true"), "{text}");
    assert!(text.contains("autostart = false"), "{text}");
}

#[test]
fn round_trip() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let mut local = settings::load(&paths);
    *local.shell = ShellSettings {
        show_tray_icon: true,
        colored_tray_icon: false,
        dark_taskbar_badge: true,
        minimize_to_tray: true,
        close_to_tray: false,
        start_minimized: true,
        remember_window_state: false,
        autostart: true,
        unread_badge: false,
        input_hook: InputHookMode::Evdev,
        direct_input: true,
        portal_consent: PortalConsent::Declined,
        status_api_control: true,
        disable_builtin_keybinds: true,
    };
    let mouse = KeyCombo {
        key: "Mouse4".to_owned(),
        mouse_button: Some(4),
        global: true,
        ..KeyCombo::default()
    };
    let chord = KeyCombo {
        code: Some("KeyM".to_owned()),
        key: "m".to_owned(),
        ctrl: true,
        alt: true,
        shift: true,
        meta: true,
        global: true,
        ..KeyCombo::default()
    };
    let modifier = KeyCombo {
        code: Some("ShiftLeft".to_owned()),
        key: "Shift".to_owned(),
        shift: true,
        modifier_only: true,
        both_sides: true,
        ..KeyCombo::default()
    };
    local.keybinds.set("voice_toggle_mute", vec![chord, mouse]);
    local.keybinds.set("voice_push_to_talk", vec![modifier]);
    // Unbound by the user: kept as an empty list, not as "the defaults".
    local.keybinds.set("voice_toggle_deafen", Vec::new());
    // An action this version does not know (a newer one's) survives.
    local
        .keybinds
        .set("from_the_future", vec![combo("F13", "F13")]);
    local
        .notification_sounds
        .set("master_volume", StoredValue::Int(150));
    local
        .notification_sounds
        .set("disabled", StoredValue::Bool(true));
    local
        .notification_sounds
        .set("message", StoredValue::Bool(false));
    settings::save(&paths, &local).expect("save");

    let text = read(&paths);
    assert!(text.contains("[shell]"), "{text}");
    assert!(text.contains("[keybinds]"), "{text}");
    assert!(text.contains("[notifications.sounds]"), "{text}");
    assert!(text.contains("input_hook = \"evdev\""), "{text}");
    assert!(text.contains("portal_consent = \"declined\""), "{text}");

    let loaded = settings::load(&paths);
    assert_eq!(loaded.shell, local.shell);
    assert_eq!(loaded.keybinds, local.keybinds);
    assert_eq!(loaded.notification_sounds, local.notification_sounds);
    assert_eq!(loaded.window, local.window, "[window] unchanged");
    assert_eq!(loaded.installation_id, local.installation_id);
    // Saved again, the same file.
    settings::save(&paths, &loaded).expect("save");
    assert_eq!(read(&paths), text);
}

#[test]
fn bad_value_costs_only_itself() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!(
            r#"{}
[window]
w = 1000
h = 700

[shell]
show_tray_icon = "yes"
close_to_tray = false
minimize_to_tray = true
input_hook = "sideways"
portal_consent = 3
autostart = true

[keybinds]
voice_toggle_mute = 3
voice_toggle_deafen = [
    {{ code = "KeyD", key = "d", ctrl = true, shift = true, global = true }},
    {{ code = "KeyX", key = "x", ctrl = "yes" }},
    "not a combo",
    {{ code = "KeyE", key = "e", mouse = 999 }},
    {{ ctrl = true }},
]
voice_push_to_talk = []

[notifications]
unread_badge = false

[notifications.sounds]
master_volume = [1]
disabled = true
message = false
"#,
            header()
        ),
    );
    let loaded = settings::load(&paths);
    let defaults = ShellSettings::default();
    assert!(loaded.shell.show_tray_icon, "a string is not a switch");
    assert!(!loaded.shell.close_to_tray);
    assert!(loaded.shell.minimize_to_tray);
    assert_eq!(loaded.shell.input_hook, defaults.input_hook);
    assert_eq!(loaded.shell.portal_consent, defaults.portal_consent);
    assert!(loaded.shell.autostart);
    assert_eq!(loaded.window.w, 1000);
    assert_eq!(loaded.window.h, 700);

    // Not a list: the action keeps the defaults (no entry). A combo that cannot be read
    // whole is dropped (read as "no Ctrl" it would bind a different, bare key); the others
    // stay.
    assert_eq!(loaded.keybinds.get("voice_toggle_mute"), None);
    let deafen = KeyCombo {
        code: Some("KeyD".to_owned()),
        key: "d".to_owned(),
        ctrl: true,
        shift: true,
        global: true,
        ..KeyCombo::default()
    };
    assert_eq!(
        loaded.keybinds.get("voice_toggle_deafen"),
        Some(&[deafen][..])
    );
    assert_eq!(loaded.keybinds.get("voice_push_to_talk"), Some(&[][..]));

    assert_eq!(loaded.notification_sounds.get("master_volume"), None);
    assert_eq!(
        loaded.notification_sounds.get("disabled"),
        Some(&StoredValue::Bool(true))
    );
    assert_eq!(
        loaded.notification_sounds.get("message"),
        Some(&StoredValue::Bool(false))
    );

    // Tables that are not tables load their defaults and cost nothing else.
    write(
        &paths,
        &format!(
            "shell = 5\nkeybinds = \"x\"\nnotifications = []\nsidebar_width = 333\n{}",
            header()
        ),
    );
    let loaded = settings::load(&paths);
    assert_eq!(*loaded.shell, defaults);
    assert!(loaded.keybinds.stored().is_empty());
    assert!(loaded.notification_sounds.stored().is_empty());
    assert_eq!(loaded.sidebar_width, 333);
    let set_aside = fs::read_dir(&paths.config_dir).expect("dir").any(|entry| {
        entry
            .expect("entry")
            .file_name()
            .to_string_lossy()
            .ends_with(".bad")
    });
    assert!(!set_aside, "the file is not set aside");
}

/// #1538: a file from before the coloured tray icon was on by default has
/// `colored_tray_icon = false` (the old default): it loads coloured, and the next save drops
/// the old name and writes the new one. Turned off under the new name, it stays off.
#[test]
fn old_colored_tray_icon_key_is_not_read() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!(
            "{}[shell]\ncolored_tray_icon = false\nclose_to_tray = false\n",
            header()
        ),
    );
    let loaded = settings::load(&paths);
    assert!(loaded.shell.colored_tray_icon);
    assert!(!loaded.shell.close_to_tray, "the other switches are read");
    settings::save(&paths, &loaded).expect("save");
    let text = read(&paths);
    assert!(text.contains("tray_icon_colored = true"), "{text}");
    assert!(!text.contains("colored_tray_icon"), "{text}");

    write(
        &paths,
        &format!(
            "{}[shell]\ncolored_tray_icon = true\ntray_icon_colored = false\n",
            header()
        ),
    );
    assert!(!settings::load(&paths).shell.colored_tray_icon);
}

#[test]
fn no_tray_icon_normalises_on_load() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!(
            "{}[shell]\nstart_minimized = true\nshow_tray_icon = false\nclose_to_tray = true\nminimize_to_tray = true\n",
            header()
        ),
    );
    let loaded = settings::load(&paths);
    assert!(!loaded.shell.show_tray_icon);
    assert!(!loaded.shell.close_to_tray);
    assert!(!loaded.shell.minimize_to_tray);
    assert!(!loaded.shell.start_minimized);
}

#[test]
fn unknown_keys_ignored() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!(
            r#"{}
[shell]
close_to_tray = false
glow_in_the_dark = true

[shell.future]
x = 1

[keybinds]
voice_toggle_mute = [{{ code = "KeyM", key = "m", ctrl = true, gamepad = 7 }}]

[notifications]
something_new = 1

[notifications.sounds]
disabled = true
nested = {{ a = 1 }}

[future_table]
x = 1
"#,
            header()
        ),
    );
    let loaded = settings::load(&paths);
    assert!(!loaded.shell.close_to_tray);
    assert_eq!(
        loaded.keybinds.get("voice_toggle_mute"),
        Some(
            &[KeyCombo {
                code: Some("KeyM".to_owned()),
                key: "m".to_owned(),
                ctrl: true,
                ..KeyCombo::default()
            }][..]
        )
    );
    assert_eq!(
        loaded.notification_sounds.stored(),
        vec![("disabled", StoredValue::Bool(true))]
    );
}

#[test]
fn previous_version_reads_new_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let mut local = settings::load(&paths);
    local.sidebar_width = 333;
    local.shell.close_to_tray = false;
    local
        .keybinds
        .set("voice_toggle_mute", vec![combo("KeyM", "m")]);
    local
        .notification_sounds
        .set("disabled", StoredValue::Bool(true));
    settings::save(&paths, &local).expect("save");

    let text = read(&paths);
    let previous: previous::SettingsFile =
        toml::from_str(&text).expect("the previous version reads it");
    assert_eq!(previous.sidebar_width, Some(333));
    assert_eq!(
        previous.installation_id.as_deref(),
        Some(local.installation_id.to_string().as_str())
    );
    assert_eq!(
        previous.status_api.token.as_deref(),
        Some(local.status_api.token.as_str())
    );
    assert_eq!(previous.window.w, Some(local.window.w));
}

#[test]
fn ptt_key_migrated_once() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!(
            "{}[voice.settings]\ntransmit_mode = \"push_to_talk\"\nptt_key = \"KeyF\"\n",
            header()
        ),
    );
    let loaded = settings::load(&paths);
    assert_eq!(
        loaded.keybinds.get("voice_push_to_talk"),
        Some(&[combo("KeyF", "f")][..]),
        "the old key becomes the first binding"
    );
    assert_eq!(loaded.voice_settings.ptt_key.as_deref(), Some("KeyF"));
    // Written back at once, so the copy is made once.
    let text = read(&paths);
    assert!(text.contains("[[keybinds.voice_push_to_talk]]"), "{text}");

    // The user then unbinds push-to-talk: the old key is not copied again.
    let mut local = loaded;
    local.keybinds.set("voice_push_to_talk", Vec::new());
    settings::save(&paths, &local).expect("save");
    let loaded = settings::load(&paths);
    assert_eq!(loaded.keybinds.get("voice_push_to_talk"), Some(&[][..]));

    // Other key spellings: digits by their digit, others by their code.
    for (code, key) in [("Digit4", "4"), ("F13", "F13"), ("Backquote", "Backquote")] {
        write(
            &paths,
            &format!("{}[voice.settings]\nptt_key = \"{code}\"\n", header()),
        );
        let loaded = settings::load(&paths);
        assert_eq!(
            loaded.keybinds.get("voice_push_to_talk"),
            Some(&[combo(code, key)][..])
        );
    }

    // No key: nothing to copy, no entry.
    write(&paths, &format!("{}[voice.settings]\n", header()));
    let loaded = settings::load(&paths);
    assert_eq!(loaded.keybinds.get("voice_push_to_talk"), None);
}

#[test]
fn bindings_never_in_debug_or_error() {
    const SECRET: &str = "QwErTyZz";
    let logs = capture_logs();
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let mut local = settings::load(&paths);
    local.keybinds.set(
        "voice_toggle_mute",
        vec![KeyCombo {
            code: Some(format!("Key{SECRET}")),
            key: SECRET.to_owned(),
            ..KeyCombo::default()
        }],
    );
    settings::save(&paths, &local).expect("save");
    let loaded = settings::load(&paths);
    assert_eq!(loaded.keybinds, local.keybinds);
    for debug in [
        format!("{loaded:?}"),
        format!("{:?}", loaded.keybinds),
        format!("{:#?}", loaded.keybinds),
    ] {
        assert!(!debug.contains(SECRET), "{debug}");
    }

    // A file the parser refuses, its error inside a binding: the log names the line, not
    // the text.
    write(
        &paths,
        &format!(
            "{}[keybinds]\nvoice_toggle_mute = [{{ code = \"Key{SECRET}\", key = \"{SECRET}\" ",
            header()
        ),
    );
    let _ = settings::load(&paths);
    // A value of the wrong type in a binding, and in a shell switch.
    write(
        &paths,
        &format!(
            "{}[shell]\nclose_to_tray = \"{SECRET}\"\n[keybinds]\nvoice_toggle_mute = [{{ code = \"Key{SECRET}\", key = \"{SECRET}\", ctrl = \"{SECRET}\" }}]\nvoice_push_to_talk = \"{SECRET}\"\n",
            header()
        ),
    );
    let _ = settings::load(&paths);
    let text = String::from_utf8(logs.lock().expect("logs").clone()).expect("utf-8");
    assert!(
        text.contains("invalid settings file"),
        "the refusal is logged: {text}"
    );
    assert!(!text.contains(SECRET), "{text}");
}

/// Everything logged by this test binary, from the first call on.
fn capture_logs() -> Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    Arc::clone(LOGS.get_or_init(|| {
        let logs = Arc::new(Mutex::new(Vec::new()));
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    }))
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("logs").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A copy of `SettingsFile` as it was before the `[shell]`, `[keybinds]` and
/// `[notifications]` tables (`flaxative-platform/src/settings.rs` at 549892bc), deserialising
/// only.
#[allow(
    dead_code,
    reason = "a copy of the previous shape; only parsing matters"
)]
mod previous {
    use std::collections::BTreeMap;

    use serde::Deserialize;

    #[derive(Debug, Default, Deserialize)]
    pub struct SettingsFile {
        pub instance_url: Option<String>,
        pub installation_id: Option<String>,
        pub sidebar_width: Option<u32>,
        pub notifications_enabled: Option<bool>,
        #[serde(default)]
        pub window: WindowFile,
        #[serde(default)]
        pub status_api: StatusApiFile,
        #[serde(default)]
        pub voice: VoiceFile,
        #[serde(default)]
        pub media: MediaFile,
        #[serde(default)]
        pub update: UpdateFile,
        #[serde(default)]
        pub chat: Option<toml::Value>,
        #[serde(default)]
        pub navigation: Option<toml::Value>,
        #[serde(default)]
        pub rejoin_voice: Option<toml::Value>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct UpdateFile {
        pub channel: Option<toml::Value>,
        pub automatic: Option<toml::Value>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct MediaFile {
        pub volume: Option<toml::Value>,
        pub muted: Option<toml::Value>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct WindowFile {
        pub x: Option<i32>,
        pub y: Option<i32>,
        pub w: Option<u32>,
        pub h: Option<u32>,
        pub maximized: Option<bool>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct StatusApiFile {
        pub enabled: Option<bool>,
        pub token: Option<String>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct VoiceFile {
        pub self_mute: Option<bool>,
        pub self_deaf: Option<bool>,
        #[serde(default)]
        pub local_mutes: Vec<String>,
        #[serde(default)]
        pub volumes: BTreeMap<String, i64>,
        #[serde(default)]
        pub settings: BTreeMap<String, toml::Value>,
        #[serde(default)]
        pub soundboard: SoundboardFile,
        #[serde(default)]
        pub entrance: EntranceFile,
        #[serde(default)]
        pub stream_audio: StreamAudioFile,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct StreamAudioFile {
        pub clock_secs: Option<u64>,
        #[serde(default)]
        pub entries: BTreeMap<String, StreamAudioEntryFile>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct StreamAudioEntryFile {
        pub volume: Option<i64>,
        pub muted: Option<bool>,
        pub last_used_secs: Option<u64>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct EntranceFile {
        #[serde(default)]
        pub mutes: Vec<String>,
        #[serde(default)]
        pub volumes: BTreeMap<String, i64>,
    }

    #[derive(Debug, Default, Deserialize)]
    pub struct SoundboardFile {
        #[serde(default)]
        pub favourites: Vec<String>,
        #[serde(default)]
        pub listener_mutes: Vec<String>,
        #[serde(default)]
        pub synced: bool,
    }
}

#[test]
fn newer_entries_survive_a_save() {
    // A file written by a newer version (#882): a float, an array and a table among the
    // sounds, a sibling of `sounds`, a newer shell switch, a keybind entry this version
    // cannot read and a whole unknown table.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &format!(
            "future_switch = true\n{}\
             [shell]\nclose_to_tray = false\nfuture_shell = 0.5\ncolored_tray_icon = false\n\n\
             [keybinds]\nvoice_toggle_mute = []\nfuture_binding = \"F13\"\n\n\
             [notifications]\nfuture_volume = 0.25\n\n\
             [notifications.sounds]\nmaster_volume = 80\nfuture_float = 0.75\n\
             future_list = [1, 2]\n\n\
             [notifications.sounds.future_table]\nloud = true\n\n\
             [notifications.future_table]\nmode = \"quiet\"\n\n\
             [future]\nkept = [\"a\", \"b\"]\n",
            header()
        ),
    );
    let mut local = settings::load(&paths);
    // One known setting changes.
    local
        .notification_sounds
        .set("master_volume", StoredValue::Int(60));
    local.shell.close_to_tray = true;
    settings::save(&paths, &local).expect("save");

    let saved: toml::Table = read(&paths).parse().expect("valid TOML");
    let get = |path: &[&str]| -> Option<toml::Value> {
        let mut value = toml::Value::Table(saved.clone());
        for key in path {
            value = value.as_table()?.get(*key)?.clone();
        }
        Some(value)
    };
    assert_eq!(get(&["future_switch"]), Some(toml::Value::Boolean(true)));
    assert_eq!(
        get(&["future", "kept"]),
        Some(toml::Value::Array(vec![
            toml::Value::String("a".to_owned()),
            toml::Value::String("b".to_owned()),
        ]))
    );
    assert_eq!(
        get(&["shell", "future_shell"]),
        Some(toml::Value::Float(0.5))
    );
    assert_eq!(
        get(&["shell", "close_to_tray"]),
        Some(toml::Value::Boolean(true))
    );
    assert_eq!(
        get(&["shell", "colored_tray_icon"]),
        None,
        "the retired name is not kept (#1538)"
    );
    assert_eq!(
        get(&["keybinds", "future_binding"]),
        Some(toml::Value::String("F13".to_owned()))
    );
    assert_eq!(
        get(&["keybinds", "voice_toggle_mute"]),
        Some(toml::Value::Array(Vec::new()))
    );
    assert_eq!(
        get(&["notifications", "future_volume"]),
        Some(toml::Value::Float(0.25))
    );
    assert_eq!(
        get(&["notifications", "future_table", "mode"]),
        Some(toml::Value::String("quiet".to_owned()))
    );
    assert_eq!(
        get(&["notifications", "sounds", "master_volume"]),
        Some(toml::Value::Integer(60)),
        "the change is saved"
    );
    assert_eq!(
        get(&["notifications", "sounds", "future_float"]),
        Some(toml::Value::Float(0.75))
    );
    assert_eq!(
        get(&["notifications", "sounds", "future_list"]),
        Some(toml::Value::Array(vec![
            toml::Value::Integer(1),
            toml::Value::Integer(2),
        ]))
    );
    assert_eq!(
        get(&["notifications", "sounds", "future_table", "loud"]),
        Some(toml::Value::Boolean(true))
    );

    // Loaded again, the known values are as saved, and a second save keeps the rest again.
    let again = settings::load(&paths);
    assert_eq!(again.notification_sounds, local.notification_sounds);
    assert_eq!(again.shell, local.shell);
    settings::save(&paths, &again).expect("save");
    let twice: toml::Table = read(&paths).parse().expect("valid TOML");
    assert_eq!(twice, saved);
}

#[test]
fn a_removed_sound_volume_stays_removed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    write(
        &paths,
        &(header()
            + "[notifications.sounds]\nmaster_volume = 80\nsound_volume_mute = 150\n"
            + "sound_volume_future-sound = 40\nsound_volume_deaf = { curve = 3 }\nnested = { a = 1 }\n"),
    );
    let mut local = settings::load(&paths);
    assert_eq!(
        local.notification_sounds.get("sound_volume_mute"),
        Some(&StoredValue::Int(150))
    );
    local.notification_sounds.remove("sound_volume_mute");
    settings::save(&paths, &local).expect("save");

    let saved: toml::Table = read(&paths).parse().expect("valid TOML");
    let sounds = &saved["notifications"]["sounds"];
    assert_eq!(sounds.get("sound_volume_mute"), None);
    assert_eq!(sounds["master_volume"].as_integer(), Some(80));
    assert_eq!(sounds["sound_volume_future-sound"].as_integer(), Some(40));
    assert_eq!(sounds["nested"]["a"].as_integer(), Some(1));
    assert_eq!(sounds["sound_volume_deaf"]["curve"].as_integer(), Some(3));
    assert_eq!(
        settings::load(&paths).notification_sounds,
        local.notification_sounds
    );
}
