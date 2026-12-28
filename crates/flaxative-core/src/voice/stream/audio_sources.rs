//! The Linux "Audio sources" submenu of the stream settings menu and the stream audio rule
//! of a screen, window or capture device share (audio spec §1, §3.3; a device share's rule
//! is [`device_audio`], from lists of its own). Pure functions, ports of the original's
//! `app/utils/LinuxAudioSourceRules.ts` (node → menu items, pattern normalisation),
//! `ScreenShareAudioSummary.ts` (the submenu's label), the picks of
//! `AudioSourcePickerLinux.tsx` and `ScreenShareStartFlow.ts` `buildLinuxNativeAudioRule`.
//!
//! A source is an [`AudioSourceMatch`]: sound-server properties a stream must all have.
//! Keys starting `fluxer.display.` are for the menu only and never reach the routing rule;
//! a sink offered with "Device selection" is the pattern
//! `{fluxer.target.objects: "<serial>\n<node.name>", fluxer.display.name: <name>}`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::voice::port::{AppMatch, AudioMode, AudioNode, AudioRule};
use crate::voice::settings::{
    AudioSourceMatch, DeviceShareAudioMode, LinuxAudioCapture, ScreenShareAudioSourceMode,
    VideoSettings, VoiceSettingChange, WindowShareAudioMode,
};

/// The pattern key naming the sink objects a stream must play to (`serial\nname`).
pub const TARGET_OBJECTS_KEY: &str = "fluxer.target.objects";
/// Pattern keys with this prefix are for the menu only.
pub const DISPLAY_KEY_PREFIX: &str = "fluxer.display.";
/// The name a pattern shows when its node is no longer listed.
pub const DISPLAY_NAME_KEY: &str = "fluxer.display.name";
/// `"true"`: keep the process id and the other volatile keys in the routing rule.
pub const PRESERVE_VOLATILE_IDENTITY_KEY: &str = "fluxer.display.preserveVolatileIdentity";

/// Keys of a playback stream that change from one run of the application to the next,
/// dropped from an application pattern unless it carries the preserve flag.
const VOLATILE_PLAYBACK_KEYS: [&str; 4] = [
    "application.process.id",
    "pipewire.sec.pid",
    "client.id",
    "object.serial",
];

const PLAYBACK_STREAM: &str = "Stream/Output/Audio";
const AUDIO_SINK: &str = "Audio/Sink";

/// Which nodes the submenu offers, from the "Audio settings" switches
/// (`LinuxAudioSourceFilterOptions`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AudioSourceFilter {
    /// "Granular selection".
    pub granular: bool,
    /// "Device selection".
    pub device_select: bool,
    /// "Ignore virtual".
    pub ignore_virtual: bool,
}

impl From<&LinuxAudioCapture> for AudioSourceFilter {
    fn from(capture: &LinuxAudioCapture) -> Self {
        Self {
            granular: capture.granular_select,
            device_select: capture.device_select,
            ignore_virtual: capture.ignore_virtual,
        }
    }
}

/// One checkbox of the "Include apps" or "Exclude from system" group.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AudioSourceItem {
    pub name: String,
    /// What checking it adds to the list.
    pub pattern: AudioSourceMatch,
}

/// A property, `None` when missing or empty (the original's truthiness checks).
fn present<'a>(props: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    props
        .get(key)
        .map(String::as_str)
        .filter(|value| !value.is_empty())
}

fn first_present<'a>(props: &'a BTreeMap<String, String>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| present(props, key))
}

fn with(base: &AudioSourceMatch, extra: &[(&str, &str)]) -> AudioSourceMatch {
    let mut pattern = base.clone();
    for (key, value) in extra {
        pattern.0.insert((*key).to_owned(), (*value).to_owned());
    }
    pattern
}

/// The menu items one node gives (`mapLinuxAudioNodeToItems`): a playback stream by its
/// application name; with granular selection also by node name or binary, a `(pid)`, a
/// `[media.name]` and a `[media.class]` item; with device selection a sink as a target
/// pattern. Video and MIDI nodes, and virtual ones with "Ignore virtual", give none.
#[must_use]
pub fn items_for_node(node: &AudioNode, filter: AudioSourceFilter) -> Vec<AudioSourceItem> {
    let props = &node.0;
    let media_class = present(props, "media.class");
    if media_class.is_some_and(|class| class.contains("Video") || class.contains("Midi")) {
        return Vec::new();
    }
    if filter.ignore_virtual && props.get("node.virtual").is_some_and(|v| v == "true") {
        return Vec::new();
    }
    let pretty_name = first_present(
        props,
        &[
            "application.name",
            "node.description",
            "node.nick",
            "media.title",
            "media.name",
            "node.name",
        ],
    );
    if media_class == Some(AUDIO_SINK) {
        if !filter.device_select {
            return Vec::new();
        }
        let Some(device_name) = first_present(
            props,
            &[
                "node.description",
                "node.nick",
                "node.name",
                "object.serial",
            ],
        ) else {
            return Vec::new();
        };
        let mut objects: Vec<&str> = Vec::new();
        for value in [present(props, "object.serial"), present(props, "node.name")]
            .into_iter()
            .flatten()
        {
            if !objects.contains(&value) {
                objects.push(value);
            }
        }
        if objects.is_empty() {
            return Vec::new();
        }
        return vec![AudioSourceItem {
            name: device_name.to_owned(),
            pattern: AudioSourceMatch::from_props([
                (TARGET_OBJECTS_KEY, objects.join("\n").as_str()),
                (DISPLAY_NAME_KEY, device_name),
            ]),
        }];
    }
    if media_class.is_some_and(|class| class != PLAYBACK_STREAM) {
        return Vec::new();
    }
    if !filter.device_select && present(props, "device.id").is_some() {
        return Vec::new();
    }
    let mut items = Vec::new();
    let app_name = present(props, "application.name");
    if let Some(app_name) = app_name {
        items.push(AudioSourceItem {
            name: pretty_name.unwrap_or(app_name).to_owned(),
            pattern: AudioSourceMatch::from_props([("application.name", app_name)]),
        });
    }
    if !filter.granular {
        return items;
    }
    if app_name.is_none() {
        for key in ["node.name", "application.process.binary"] {
            if let Some(value) = present(props, key) {
                items.push(AudioSourceItem {
                    name: pretty_name.unwrap_or(value).to_owned(),
                    pattern: AudioSourceMatch::from_props([(key, value)]),
                });
            }
        }
    }
    let Some(first) = items.first().cloned() else {
        return items;
    };
    // `??`: an empty process id hides `pipewire.sec.pid`, as in the original.
    let pid = props
        .get("application.process.id")
        .or_else(|| props.get("pipewire.sec.pid"))
        .map(String::as_str)
        .filter(|pid| !pid.is_empty());
    if let Some(pid) = pid
        && first
            .pattern
            .0
            .get("application.process.id")
            .map(String::as_str)
            != Some(pid)
    {
        items.push(AudioSourceItem {
            name: format!("{} ({pid})", first.name),
            pattern: with(
                &first.pattern,
                &[
                    ("application.process.id", pid),
                    (PRESERVE_VOLATILE_IDENTITY_KEY, "true"),
                ],
            ),
        });
    }
    if let Some(media_name) = present(props, "media.name") {
        items.push(AudioSourceItem {
            name: format!("{} [{media_name}]", first.name),
            pattern: with(&first.pattern, &[("media.name", media_name)]),
        });
    }
    if let Some(class) = media_class {
        items.push(AudioSourceItem {
            name: format!("{} [{class}]", first.name),
            pattern: with(&first.pattern, &[("media.class", class)]),
        });
    }
    items
}

/// The checkboxes of a group: the items of every node, each name and pattern once
/// (`uniqueLinuxAudioSourceItems`), then the `selected` patterns no item has, named by
/// [`display_name`] (`withSelectedLinuxAudioSources`), so that a choice can be unchecked
/// after its application stopped playing.
#[must_use]
pub fn menu_items(
    nodes: &[AudioNode],
    filter: AudioSourceFilter,
    selected: &[AudioSourceMatch],
) -> Vec<AudioSourceItem> {
    let mut items: Vec<AudioSourceItem> = Vec::new();
    for item in nodes.iter().flat_map(|node| items_for_node(node, filter)) {
        if !items.contains(&item) {
            items.push(item);
        }
    }
    let missing: Vec<AudioSourceItem> = selected
        .iter()
        .filter(|source| !items.iter().any(|item| item.pattern == **source))
        .map(|source| AudioSourceItem {
            name: display_name(source).unwrap_or_else(|| json_object(&source.0)),
            pattern: source.clone(),
        })
        .collect();
    items.extend(missing);
    items
}

/// The name of a selected pattern (`getLinuxAudioSourceDisplayName`): its application
/// name, its display name, or its node name.
#[must_use]
pub fn display_name(source: &AudioSourceMatch) -> Option<String> {
    ["application.name", DISPLAY_NAME_KEY, "node.name"]
        .iter()
        .find_map(|key| source.0.get(*key))
        .cloned()
}

/// The pattern as the original's `JSON.stringify` writes it: the last-resort name.
fn json_object(props: &BTreeMap<String, String>) -> String {
    fn quoted(out: &mut String, text: &str) {
        out.push('"');
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                c if u32::from(c) < 0x20 => {
                    let _ = write!(out, "\\u{:04x}", u32::from(c));
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }
    let mut out = String::from("{");
    for (index, (key, value)) in props.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        quoted(&mut out, key);
        out.push(':');
        quoted(&mut out, value);
    }
    out.push('}');
    out
}

/// One pattern as the routing rule takes it (`toNativeLinuxAudioPattern`), `None` when
/// nothing routable is left.
fn routable(pattern: &AudioSourceMatch) -> Option<BTreeMap<String, String>> {
    let mut next: BTreeMap<String, String> = pattern
        .0
        .iter()
        .filter(|(key, _)| !key.starts_with(DISPLAY_KEY_PREFIX))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let preserve = pattern
        .0
        .get(PRESERVE_VOLATILE_IDENTITY_KEY)
        .is_some_and(|value| value == "true");
    if !preserve
        && present(&next, "application.name").is_some()
        && !next.contains_key(TARGET_OBJECTS_KEY)
    {
        for key in VOLATILE_PLAYBACK_KEYS {
            next.remove(key);
        }
    }
    (!next.is_empty()).then_some(next)
}

/// The patterns as the routing rule takes them (`toNativeLinuxAudioPatterns`): without the
/// `fluxer.display.*` keys and, for an application pattern without the preserve flag or a
/// sink target, without the volatile keys (process id, `pipewire.sec.pid`, `client.id`,
/// `object.serial`); a pattern with nothing left is dropped.
#[must_use]
pub fn routable_patterns(patterns: &[AudioSourceMatch]) -> Vec<BTreeMap<String, String>> {
    patterns.iter().filter_map(routable).collect()
}

/// What the "Audio sources" submenu's label says the stream audio of a screen share is
/// (`ScreenShareAudioSummary.ts:114-168`, display shares).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AudioSummary {
    /// "No audio".
    NoAudio,
    /// "Entire system".
    EntireSystem,
    /// The name of the one source captured.
    Source(String),
    /// One source without a name: "Custom".
    Custom,
    /// "N apps".
    Apps(usize),
    /// "Shared window": an application share's own sound.
    SharedWindow,
}

impl AudioSummary {
    /// The text after "Audio sources: ".
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::NoAudio => "No audio".to_owned(),
            Self::EntireSystem => "Entire system".to_owned(),
            Self::Source(name) => name.clone(),
            Self::Custom => "Custom".to_owned(),
            Self::Apps(1) => "1 app".to_owned(),
            Self::Apps(count) => format!("{count} apps"),
            Self::SharedWindow => "Shared window".to_owned(),
        }
    }
}

/// The summary of the stream audio settings (`resolveScreenShareAudioSummary`): "none" is
/// no audio; "specific" with routable sources names them; anything else is the system.
#[must_use]
pub fn audio_summary(video: &VideoSettings) -> AudioSummary {
    if video.audio_source_mode == ScreenShareAudioSourceMode::None {
        return AudioSummary::NoAudio;
    }
    if video.audio_source_mode != ScreenShareAudioSourceMode::Specific {
        return AudioSummary::EntireSystem;
    }
    sources_summary(&video.audio_include_sources).unwrap_or(AudioSummary::EntireSystem)
}

/// The summary of picked sources, `None` when none is routable.
pub(crate) fn sources_summary(include: &[AudioSourceMatch]) -> Option<AudioSummary> {
    let mut selected = include.iter().filter(|source| routable(source).is_some());
    let first = selected.next()?;
    Some(match selected.count() {
        0 => display_name(first).map_or(AudioSummary::Custom, AudioSummary::Source),
        more => AudioSummary::Apps(more + 1),
    })
}

/// `list` with `source` added at the end, or removed when it is there.
fn toggled(list: &[AudioSourceMatch], source: &AudioSourceMatch) -> Vec<AudioSourceMatch> {
    if list.contains(source) {
        list.iter()
            .filter(|entry| *entry != source)
            .cloned()
            .collect()
    } else {
        let mut next = list.to_vec();
        next.push(source.clone());
        next
    }
}

/// Checking or unchecking an "Include apps" item (`handleToggleApp`): the list changes,
/// and the mode is "specific" while the list has entries, "system" once it is empty.
#[must_use]
pub fn toggle_include(video: &VideoSettings, source: &AudioSourceMatch) -> Vec<VoiceSettingChange> {
    let next = toggled(&video.audio_include_sources, source);
    let mode = if next.is_empty() {
        ScreenShareAudioSourceMode::System
    } else {
        ScreenShareAudioSourceMode::Specific
    };
    vec![
        VoiceSettingChange::AudioSourceMode(mode),
        VoiceSettingChange::AudioIncludeSources(next),
    ]
}

/// Checking or unchecking an "Exclude from system" item (`handleToggleExcludeApp`): only
/// the exclude list changes.
#[must_use]
pub fn toggle_exclude(video: &VideoSettings, source: &AudioSourceMatch) -> Vec<VoiceSettingChange> {
    vec![VoiceSettingChange::AudioExcludeSources(toggled(
        &video.audio_exclude_sources,
        source,
    ))]
}

/// The "Entire system audio" radio (`handlePickSystem`): mode "system", include list
/// emptied.
#[must_use]
pub fn pick_system() -> Vec<VoiceSettingChange> {
    vec![
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::System),
        VoiceSettingChange::AudioIncludeSources(Vec::new()),
    ]
}

/// The "None" radio (`handlePickNone`): mode "none", include list emptied.
#[must_use]
pub fn pick_none() -> Vec<VoiceSettingChange> {
    vec![
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::None),
        VoiceSettingChange::AudioIncludeSources(Vec::new()),
    ]
}

/// The stream audio rule of a screen share, or of whatever the system picker gives
/// (`buildLinuxNativeAudioRule`; audio spec §3.3): `None` in mode "none"; in mode
/// "specific" with routable sources, those as [`AppMatch::Props`] (and hardware devices
/// allowed when one is a sink target); otherwise the system mix without the exclude list.
/// The switches come from [`VideoSettings::linux_capture`]. Whether the share carries
/// sound at all (`share_desktop_audio`) is the caller's.
#[must_use]
pub fn screen_share_rule(video: &VideoSettings) -> Option<AudioRule> {
    let system = || system_rule(video, &video.audio_exclude_sources);
    match video.audio_source_mode {
        ScreenShareAudioSourceMode::None => None,
        ScreenShareAudioSourceMode::Specific => {
            Some(sources_rule(video, &video.audio_include_sources, &[]).unwrap_or_else(system))
        }
        ScreenShareAudioSourceMode::System => Some(system()),
    }
}

/// The applications of a quick share's game (Game activity spec §10; *spikes §3.2*): its
/// processes and their children ([`AppMatch::Pid`], right for a game of a native Steam, whose
/// container shares the host's process ids, and for Proton, whose Wine processes are the
/// game's children), then, for a game added by hand, its executable's name
/// ([`AppMatch::Binary`], for a Flatpak game whose ids are the sandbox's). Empty when there
/// is nothing to match.
#[must_use]
pub fn game_apps(pids: &[u32], exe: Option<&str>) -> Vec<AppMatch> {
    let mut apps: Vec<AppMatch> = Vec::new();
    for pid in pids.iter().copied().filter(|pid| *pid != 0) {
        if !apps.contains(&AppMatch::Pid(pid)) {
            apps.push(AppMatch::Pid(pid));
        }
    }
    if let Some(exe) = exe.map(str::trim).filter(|exe| !exe.is_empty()) {
        apps.push(AppMatch::Binary(exe.to_owned()));
    }
    apps
}

/// The rule that sends only `apps`, with the settings' Linux switches, without `exclude`.
fn apps_rule(
    video: &VideoSettings,
    apps: Vec<AppMatch>,
    exclude: &[AudioSourceMatch],
) -> AudioRule {
    let capture = &video.linux_capture;
    AudioRule {
        mode: AudioMode::Applications(apps),
        only_speakers: capture.only_speakers,
        only_default_speakers: capture.only_default_speakers,
        ignore_devices: capture.ignore_devices,
        ignore_input_media: capture.ignore_input_media,
        ignore_virtual: capture.ignore_virtual,
        exclude: routable_patterns(exclude),
    }
}

/// The system mix without this client and without `exclude`.
fn system_rule(video: &VideoSettings, exclude: &[AudioSourceMatch]) -> AudioRule {
    AudioRule {
        mode: AudioMode::System,
        ..apps_rule(video, Vec::new(), exclude)
    }
}

/// The rule that sends only the picked `include` sources, `None` when none is routable. A
/// picked sink is a hardware device, so those are not ignored then.
fn sources_rule(
    video: &VideoSettings,
    include: &[AudioSourceMatch],
    exclude: &[AudioSourceMatch],
) -> Option<AudioRule> {
    let include = routable_patterns(include);
    if include.is_empty() {
        return None;
    }
    let targets_a_device = include
        .iter()
        .any(|pattern| pattern.contains_key(TARGET_OBJECTS_KEY));
    let apps = include.into_iter().map(AppMatch::Props).collect();
    let mut rule = apps_rule(video, apps, exclude);
    rule.ignore_devices &= !targets_a_device;
    Some(rule)
}

/// The stream audio of a quick share's game: only the game's sound ([`game_apps`]), chosen
/// without asking. `None` when there is nothing to match (no process and no name).
#[must_use]
pub fn game_rule(video: &VideoSettings, pids: &[u32], exe: Option<&str>) -> Option<AudioRule> {
    let apps = game_apps(pids, exe);
    (!apps.is_empty()).then(|| apps_rule(video, apps, &video.audio_exclude_sources))
}

/// What a share's stream audio sends, in words a log or a menu can say without naming any
/// application.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioTarget {
    /// No stream audio.
    None,
    /// Everything the system plays, except this client (and the exclude list).
    EntireSystem,
    /// The applications the user picked in the stream audio menu.
    ChosenApplications,
    /// The shared application only: the window's process (and its children), or the game.
    SharedApplication,
}

/// Why a share's stream audio is what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioReason {
    /// A screen, or whatever the system's picker chose (which the client is not told): the
    /// screen share audio settings.
    ScreenShare,
    /// The sound switch of the share's kind is off.
    SoundOff,
    /// A window whose process the system tells: its application.
    SharedWindow,
    /// "Stream <game>": the game's processes.
    QuickShareGame,
    /// An application share whose application is not known (a window without a process
    /// id): the whole system, as before.
    ApplicationUnknown,
    /// The shared application's sound could not be captured: the whole system instead.
    ApplicationSoundFailed,
    /// The user chose "Entire system audio" or applications for window shares.
    WindowSetting,
    /// The user chose "Entire system audio" or applications for device shares.
    DeviceSetting,
}

/// A share's stream audio: the rule the capture gets (`None`: no stream audio), what it
/// sends and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareAudio {
    pub rule: Option<AudioRule>,
    pub target: AudioTarget,
    pub reason: AudioReason,
}

impl ShareAudio {
    fn off() -> Self {
        Self {
            rule: None,
            target: AudioTarget::None,
            reason: AudioReason::SoundOff,
        }
    }
}

/// The stream audio of a screen share, or of whatever the system's picker chose
/// ([`screen_share_rule`] while `share_desktop_audio` is on).
#[must_use]
pub fn screen_audio(video: &VideoSettings) -> ShareAudio {
    if !video.share_desktop_audio {
        return ShareAudio::off();
    }
    let rule = screen_share_rule(video);
    let target = match (&rule, video.audio_source_mode) {
        (None, _) => AudioTarget::None,
        (Some(rule), _) if matches!(rule.mode, AudioMode::Applications(_)) => {
            AudioTarget::ChosenApplications
        }
        _ => AudioTarget::EntireSystem,
    };
    ShareAudio {
        rule,
        target,
        reason: AudioReason::ScreenShare,
    }
}

/// Which application an application share shows, as far as the client knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SharedApplication {
    /// A window of this process (from the window list: Windows, X11, KDE's own list).
    Window(u32),
    /// "Stream <game>": the game's processes and, for a game added by hand, its name.
    Game { pids: Vec<u32>, exe: Option<String> },
    /// Not known (a window without a process id), or its sound could not be captured.
    Unknown { failed: bool },
}

/// The stream audio of an application share (a window, or the game of "Stream <game>"),
/// while `share_app_audio` is on: with the window setting "Shared window audio" (the
/// default) the application's own sound — its process tree ([`AppMatch::Pid`]), for a game
/// [`game_apps`] — or, when the application is not known, the whole system as before;
/// "Entire system audio" the system mix; picked applications those
/// ([`WindowShareAudioMode::Specific`] with routable entries, else the shared window's).
#[must_use]
pub fn application_audio(video: &VideoSettings, app: &SharedApplication) -> ShareAudio {
    if !video.share_app_audio {
        return ShareAudio::off();
    }
    let exclude = &video.audio_exclude_sources;
    let shared = || {
        let (apps, reason) = match app {
            SharedApplication::Window(pid) if *pid != 0 => {
                (vec![AppMatch::Pid(*pid)], AudioReason::SharedWindow)
            }
            SharedApplication::Game { pids, exe } => {
                (game_apps(pids, exe.as_deref()), AudioReason::QuickShareGame)
            }
            SharedApplication::Unknown { failed: true } => {
                (Vec::new(), AudioReason::ApplicationSoundFailed)
            }
            _ => (Vec::new(), AudioReason::ApplicationUnknown),
        };
        if apps.is_empty() {
            let reason = if reason == AudioReason::ApplicationSoundFailed {
                reason
            } else {
                AudioReason::ApplicationUnknown
            };
            return ShareAudio {
                rule: Some(system_rule(video, exclude)),
                target: AudioTarget::EntireSystem,
                reason,
            };
        }
        ShareAudio {
            rule: Some(apps_rule(video, apps, exclude)),
            target: AudioTarget::SharedApplication,
            reason,
        }
    };
    match video.window_audio_mode {
        WindowShareAudioMode::SharedWindow => shared(),
        WindowShareAudioMode::System => ShareAudio {
            rule: Some(system_rule(video, exclude)),
            target: AudioTarget::EntireSystem,
            reason: AudioReason::WindowSetting,
        },
        WindowShareAudioMode::Specific => {
            match sources_rule(video, &video.window_audio_include_sources, exclude) {
                None => shared(),
                Some(rule) => ShareAudio {
                    rule: Some(rule),
                    target: AudioTarget::ChosenApplications,
                    reason: AudioReason::WindowSetting,
                },
            }
        }
    }
}

/// The stream audio of a capture device share whose sound is not an audio input (Linux):
/// the picked applications or the system mix, from the device share's own lists. `None`
/// when it is an input (the line input's part), when the sound switch is off, and when no
/// picked application can be routed: that share is silent, never the whole system.
#[must_use]
pub fn device_audio(video: &VideoSettings) -> Option<ShareAudio> {
    if !video.share_device_audio {
        return None;
    }
    let (rule, target) = match video.device_audio_mode {
        DeviceShareAudioMode::Device | DeviceShareAudioMode::Microphone => return None,
        DeviceShareAudioMode::System => (
            system_rule(video, &video.device_audio_exclude_sources),
            AudioTarget::EntireSystem,
        ),
        DeviceShareAudioMode::Apps => (
            sources_rule(video, &video.device_audio_include_sources, &[])?,
            AudioTarget::ChosenApplications,
        ),
    };
    Some(ShareAudio {
        rule: Some(rule),
        target,
        reason: AudioReason::DeviceSetting,
    })
}

/// The applications a device share's menu shows as picked: none unless the mode is
/// [`DeviceShareAudioMode::Apps`].
#[must_use]
pub fn device_include_sources(video: &VideoSettings) -> &[AudioSourceMatch] {
    if video.device_audio_mode == DeviceShareAudioMode::Apps {
        &video.device_audio_include_sources
    } else {
        &[]
    }
}

/// "Entire system audio" in a device share's menu.
#[must_use]
pub fn pick_device_system() -> Vec<VoiceSettingChange> {
    vec![VoiceSettingChange::DeviceAudioMode(
        DeviceShareAudioMode::System,
    )]
}

/// Checking or unchecking an "Include apps" item in a device share's menu. The list goes
/// first, so that a running share never sends the applications picked before. Without a
/// picked application the share is silent.
#[must_use]
pub fn toggle_device_include(
    video: &VideoSettings,
    source: &AudioSourceMatch,
) -> Vec<VoiceSettingChange> {
    vec![
        VoiceSettingChange::DeviceAudioIncludeSources(toggled(
            device_include_sources(video),
            source,
        )),
        VoiceSettingChange::DeviceAudioMode(DeviceShareAudioMode::Apps),
    ]
}

/// Checking or unchecking an "Exclude from system" item in a device share's menu.
#[must_use]
pub fn toggle_device_exclude(
    video: &VideoSettings,
    source: &AudioSourceMatch,
) -> Vec<VoiceSettingChange> {
    vec![VoiceSettingChange::DeviceAudioExcludeSources(toggled(
        &video.device_audio_exclude_sources,
        source,
    ))]
}

/// "Shared window audio" in an application share's menu: the window setting back to the
/// shared application, picked applications kept for later.
#[must_use]
pub fn pick_window_shared() -> Vec<VoiceSettingChange> {
    vec![VoiceSettingChange::WindowAudioMode(
        WindowShareAudioMode::SharedWindow,
    )]
}

/// "Entire system audio" in an application share's menu: for window shares only (the
/// screen share setting is left as it is).
#[must_use]
pub fn pick_window_system() -> Vec<VoiceSettingChange> {
    vec![VoiceSettingChange::WindowAudioMode(
        WindowShareAudioMode::System,
    )]
}

/// Checking or unchecking an "Include apps" item in an application share's menu: the
/// window list changes; the mode is "specific" while it has entries, the shared window's
/// once it is empty.
#[must_use]
pub fn toggle_window_include(
    video: &VideoSettings,
    source: &AudioSourceMatch,
) -> Vec<VoiceSettingChange> {
    let next = toggled(&video.window_audio_include_sources, source);
    let mode = if next.is_empty() {
        WindowShareAudioMode::SharedWindow
    } else {
        WindowShareAudioMode::Specific
    };
    vec![
        VoiceSettingChange::WindowAudioMode(mode),
        VoiceSettingChange::WindowAudioIncludeSources(next),
    ]
}

/// What the "Audio sources" label of an application share says (after "Audio sources: "):
/// "Shared window", "Entire system", or the picked applications as for a screen.
#[must_use]
pub fn window_audio_summary(video: &VideoSettings) -> AudioSummary {
    match video.window_audio_mode {
        WindowShareAudioMode::System => AudioSummary::EntireSystem,
        WindowShareAudioMode::Specific => sources_summary(&video.window_audio_include_sources)
            .unwrap_or(AudioSummary::SharedWindow),
        WindowShareAudioMode::SharedWindow => AudioSummary::SharedWindow,
    }
}
