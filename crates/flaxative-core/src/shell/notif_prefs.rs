//! Settings → Notifications (Desktop shell spec §9, §3 rows 57–59; plan Task 14): the push
//! notification inactive timeout, the reply mention preference and the notification sounds.
//!
//! As the original (`notifications_tab/{Notifications,PushSettings,MentionPreferenceTab,
//! NotificationsTabSounds}.tsx`, `feat/ui/state/Sound.ts`, `feat/notification/utils/
//! SoundLabels.ts`):
//!
//! - "Push notification inactive timeout" is the account's `afk_timeout`, 1–10 minutes, written
//!   as `PATCH /users/@me/settings {afk_timeout}` in seconds
//!   ([`NotificationPrefsAction::SetAfkTimeout`]). The presence shows it at once and puts it
//!   back when the write fails, as it does the status (`presence`).
//! - The mention preference is the user's [`MentionReplyFlags`] (0 none, 1 prefer the mention, 2
//!   prefer none, 5 and 6 the same with no warning), written whole as
//!   `PATCH /users/@me {mention_flags}`
//!   ([`NotificationPrefsAction::SetMentionPreference`]): shown at once, the answer is the
//!   user as changed, and a failed write puts the server's value back and says why in a toast.
//! - The sounds ([`NotificationPrefs`]) are machine-local (the `[notifications.sounds]` table):
//!   a master volume of 0–200 % (100 by default), "Disable all notification sounds" (which
//!   keeps the per-sound switches), a switch per sound and optional per-cue volume that
//!   replaces the master. The original syncs them through its synced preferences; the
//!   client keeps them on the machine (spec §5.4).
//!
//! The table is stored once, as Task 7's carrier
//! [`LocalSettings::notification_sounds`](crate::persist::LocalSettings::notification_sounds),
//! which `flaxative-platform` reads and writes and which keeps every name, known or not.
//! [`NotificationPrefs`] is a view of it ([`NotificationPrefs::from_stored`]), never stored;
//! a change goes back through [`NotificationPrefsAction::apply_to`], which writes only the
//! name it changes, so that a newer version's names survive this one's save.
//!
//! The sounds are the bundled ones the client plays today ([`NotificationSound::ALL`], one per
//! [`Chime`]): every [`AudioCommand::PlayChime`] the store emits passes [`sound_volume`] once
//! the reducers ran ([`follow`]), which drops it while its sound is off or the system does not
//! let sounds play, and plays it at its own volume or the master ([`AudioCommand::PlayChimeAt`])
//! when that is not 100 %. Whole-pack audition intentionally uses master gain for every cue.
//! The original's message sounds are not played by the client yet, so they have
//! no switch. "User starts streaming" and "User stops streaming" (#1527) are the client's own:
//! the original plays no sound for others' streams; their names are new, after the original's.

use std::collections::{BTreeMap, BTreeSet};

use fluxer_proto::models::{MentionReplyFlags, UserPatch};

use crate::app::App;
use crate::client::ClientView;
use crate::effect::{ApiRequest, Effect, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::machine::Machine;
use crate::profile_edit::refusal_text;
use crate::selectors::profile::PRODUCT_NAME;
use crate::shell::ShellAction;
use crate::shell::settings::StoredNotificationSounds;
use crate::voice::{AudioCommand, Chime, NotificationSoundPack, StoredValue};

/// The master volume the sounds play at by default, in percent (`DEFAULT_MASTER_VOLUME`).
pub const MASTER_VOLUME_DEFAULT: u8 = 100;
/// The highest master volume, in percent (`MAX_VOLUME_PERCENT`).
pub const MASTER_VOLUME_MAX: u8 = 200;
/// The marks under the master volume slider, in percent.
pub const MASTER_VOLUME_MARKERS: [u8; 5] = [0, 50, 100, 150, 200];
/// The shortest inactive timeout the page offers, in minutes (`PushSettings.tsx`).
pub const AFK_TIMEOUT_MINUTES_MIN: u8 = 1;
/// The longest inactive timeout the page offers, in minutes.
pub const AFK_TIMEOUT_MINUTES_MAX: u8 = 10;

/// A sound the client plays, with its switch in Settings → Notifications → Sounds. The
/// registry is append-only: a new sound goes at the end of [`NotificationSound::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NotificationSound {
    Mute,
    Unmute,
    Deafen,
    Undeafen,
    UserJoin,
    UserLeave,
    UserMove,
    ViewerJoin,
    ViewerLeave,
    VoiceDisconnect,
    IncomingCall,
    ScreenShareStart,
    ScreenShareStop,
    /// This client turned its camera on (Camera plan, Task 5; its switch row is Task 15's).
    CameraOn,
    CameraOff,
    /// Someone else in this client's channel started streaming (#1527, a Flaxative addition).
    UserStreamStart,
    /// A stream of someone else in this client's channel ended (#1527).
    UserStreamStop,
}

impl NotificationSound {
    /// Every sound the client plays, in the order of the original's list (`SoundLabels.ts`).
    pub const ALL: [Self; 17] = [
        Self::Mute,
        Self::Unmute,
        Self::Deafen,
        Self::Undeafen,
        Self::UserJoin,
        Self::UserLeave,
        Self::UserMove,
        Self::ViewerJoin,
        Self::ViewerLeave,
        Self::VoiceDisconnect,
        Self::IncomingCall,
        Self::ScreenShareStart,
        Self::ScreenShareStop,
        Self::CameraOn,
        Self::CameraOff,
        Self::UserStreamStart,
        Self::UserStreamStop,
    ];

    /// The original's name of the sound (`SoundType` of `SoundUtils.ts`), which is also its
    /// switch's name in the settings file.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mute => "mute",
            Self::Unmute => "unmute",
            Self::Deafen => "deaf",
            Self::Undeafen => "undeaf",
            Self::UserJoin => "user-join",
            Self::UserLeave => "user-leave",
            Self::UserMove => "user-move",
            Self::ViewerJoin => "viewer-join",
            Self::ViewerLeave => "viewer-leave",
            Self::VoiceDisconnect => "voice-disconnect",
            Self::IncomingCall => "incoming-ring",
            Self::ScreenShareStart => "screen-share-start",
            Self::ScreenShareStop => "screen-share-stop",
            Self::CameraOn => "camera-on",
            Self::CameraOff => "camera-off",
            Self::UserStreamStart => "user-stream-start",
            Self::UserStreamStop => "user-stream-stop",
        }
    }

    /// The sound with this name; `None` for anything else.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sound| sound.as_str() == name)
    }

    /// The label of its switch (`SoundLabels.ts`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Mute => "Voice mute",
            Self::Unmute => "Voice unmute",
            Self::Deafen => "Voice deafen",
            Self::Undeafen => "Voice undeafen",
            Self::UserJoin => "User joins channel",
            Self::UserLeave => "User leaves channel",
            Self::UserMove => "User moves channel",
            Self::ViewerJoin => "Viewer joins stream",
            Self::ViewerLeave => "Viewer leaves stream",
            Self::VoiceDisconnect => "Voice disconnected",
            Self::IncomingCall => "Incoming call",
            Self::ScreenShareStart => "Screen share start",
            Self::ScreenShareStop => "Screen share stop",
            Self::CameraOn => "Camera on",
            Self::CameraOff => "Camera off",
            Self::UserStreamStart => "User starts streaming",
            Self::UserStreamStop => "User stops streaming",
        }
    }

    /// Whether the list shows it before "Show more sound effects" (`COMMON_SOUND_TYPES`).
    #[must_use]
    pub const fn common(self) -> bool {
        matches!(
            self,
            Self::Mute | Self::Unmute | Self::Deafen | Self::Undeafen | Self::IncomingCall
        )
    }

    /// The bundled sound it plays.
    #[must_use]
    pub const fn chime(self) -> Chime {
        match self {
            Self::Mute => Chime::Mute,
            Self::Unmute => Chime::Unmute,
            Self::Deafen => Chime::Deafen,
            Self::Undeafen => Chime::Undeafen,
            Self::UserJoin => Chime::UserJoin,
            Self::UserLeave => Chime::UserLeave,
            Self::UserMove => Chime::UserMove,
            Self::ViewerJoin => Chime::ViewerJoin,
            Self::ViewerLeave => Chime::ViewerLeave,
            Self::VoiceDisconnect => Chime::VoiceDisconnect,
            Self::IncomingCall => Chime::IncomingCall,
            Self::ScreenShareStart => Chime::ScreenShareStart,
            Self::ScreenShareStop => Chime::ScreenShareStop,
            Self::CameraOn => Chime::CameraOn,
            Self::CameraOff => Chime::CameraOff,
            Self::UserStreamStart => Chime::UserStreamStart,
            Self::UserStreamStop => Chime::UserStreamStop,
        }
    }

    /// The switch a bundled sound answers to. Exhaustive: a new [`Chime`] needs its sound.
    #[must_use]
    pub const fn of_chime(chime: Chime) -> Self {
        match chime {
            Chime::Mute => Self::Mute,
            Chime::Unmute => Self::Unmute,
            Chime::Deafen => Self::Deafen,
            Chime::Undeafen => Self::Undeafen,
            Chime::UserJoin => Self::UserJoin,
            Chime::UserLeave => Self::UserLeave,
            Chime::UserMove => Self::UserMove,
            Chime::ViewerJoin => Self::ViewerJoin,
            Chime::ViewerLeave => Self::ViewerLeave,
            Chime::VoiceDisconnect => Self::VoiceDisconnect,
            Chime::IncomingCall => Self::IncomingCall,
            Chime::ScreenShareStart => Self::ScreenShareStart,
            Chime::ScreenShareStop => Self::ScreenShareStop,
            Chime::CameraOn => Self::CameraOn,
            Chime::CameraOff => Self::CameraOff,
            Chime::UserStreamStart => Self::UserStreamStart,
            Chime::UserStreamStop => Self::UserStreamStop,
        }
    }
}

/// One per-cue mix choice. Inherit follows the selected whole-pack default; Original explicitly
/// selects the existing bundled cue even when another pack is active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SoundPackOverride {
    #[default]
    Inherit,
    Original,
    Crystal,
    Cozy,
    Retro,
}

impl SoundPackOverride {
    /// Every per-cue mix choice, in selector order.
    pub const ALL: [Self; 5] = [
        Self::Inherit,
        Self::Original,
        Self::Crystal,
        Self::Cozy,
        Self::Retro,
    ];

    /// Name shown in a cue's pack override selector.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Inherit => "Inherit",
            Self::Original => "Original",
            Self::Crystal => "Crystal",
            Self::Cozy => "Cozy",
            Self::Retro => "Retro",
        }
    }

    /// Persistent local-settings value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Original => "original",
            Self::Crystal => "crystal",
            Self::Cozy => "cozy",
            Self::Retro => "retro",
        }
    }

    /// Parse a per-cue choice from local settings.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.as_str() == text)
    }

    const fn pack(self, inherited: NotificationSoundPack) -> NotificationSoundPack {
        match self {
            Self::Inherit => inherited,
            Self::Original => NotificationSoundPack::Original,
            Self::Crystal => NotificationSoundPack::Crystal,
            Self::Cozy => NotificationSoundPack::Cozy,
            Self::Retro => NotificationSoundPack::Retro,
        }
    }
}

/// The user's reply mention preference: the values of [`MentionReplyFlags`] a request may carry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MentionPreference {
    #[default]
    NoPreference,
    PreferMention,
    PreferMentionNoWarning,
    PreferNoMention,
    PreferNoMentionNoWarning,
}

impl MentionPreference {
    /// Every choice, in the page's order.
    pub const ALL: [Self; 5] = [
        Self::NoPreference,
        Self::PreferMention,
        Self::PreferMentionNoWarning,
        Self::PreferNoMention,
        Self::PreferNoMentionNoWarning,
    ];

    /// The value a request's `mention_flags` takes.
    #[must_use]
    pub const fn flags(self) -> MentionReplyFlags {
        match self {
            Self::NoPreference => MentionReplyFlags::empty(),
            Self::PreferMention => MentionReplyFlags::PREFER_MENTION,
            Self::PreferMentionNoWarning => {
                MentionReplyFlags::PREFER_MENTION.union(MentionReplyFlags::NO_WARNING)
            }
            Self::PreferNoMention => MentionReplyFlags::PREFER_NO_MENTION,
            Self::PreferNoMentionNoWarning => {
                MentionReplyFlags::PREFER_NO_MENTION.union(MentionReplyFlags::NO_WARNING)
            }
        }
    }

    /// The choice `flags` amount to; bits the client does not know change nothing.
    #[must_use]
    pub const fn from_flags(flags: MentionReplyFlags) -> Self {
        let no_warning = flags.contains(MentionReplyFlags::NO_WARNING);
        match (flags.default_mention(), no_warning) {
            (None, _) => Self::NoPreference,
            (Some(true), false) => Self::PreferMention,
            (Some(true), true) => Self::PreferMentionNoWarning,
            (Some(false), false) => Self::PreferNoMention,
            (Some(false), true) => Self::PreferNoMentionNoWarning,
        }
    }

    /// The radio's name (`MentionPreferenceTab.tsx`).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::NoPreference => "No preference",
            Self::PreferMention => "Prefer @mention",
            Self::PreferMentionNoWarning => "Prefer @mention, no warning",
            Self::PreferNoMention => "Prefer no @mention",
            Self::PreferNoMentionNoWarning => "Prefer no @mention, no warning",
        }
    }

    /// The radio's description.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::NoPreference => {
                "Respect the sender's intent, with no warning when they toggle the @mention"
            }
            Self::PreferMention => {
                "Default replies to @mention you, and warn the sender if they disable it"
            }
            Self::PreferMentionNoWarning => {
                "Default replies to @mention you, with no warning when the sender disables it"
            }
            Self::PreferNoMention => {
                "Default replies to omit the @mention, and warn the sender if they enable it"
            }
            Self::PreferNoMentionNoWarning => {
                "Default replies to omit the @mention, with no warning when the sender enables it"
            }
        }
    }
}

/// Something the user changed on Settings → Notifications, carried by
/// [`ShellAction::NotificationPrefs`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationPrefsAction {
    /// The master volume slider, in percent (brought into 0–200).
    SetMasterVolume(u8),
    /// "Disable all notification sounds".
    SetAllSoundsDisabled(bool),
    /// A sound's switch: `true` plays it.
    SetSoundEnabled(NotificationSound, bool),
    /// A sound's "Preview sound": plays it once at its own volume, else the master volume.
    PreviewSound(NotificationSound),
    /// A sound's own volume, in percent (brought into 0–200): it replaces the master volume.
    SetSoundVolume(NotificationSound, u8),
    /// Removes a sound's own volume: it follows the master volume again.
    ResetSoundVolume(NotificationSound),
    /// Select the inherited pack for every cue without an explicit override.
    SetSoundPack(NotificationSoundPack),
    /// Select one cue's pack, or make it inherit the selected whole-pack setting.
    SetSoundPackOverride(NotificationSound, SoundPackOverride),
    /// Audition the selected pack at master volume in registry order; individual previews use cue gains.
    PreviewSoundPack(NotificationSoundPack),
    /// Return the pack selection and all per-cue overrides to Original/Inherit.
    ResetSoundPack,
    /// "Push notification inactive timeout", in seconds (brought into 60–600).
    SetAfkTimeout(u32),
    /// A radio of "Mention preference".
    SetMentionPreference(MentionPreference),
}

/// The notification sounds' settings, as a view of the `[notifications.sounds]` table
/// ([`Self::from_stored`]). [`Default`] is the original's: 100 %, nothing off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationPrefs {
    /// 0–200 %.
    pub master_volume: u8,
    /// "Disable all notification sounds"; the per-sound switches are kept.
    pub all_disabled: bool,
    /// The sounds switched off.
    pub disabled: BTreeSet<NotificationSound>,
    /// The whole-pack default for cues that inherit.
    pub sound_pack: NotificationSoundPack,
    /// Explicit per-cue choices; absent means Inherit.
    pub sound_pack_overrides: BTreeMap<NotificationSound, SoundPackOverride>,
    /// The sounds' own volumes, 0–200 %; absent means the master volume.
    pub sound_volumes: BTreeMap<NotificationSound, u8>,
}

impl Default for NotificationPrefs {
    fn default() -> Self {
        Self {
            master_volume: MASTER_VOLUME_DEFAULT,
            all_disabled: false,
            disabled: BTreeSet::new(),
            sound_pack: NotificationSoundPack::Original,
            sound_pack_overrides: BTreeMap::new(),
            sound_volumes: BTreeMap::new(),
        }
    }
}

/// The name of the master volume in the `[notifications.sounds]` table.
const MASTER_VOLUME_KEY: &str = "master_volume";
/// The name of "Disable all notification sounds" in the table.
const ALL_DISABLED_KEY: &str = "disabled";
const SOUND_PACK_KEY: &str = "sound_pack";
const SOUND_PACK_OVERRIDE_PREFIX: &str = "sound_pack_override_";
/// The prefix of a sound's own volume; no entry: the sound follows the master volume.
const SOUND_VOLUME_PREFIX: &str = "sound_volume_";

fn sound_volume_key(sound: NotificationSound) -> String {
    format!("{SOUND_VOLUME_PREFIX}{}", sound.as_str())
}

/// Reset only volumes this version understands. Future values of the same name
/// (or unknown names) are not erased by a reset or by applying the recovered view.
fn remove_sound_volume(sounds: &mut StoredNotificationSounds, sound: NotificationSound) {
    let key = sound_volume_key(sound);
    if matches!(sounds.get(&key), Some(StoredValue::Int(_))) {
        sounds.remove(&key);
    }
}

/// The sound a name of [`sound_volume_key`] is for.
fn sound_of_volume_key(name: &str) -> Option<NotificationSound> {
    name.strip_prefix(SOUND_VOLUME_PREFIX)
        .and_then(NotificationSound::parse)
}

/// A volume in percent as a gain (1.0 at 100 %).
fn gain_of(percent: u8) -> f32 {
    f32::from(percent.min(MASTER_VOLUME_MAX)) / 100.0
}

impl NotificationPrefsAction {
    /// Writes the change into the stored table: only the name it changes (`master_volume`,
    /// `disabled` or the sound's), every other entry, known or not, as it was. The preview,
    /// the timeout and the mention preference write nothing.
    pub fn apply_to(self, sounds: &mut StoredNotificationSounds) {
        match self {
            Self::SetMasterVolume(percent) => sounds.set(
                MASTER_VOLUME_KEY,
                StoredValue::Int(i64::from(percent.min(MASTER_VOLUME_MAX))),
            ),
            Self::SetAllSoundsDisabled(off) => sounds.set(ALL_DISABLED_KEY, StoredValue::Bool(off)),
            Self::SetSoundEnabled(sound, on) => sounds.set(sound.as_str(), StoredValue::Bool(on)),
            Self::SetSoundVolume(sound, percent) => sounds.set(
                sound_volume_key(sound),
                StoredValue::Int(i64::from(percent.min(MASTER_VOLUME_MAX))),
            ),
            Self::ResetSoundVolume(sound) => remove_sound_volume(sounds, sound),
            Self::SetSoundPack(pack) => sounds.set(SOUND_PACK_KEY, StoredValue::Text(pack.as_str().to_owned())),
            Self::SetSoundPackOverride(sound, choice) => sounds.set(
                format!("{SOUND_PACK_OVERRIDE_PREFIX}{}", sound.as_str()),
                StoredValue::Text(choice.as_str().to_owned()),
            ),
            Self::ResetSoundPack => {
                sounds.set(SOUND_PACK_KEY, StoredValue::Text(NotificationSoundPack::Original.as_str().to_owned()));
                for sound in NotificationSound::ALL {
                    sounds.set(
                        format!("{SOUND_PACK_OVERRIDE_PREFIX}{}", sound.as_str()),
                        StoredValue::Text(SoundPackOverride::Inherit.as_str().to_owned()),
                    );
                }
            }
            Self::PreviewSound(_)
            | Self::PreviewSoundPack(_)
            | Self::SetAfkTimeout(_)
            | Self::SetMentionPreference(_) => {}
        }
    }
}

impl NotificationPrefs {
    /// The view of the stored table: the defaults, then every value the table holds that
    /// this version knows ([`Self::apply_stored`]); unknown names are ignored.
    #[must_use]
    pub fn from_stored(sounds: &StoredNotificationSounds) -> Self {
        let mut prefs = Self::default();
        prefs.apply_stored(sounds.stored());
        prefs
    }

    /// Writes every value this version knows into the stored table ([`Self::stored`]),
    /// removing the volume of a sound that has none of its own and leaving the names it does
    /// not know as they are.
    pub fn apply_to(&self, sounds: &mut StoredNotificationSounds) {
        for (name, value) in self.stored() {
            sounds.set(name, value);
        }
        for sound in NotificationSound::ALL {
            if !self.sound_volumes.contains_key(&sound) {
                remove_sound_volume(sounds, sound);
            }
        }
    }

    /// Takes in a change of the sounds; the timeout, the mention preference and the preview
    /// change nothing here.
    pub fn apply(&mut self, action: NotificationPrefsAction) {
        match action {
            NotificationPrefsAction::SetMasterVolume(percent) => {
                self.master_volume = percent.min(MASTER_VOLUME_MAX);
            }
            NotificationPrefsAction::SetAllSoundsDisabled(off) => self.all_disabled = off,
            NotificationPrefsAction::SetSoundEnabled(sound, true) => {
                self.disabled.remove(&sound);
            }
            NotificationPrefsAction::SetSoundEnabled(sound, false) => {
                self.disabled.insert(sound);
            }
            NotificationPrefsAction::SetSoundVolume(sound, percent) => {
                self.sound_volumes.insert(sound, percent.min(MASTER_VOLUME_MAX));
            }
            NotificationPrefsAction::ResetSoundVolume(sound) => {
                self.sound_volumes.remove(&sound);
            }
            NotificationPrefsAction::SetSoundPack(pack) => self.sound_pack = pack,
            NotificationPrefsAction::SetSoundPackOverride(sound, SoundPackOverride::Inherit) => {
                self.sound_pack_overrides.remove(&sound);
            }
            NotificationPrefsAction::SetSoundPackOverride(sound, choice) => {
                self.sound_pack_overrides.insert(sound, choice);
            }
            NotificationPrefsAction::ResetSoundPack => {
                self.sound_pack = NotificationSoundPack::Original;
                self.sound_pack_overrides.clear();
            }
            NotificationPrefsAction::PreviewSound(_)
            | NotificationPrefsAction::PreviewSoundPack(_)
            | NotificationPrefsAction::SetAfkTimeout(_)
            | NotificationPrefsAction::SetMentionPreference(_) => {}
        }
    }

    /// The volumes brought into 0–200 (values set on the fields directly).
    pub fn normalize(&mut self) {
        self.master_volume = self.master_volume.min(MASTER_VOLUME_MAX);
        for percent in self.sound_volumes.values_mut() {
            *percent = (*percent).min(MASTER_VOLUME_MAX);
        }
    }

    /// Whether the sound's switch is on (whatever "Disable all" says).
    #[must_use]
    pub fn enabled(&self, sound: NotificationSound) -> bool {
        !self.disabled.contains(&sound)
    }

    /// One cue's explicit mix choice, or Inherit if it has none.
    #[must_use]
    pub fn pack_override(&self, sound: NotificationSound) -> SoundPackOverride {
        self.sound_pack_overrides
            .get(&sound)
            .copied()
            .unwrap_or_default()
    }

    /// The pack that cue playback and preview use.
    #[must_use]
    pub fn pack_for(&self, sound: NotificationSound) -> NotificationSoundPack {
        self.pack_override(sound).pack(self.sound_pack)
    }

    /// The master volume as a gain (1.0 at 100 %).
    #[must_use]
    pub fn master_gain(&self) -> f32 {
        gain_of(self.master_volume)
    }

    /// The percent the sound plays at: its own volume, else the master volume.
    #[must_use]
    pub fn percent(&self, sound: NotificationSound) -> u8 {
        self.sound_volumes
            .get(&sound)
            .copied()
            .unwrap_or(self.master_volume)
            .min(MASTER_VOLUME_MAX)
    }

    /// [`Self::percent`] as a gain, whatever the switches say.
    #[must_use]
    pub fn gain(&self, sound: NotificationSound) -> f32 {
        gain_of(self.percent(sound))
    }

    /// The gain the sound plays at; `None` when it does not play (`isSoundEnabled`,
    /// `getEffectiveMultiplier`).
    #[must_use]
    pub fn volume(&self, sound: NotificationSound) -> Option<f32> {
        (!self.all_disabled && self.enabled(sound)).then(|| self.gain(sound))
    }

    /// The settings as names and values for the `[notifications.sounds]` table (like
    /// [`ShellSettings::stored`](super::ShellSettings::stored)): `master_volume`, `disabled`
    /// ("Disable all notification sounds"), then one switch per sound by its original name
    /// (`true`: it plays), in the order of [`NotificationSound::ALL`], the pack and its
    /// overrides, and the volume of each sound that has its own.
    #[must_use]
    pub fn stored(&self) -> Vec<(String, StoredValue)> {
        let mut entries = vec![
            (MASTER_VOLUME_KEY.to_owned(), StoredValue::Int(i64::from(self.master_volume))),
            (ALL_DISABLED_KEY.to_owned(), StoredValue::Bool(self.all_disabled)),
        ];
        entries.extend(
            NotificationSound::ALL
                .into_iter()
                .map(|sound| (sound.as_str().to_owned(), StoredValue::Bool(self.enabled(sound)))),
        );
        entries.push((SOUND_PACK_KEY.to_owned(), StoredValue::Text(self.sound_pack.as_str().to_owned())));
        entries.extend(NotificationSound::ALL.into_iter().map(|sound| {
            (
                format!("{SOUND_PACK_OVERRIDE_PREFIX}{}", sound.as_str()),
                StoredValue::Text(self.pack_override(sound).as_str().to_owned()),
            )
        }));
        entries.extend(
            self.sound_volumes
                .iter()
                .map(|(sound, percent)| (sound_volume_key(*sound), StoredValue::Int(i64::from((*percent).min(MASTER_VOLUME_MAX))))),
        );
        entries
    }

    /// Takes in what the file holds, value by value: a name that is not known (a newer
    /// version's) or a value of the wrong type leaves that setting as it was; a volume out of
    /// range is brought into 0–200 (`clampVolume`).
    pub fn apply_stored<'a>(&mut self, entries: impl IntoIterator<Item = (&'a str, StoredValue)>) {
        for (name, value) in entries {
            match (name, value) {
                (MASTER_VOLUME_KEY, StoredValue::Int(percent)) => {
                    let percent = percent.clamp(0, i64::from(MASTER_VOLUME_MAX));
                    self.master_volume = u8::try_from(percent).unwrap_or(MASTER_VOLUME_DEFAULT);
                }
                (ALL_DISABLED_KEY, StoredValue::Bool(off)) => self.all_disabled = off,
                (SOUND_PACK_KEY, StoredValue::Text(value)) => {
                    if let Some(pack) = NotificationSoundPack::parse(&value) {
                        self.sound_pack = pack;
                    }
                }
                (name, StoredValue::Text(value)) if name.starts_with(SOUND_PACK_OVERRIDE_PREFIX) => {
                    let sound_name = &name[SOUND_PACK_OVERRIDE_PREFIX.len()..];
                    if let (Some(sound), Some(choice)) = (
                        NotificationSound::parse(sound_name),
                        SoundPackOverride::parse(&value),
                    ) {
                        self.apply(NotificationPrefsAction::SetSoundPackOverride(sound, choice));
                    }
                }
                (name, StoredValue::Int(percent)) if name.starts_with(SOUND_VOLUME_PREFIX) => {
                    if let Some(sound) = sound_of_volume_key(name) {
                        let percent = percent.clamp(0, i64::from(MASTER_VOLUME_MAX));
                        let percent = u8::try_from(percent).unwrap_or(MASTER_VOLUME_MAX);
                        self.apply(NotificationPrefsAction::SetSoundVolume(sound, percent));
                    }
                }
                (name, StoredValue::Bool(on)) => {
                    if let Some(sound) = NotificationSound::parse(name) {
                        self.apply(NotificationPrefsAction::SetSoundEnabled(sound, on));
                    }
                }
                (name, _) => {
                    if name == MASTER_VOLUME_KEY
                        || name == ALL_DISABLED_KEY
                        || NotificationSound::parse(name).is_some()
                        || sound_of_volume_key(name).is_some()
                    {
                        tracing::warn!(
                            setting = name,
                            "notification sound setting with an unusable value; keeping the \
                             current one"
                        );
                    }
                }
            }
        }
    }
}

/// The mention preference writes on their way, [`ShellState::notif_prefs`](super::ShellState).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotifPrefsState {
    /// Oldest first; the newest is what the page shows.
    pub mention_writes: Vec<(EffectId, MentionPreference)>,
}

/// The mention preference writes: sent and shown at once, done when the user comes back,
/// undone when the write fails, which `toast` says. A failed write is not sent again.
pub(crate) fn reduce(
    state: &mut NotifPrefsState,
    event: &CoreEvent,
    toast: &mut Option<String>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::Shell(ShellAction::NotificationPrefs(
            NotificationPrefsAction::SetMentionPreference(preference),
        ))) => {
            let patch = UserPatch {
                mention_flags: Some(preference.flags().bits()),
                ..UserPatch::default()
            };
            let id = effects.api(ApiRequest::PatchMe(Box::new(patch)));
            state.mention_writes.push((id, *preference));
        }
        // The answer carries no request id: the oldest write is done (the session took the
        // user it carries).
        CoreEvent::Api(ApiResult::Me(_)) => {
            if !state.mention_writes.is_empty() {
                state.mention_writes.remove(0);
            }
        }
        CoreEvent::EffectFailed { id, error } => {
            let before = state.mention_writes.len();
            state.mention_writes.retain(|(sent, _)| sent != id);
            if state.mention_writes.len() != before {
                tracing::warn!(%error, "a mention preference write failed; reverting");
                *toast = Some(refusal_text(error));
            }
        }
        _ => {}
    }
}

/// The sound settings in use: the view of the loaded table, the defaults before the load.
fn with_prefs<T>(machine: &Machine, read: impl FnOnce(&NotificationPrefs) -> T) -> T {
    match machine.settings.as_ref() {
        Some(settings) => read(&NotificationPrefs::from_stored(
            &settings.notification_sounds,
        )),
        None => read(&NotificationPrefs::default()),
    }
}

/// The gain `sound` plays at (1.0 at 100 %); `None` when it must not play: switched off, all
/// sounds off, or the system does not let sounds play now
/// ([`ShellState::sound_allowed`](super::ShellState::sound_allowed)).
#[must_use]
pub fn sound_volume(machine: &Machine, sound: NotificationSound) -> Option<f32> {
    if !machine.shell.sound_allowed {
        return None;
    }
    with_prefs(machine, |prefs| prefs.volume(sound))
}

/// Applies the sound settings to the sounds the reducers asked for (every
/// [`AudioCommand::PlayChime`] passes [`sound_volume`]), and plays a preview the user asked
/// for. Runs once the reducers have run, over the client: the settings are the machine's, and
/// a call's soundboard and entrance clips are told apart by every account's player.
pub(crate) fn follow(view: &ClientView<'_>, event: &CoreEvent, effects: &mut Vec<Effect>) {
    let machine = view.machine;
    // Streaming privacy's "Disable sounds" (Settings spec §11): no bundled sound, and the
    // call's soundboard and entrance clips at no volume (they still run, so that their end
    // and the speaking mark are kept). Voices, streams and the user's own playback are not
    // sounds.
    let silent = crate::settings::streamer::masks_in(machine).sounds;
    if silent {
        let is_call_clip = |tag| {
            view.accounts
                .iter()
                .any(|(_, app)| app.voice.soundboard.player.is_call_clip(tag))
        };
        effects.retain_mut(|effect| match effect {
            Effect::Audio(
                AudioCommand::PlayChime(_)
                | AudioCommand::PlayChimeAt { .. }
                | AudioCommand::PlayChimeInPackAt { .. }
                | AudioCommand::PreviewNotificationSoundPack { .. },
            ) => false,
            Effect::Audio(AudioCommand::PlayClip { gain, tag, .. }) if is_call_clip(*tag) => {
                *gain = 0.0;
                true
            }
            _ => true,
        });
    }
    effects.retain_mut(|effect| {
        let Effect::Audio(AudioCommand::PlayChime(chime)) = *effect else {
            return true;
        };
        let sound = NotificationSound::of_chime(chime);
        match sound_volume(machine, sound) {
            None => false,
            Some(gain) => {
                let pack = with_prefs(machine, |prefs| prefs.pack_for(sound));
                if pack != NotificationSoundPack::Original {
                    *effect = Effect::Audio(AudioCommand::PlayChimeInPackAt { chime, pack, gain });
                } else if (gain - 1.0).abs() > f32::EPSILON {
                    *effect = Effect::Audio(AudioCommand::PlayChimeAt { chime, gain });
                }
                true
            }
        }
    });
    // The preview plays even when its own switch is off; with every sound off its button is
    // disabled (`NotificationsTabSounds.tsx`).
    if let CoreEvent::User(UserAction::Shell(ShellAction::NotificationPrefs(
        NotificationPrefsAction::PreviewSound(sound),
    ))) = event
    {
        let (all_disabled, gain, pack) = with_prefs(machine, |prefs| {
            (
                prefs.all_disabled,
                prefs.gain(*sound),
                prefs.pack_for(*sound),
            )
        });
        if !all_disabled && !silent {
            let chime = sound.chime();
            effects.push(Effect::Audio(if pack == NotificationSoundPack::Original {
                AudioCommand::PlayChimeAt { chime, gain }
            } else {
                AudioCommand::PlayChimeInPackAt { chime, pack, gain }
            }));
        }
    }
    if let CoreEvent::User(UserAction::Shell(ShellAction::NotificationPrefs(
        NotificationPrefsAction::PreviewSoundPack(pack),
    ))) = event
    {
        let (all_disabled, gain) =
            with_prefs(machine, |prefs| (prefs.all_disabled, prefs.master_gain()));
        if !all_disabled && !silent && machine.shell.sound_allowed {
            effects.push(Effect::Audio(AudioCommand::PreviewNotificationSoundPack {
                pack: *pack,
                gain,
            }));
        }
    }
}

/// The mention preference shown: the newest write on its way, else the user's.
#[must_use]
pub fn mention_preference(app: &App) -> MentionPreference {
    app.machine
        .shell
        .notif_prefs
        .mention_writes
        .last()
        .map(|(_, preference)| *preference)
        .or_else(|| {
            app.session
                .user()
                .map(|user| MentionPreference::from_flags(user.mention_reply()))
        })
        .unwrap_or_default()
}

/// A switch of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefSwitch {
    pub label: &'static str,
    pub description: Option<&'static str>,
    pub on: bool,
    pub disabled: bool,
}

/// A choice of "Push notification inactive timeout".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeoutOption {
    pub minutes: u8,
    /// What [`NotificationPrefsAction::SetAfkTimeout`] takes.
    pub seconds: u32,
    /// "1 minute", "2 minutes", …
    pub label: String,
}

/// "Push notification inactive timeout" (`PushSettings.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeoutRow {
    pub label: &'static str,
    pub description: String,
    pub options: Vec<TimeoutOption>,
    /// The minutes shown: the account's `afk_timeout` rounded, in 1–10.
    pub selected_minutes: u8,
}

/// The General section (`Notifications.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneralSection {
    pub title: &'static str,
    /// "Enable desktop notifications" ([`UserAction::SetNotificationsEnabled`]).
    pub desktop_notifications: PrefSwitch,
    /// "Enable unread message badge" (`ShellSettingChange::UnreadBadge`).
    pub unread_badge: PrefSwitch,
    pub inactive_timeout: TimeoutRow,
}

/// A radio of the mention preference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionOption {
    pub value: MentionPreference,
    pub name: &'static str,
    pub description: &'static str,
    pub selected: bool,
}

/// The Mention preference section (`MentionPreferenceTab.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionSection {
    pub title: &'static str,
    /// The radio group's accessible name.
    pub group_label: &'static str,
    pub options: Vec<MentionOption>,
}

/// A sound's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundRow {
    pub sound: NotificationSound,
    pub label: &'static str,
    /// Off while every sound is off (`allDisabled ? false : isSoundEnabled`).
    pub on: bool,
    /// The switch and the preview are disabled while every sound is off.
    pub disabled: bool,
    pub preview_label: &'static str,
    /// Shown before "Show more sound effects".
    pub common: bool,
    /// The per-cue pack choice; Inherit uses the selected whole-pack value.
    pub pack_override: SoundPackOverride,
    /// 0–200 %: the sound's own volume, else the master volume.
    pub volume: u8,
    /// The reset button shows when the sound has its own volume and sounds are on.
    pub can_reset_volume: bool,
    pub reset_volume_label: &'static str,
}

/// The Sounds section (`NotificationsTabSounds.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundsSection {
    pub title: &'static str,
    pub master_label: &'static str,
    pub master_description: &'static str,
    /// 0–200 %.
    pub master_volume: u8,
    pub master_max: u8,
    pub master_markers: [u8; 5],
    /// The slider is disabled while every sound is off.
    pub master_disabled: bool,
    /// The reset button shows when the volume is not the default and sounds are on.
    pub can_reset_master: bool,
    pub reset_label: &'static str,
    /// The whole-pack choice used by cues that inherit.
    pub sound_pack: NotificationSoundPack,
    /// Label for the whole-pack chooser.
    pub sound_pack_label: &'static str,
    /// The pack audition button label.
    pub sound_pack_preview_label: &'static str,
    /// Whether the sound-pack audition button is disabled by the master mute.
    pub sound_pack_preview_disabled: bool,
    /// Reset label for the pack and its per-cue overrides.
    pub sound_pack_reset_label: &'static str,
    pub disable_all: PrefSwitch,
    pub sounds: Vec<SoundRow>,
    /// How many sounds have their own volume; `None` when none has.
    pub volume_overrides_label: Option<String>,
    pub show_more_label: &'static str,
    pub show_fewer_label: &'static str,
}

/// Settings → Notifications: General, Mention preference, Sounds (spec §9).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationsPageModel {
    pub general: GeneralSection,
    pub mention: MentionSection,
    pub sounds: SoundsSection,
}

/// "1 minute", "{n} minutes" (`ONE_MINUTE_DESCRIPTOR`, `MINUTES_DURATION_PLURAL_DESCRIPTOR`).
fn minutes_label(minutes: u8) -> String {
    if minutes == 1 {
        "1 minute".to_owned()
    } else {
        format!("{minutes} minutes")
    }
}

/// "1 sound with its own volume", "{n} sounds with their own volume"; `None` for none.
fn volume_overrides_label(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 sound with its own volume".to_owned()),
        _ => Some(format!("{count} sounds with their own volume")),
    }
}

/// The minutes the timeout shows (`Math.max(1, Math.min(10, Math.round(afkTimeout / 60)))`).
#[must_use]
pub fn timeout_minutes(seconds: u32) -> u8 {
    let rounded = (seconds.saturating_add(30)) / 60;
    let clamped = rounded.clamp(
        u32::from(AFK_TIMEOUT_MINUTES_MIN),
        u32::from(AFK_TIMEOUT_MINUTES_MAX),
    );
    u8::try_from(clamped).unwrap_or(AFK_TIMEOUT_MINUTES_MAX)
}

/// The page's model.
#[must_use]
pub fn notifications_page(app: &App) -> NotificationsPageModel {
    let (desktop_on, unread_badge_on) = app
        .machine
        .settings
        .as_ref()
        .map_or((true, true), |settings| {
            (settings.notifications_enabled, settings.shell.unread_badge)
        });
    let prefs = with_prefs(&app.machine, Clone::clone);
    let preference = mention_preference(app);
    let all_disabled = prefs.all_disabled;

    let general = GeneralSection {
        title: "General",
        desktop_notifications: PrefSwitch {
            label: "Enable desktop notifications",
            description: Some(
                "Uses the OS notification center. For per-channel/per-community controls, \
                 right-click a community icon and open notification settings.",
            ),
            on: desktop_on,
            disabled: false,
        },
        unread_badge: PrefSwitch {
            label: "Enable unread message badge",
            description: None,
            on: unread_badge_on,
            disabled: false,
        },
        inactive_timeout: TimeoutRow {
            label: "Push notification inactive timeout",
            description: format!(
                "{PRODUCT_NAME} avoids sending push notifications to your mobile devices when \
                 you are at your computer. Choose how long you need to be inactive on desktop \
                 before you receive push notifications."
            ),
            options: (AFK_TIMEOUT_MINUTES_MIN..=AFK_TIMEOUT_MINUTES_MAX)
                .map(|minutes| TimeoutOption {
                    minutes,
                    seconds: u32::from(minutes) * 60,
                    label: minutes_label(minutes),
                })
                .collect(),
            selected_minutes: timeout_minutes(app.presence.afk_timeout()),
        },
    };
    let mention = MentionSection {
        title: "Mention preference",
        group_label: "Reply mention preference",
        options: MentionPreference::ALL
            .into_iter()
            .map(|value| MentionOption {
                value,
                name: value.name(),
                description: value.description(),
                selected: value == preference,
            })
            .collect(),
    };
    let sounds = SoundsSection {
        title: "Sounds",
        master_label: "Master volume",
        master_description: "Sets the level for every sound effect. Per-sound overrides ignore \
                             this.",
        master_volume: prefs.master_volume,
        master_max: MASTER_VOLUME_MAX,
        master_markers: MASTER_VOLUME_MARKERS,
        master_disabled: all_disabled,
        can_reset_master: !all_disabled && prefs.master_volume != MASTER_VOLUME_DEFAULT,
        reset_label: "Reset to default volume",
        sound_pack: prefs.sound_pack,
        sound_pack_label: "Default sound pack",
        sound_pack_preview_label: "Preview pack",
        sound_pack_preview_disabled: all_disabled,
        sound_pack_reset_label: "Reset pack and mix",
        disable_all: PrefSwitch {
            label: "Disable all notification sounds",
            description: Some("Your existing notification sound settings will be preserved."),
            on: all_disabled,
            disabled: false,
        },
        sounds: NotificationSound::ALL
            .into_iter()
            .map(|sound| SoundRow {
                sound,
                label: sound.label(),
                on: !all_disabled && prefs.enabled(sound),
                disabled: all_disabled,
                preview_label: "Preview sound",
                common: sound.common(),
                pack_override: prefs.pack_override(sound),
                volume: prefs.percent(sound),
                can_reset_volume: !all_disabled && prefs.sound_volumes.contains_key(&sound),
                reset_volume_label: "Reset to master volume",
            })
            .collect(),
        volume_overrides_label: volume_overrides_label(prefs.sound_volumes.len()),
        show_more_label: "Show more sound effects",
        show_fewer_label: "Show fewer sound effects",
    };
    NotificationsPageModel {
        general,
        mention,
        sounds,
    }
}
