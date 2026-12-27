//! The client's own sounds for voice events (Voice spec §5.2 "Chimes"): someone joins or
//! leaves, mute, deafen, disconnect, an incoming call, a screen share starting or stopping,
//! the camera turned on or off.
//!
//! The files are the Electron client's (`fluxer_app/src/media/sounds/` in the fork, named in
//! `features/notification/utils/SoundUtils.ts`), compiled into the binary and decoded on
//! first use.

use std::sync::OnceLock;

use crate::clip::{self, Clip, ClipError};

/// A notification sound set. `Original` continues to use the existing mp3 assets verbatim.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ChimePack {
    #[default]
    Original,
    Crystal,
    Cozy,
    Retro,
}

impl ChimePack {
    /// All selectable whole-pack choices.
    pub const ALL: [Self; 4] = [Self::Original, Self::Crystal, Self::Cozy, Self::Retro];

    /// Stable local-settings value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Crystal => "crystal",
            Self::Cozy => "cozy",
            Self::Retro => "retro",
        }
    }

    /// Pack stored in local settings; unknown values leave the default unchanged.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|pack| pack.as_str() == value)
    }

    const fn index(self) -> Option<usize> {
        match self {
            Self::Original => None,
            Self::Crystal => Some(0),
            Self::Cozy => Some(1),
            Self::Retro => Some(2),
        }
    }
}

/// A bundled sound. Which one plays when is `flaxative-core`'s decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Chime {
    /// Someone joined my voice channel (`user-join`).
    UserJoin,
    /// Someone left my voice channel (`user-leave`).
    UserLeave,
    /// I moved myself to another voice channel (`user-move`).
    UserMove,
    /// I muted my microphone (`mute`).
    Mute,
    /// I unmuted my microphone (`unmute`).
    Unmute,
    /// I deafened myself (`deaf`).
    Deafen,
    /// I undeafened myself (`undeaf`).
    Undeafen,
    /// I left or lost the voice channel (`voice-disconnect`).
    VoiceDisconnect,
    /// Someone started watching my stream (`viewer-join`).
    ViewerJoin,
    /// Someone stopped watching my stream (`viewer-leave`).
    ViewerLeave,
    /// Someone is calling me (`incoming-ring`). One ring of 4.5 s: the caller repeats it for
    /// as long as the call rings.
    IncomingCall,
    /// I started sharing my screen (`stream-start`).
    StreamStart,
    /// I stopped sharing my screen (`stream-stop`).
    StreamStop,
    /// I turned my camera on (`camera-on`).
    CameraOn,
    /// I turned my camera off, or it was disconnected (`camera-off`).
    CameraOff,
}

/// One decoded clip per chime, in the order of [`Chime::ALL`].
static CLIPS: [OnceLock<Result<Clip, ClipError>>; Chime::ALL.len()] =
    [const { OnceLock::new() }; Chime::ALL.len()];
static PACK_CLIPS: [[OnceLock<Result<Clip, ClipError>>; Chime::ALL.len()]; 3] = [
    [const { OnceLock::new() }; Chime::ALL.len()],
    [const { OnceLock::new() }; Chime::ALL.len()],
    [const { OnceLock::new() }; Chime::ALL.len()],
];

const CRYSTAL: [&[u8]; Chime::ALL.len()] = [
    include_bytes!("../assets/notification-packs/crystal/user-join.wav"),
    include_bytes!("../assets/notification-packs/crystal/user-leave.wav"),
    include_bytes!("../assets/notification-packs/crystal/user-move.wav"),
    include_bytes!("../assets/notification-packs/crystal/mute.wav"),
    include_bytes!("../assets/notification-packs/crystal/unmute.wav"),
    include_bytes!("../assets/notification-packs/crystal/deaf.wav"),
    include_bytes!("../assets/notification-packs/crystal/undeaf.wav"),
    include_bytes!("../assets/notification-packs/crystal/voice-disconnect.wav"),
    include_bytes!("../assets/notification-packs/crystal/viewer-join.wav"),
    include_bytes!("../assets/notification-packs/crystal/viewer-leave.wav"),
    include_bytes!("../assets/notification-packs/crystal/incoming-ring.wav"),
    include_bytes!("../assets/notification-packs/crystal/stream-start.wav"),
    include_bytes!("../assets/notification-packs/crystal/stream-stop.wav"),
    include_bytes!("../assets/notification-packs/crystal/camera-on.wav"),
    include_bytes!("../assets/notification-packs/crystal/camera-off.wav"),
];
const COZY: [&[u8]; Chime::ALL.len()] = [
    include_bytes!("../assets/notification-packs/cozy/user-join.wav"),
    include_bytes!("../assets/notification-packs/cozy/user-leave.wav"),
    include_bytes!("../assets/notification-packs/cozy/user-move.wav"),
    include_bytes!("../assets/notification-packs/cozy/mute.wav"),
    include_bytes!("../assets/notification-packs/cozy/unmute.wav"),
    include_bytes!("../assets/notification-packs/cozy/deaf.wav"),
    include_bytes!("../assets/notification-packs/cozy/undeaf.wav"),
    include_bytes!("../assets/notification-packs/cozy/voice-disconnect.wav"),
    include_bytes!("../assets/notification-packs/cozy/viewer-join.wav"),
    include_bytes!("../assets/notification-packs/cozy/viewer-leave.wav"),
    include_bytes!("../assets/notification-packs/cozy/incoming-ring.wav"),
    include_bytes!("../assets/notification-packs/cozy/stream-start.wav"),
    include_bytes!("../assets/notification-packs/cozy/stream-stop.wav"),
    include_bytes!("../assets/notification-packs/cozy/camera-on.wav"),
    include_bytes!("../assets/notification-packs/cozy/camera-off.wav"),
];
const RETRO: [&[u8]; Chime::ALL.len()] = [
    include_bytes!("../assets/notification-packs/retro/user-join.wav"),
    include_bytes!("../assets/notification-packs/retro/user-leave.wav"),
    include_bytes!("../assets/notification-packs/retro/user-move.wav"),
    include_bytes!("../assets/notification-packs/retro/mute.wav"),
    include_bytes!("../assets/notification-packs/retro/unmute.wav"),
    include_bytes!("../assets/notification-packs/retro/deaf.wav"),
    include_bytes!("../assets/notification-packs/retro/undeaf.wav"),
    include_bytes!("../assets/notification-packs/retro/voice-disconnect.wav"),
    include_bytes!("../assets/notification-packs/retro/viewer-join.wav"),
    include_bytes!("../assets/notification-packs/retro/viewer-leave.wav"),
    include_bytes!("../assets/notification-packs/retro/incoming-ring.wav"),
    include_bytes!("../assets/notification-packs/retro/stream-start.wav"),
    include_bytes!("../assets/notification-packs/retro/stream-stop.wav"),
    include_bytes!("../assets/notification-packs/retro/camera-on.wav"),
    include_bytes!("../assets/notification-packs/retro/camera-off.wav"),
];

impl Chime {
    /// Every chime.
    pub const ALL: [Chime; 15] = [
        Chime::UserJoin,
        Chime::UserLeave,
        Chime::UserMove,
        Chime::Mute,
        Chime::Unmute,
        Chime::Deafen,
        Chime::Undeafen,
        Chime::VoiceDisconnect,
        Chime::ViewerJoin,
        Chime::ViewerLeave,
        Chime::IncomingCall,
        Chime::StreamStart,
        Chime::StreamStop,
        Chime::CameraOn,
        Chime::CameraOff,
    ];

    /// The sound's name in the original client: its `SoundType` value and the stem of its
    /// file under `assets/sounds/`.
    pub fn name(self) -> &'static str {
        match self {
            Chime::UserJoin => "user-join",
            Chime::UserLeave => "user-leave",
            Chime::UserMove => "user-move",
            Chime::Mute => "mute",
            Chime::Unmute => "unmute",
            Chime::Deafen => "deaf",
            Chime::Undeafen => "undeaf",
            Chime::VoiceDisconnect => "voice-disconnect",
            Chime::ViewerJoin => "viewer-join",
            Chime::ViewerLeave => "viewer-leave",
            Chime::IncomingCall => "incoming-ring",
            Chime::StreamStart => "stream-start",
            Chime::StreamStop => "stream-stop",
            Chime::CameraOn => "camera-on",
            Chime::CameraOff => "camera-off",
        }
    }

    /// The bundled mp3 file.
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Chime::UserJoin => include_bytes!("../assets/sounds/user-join.mp3"),
            Chime::UserLeave => include_bytes!("../assets/sounds/user-leave.mp3"),
            Chime::UserMove => include_bytes!("../assets/sounds/user-move.mp3"),
            Chime::Mute => include_bytes!("../assets/sounds/mute.mp3"),
            Chime::Unmute => include_bytes!("../assets/sounds/unmute.mp3"),
            Chime::Deafen => include_bytes!("../assets/sounds/deaf.mp3"),
            Chime::Undeafen => include_bytes!("../assets/sounds/undeaf.mp3"),
            Chime::VoiceDisconnect => include_bytes!("../assets/sounds/voice-disconnect.mp3"),
            Chime::ViewerJoin => include_bytes!("../assets/sounds/viewer-join.mp3"),
            Chime::ViewerLeave => include_bytes!("../assets/sounds/viewer-leave.mp3"),
            Chime::IncomingCall => include_bytes!("../assets/sounds/incoming-ring.mp3"),
            Chime::StreamStart => include_bytes!("../assets/sounds/stream-start.mp3"),
            Chime::StreamStop => include_bytes!("../assets/sounds/stream-stop.mp3"),
            Chime::CameraOn => include_bytes!("../assets/sounds/camera-on.mp3"),
            Chime::CameraOff => include_bytes!("../assets/sounds/camera-off.mp3"),
        }
    }

    /// Bytes for this registry cue in `pack`; Original returns the pre-existing asset.
    #[must_use]
    pub fn bytes_in(self, pack: ChimePack) -> &'static [u8] {
        let Some(index) = pack.index() else {
            return self.bytes();
        };
        match index {
            0 => CRYSTAL[self as usize],
            1 => COZY[self as usize],
            _ => RETRO[self as usize],
        }
    }

    /// The decoded sound. Decoded on first use and kept for the life of the process, outside
    /// the [`ClipCache`](crate::ClipCache): a chime is never evicted by soundboard sounds.
    pub fn clip(self) -> Result<Clip, ClipError> {
        // `ALL` lists the variants in declaration order, so the discriminant is the index.
        let slot = CLIPS.get(self as usize).ok_or(ClipError::Empty)?;
        slot.get_or_init(|| clip::decode(self.bytes(), Some("audio/mpeg")))
            .clone()
    }

    /// Decoded cue in `pack`. Original shares the existing cached clip unchanged.
    pub fn clip_in(self, pack: ChimePack) -> Result<Clip, ClipError> {
        let Some(index) = pack.index() else {
            return self.clip();
        };
        PACK_CLIPS[index][self as usize]
            .get_or_init(|| clip::decode(self.bytes_in(pack), Some("audio/wav")))
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approved_packs_match_every_registry_cue_and_leave_original_intact() {
        for chime in Chime::ALL {
            assert_eq!(chime.bytes_in(ChimePack::Original), chime.bytes());
            for pack in [ChimePack::Crystal, ChimePack::Cozy, ChimePack::Retro] {
                let bytes = chime.bytes_in(pack);
                assert_eq!(&bytes[..4], b"RIFF", "{} / {}", pack.as_str(), chime.name());
                assert_eq!(&bytes[8..12], b"WAVE", "{} / {}", pack.as_str(), chime.name());
                assert!(chime.clip_in(pack).is_ok(), "{} / {}", pack.as_str(), chime.name());
            }
        }
    }
}
