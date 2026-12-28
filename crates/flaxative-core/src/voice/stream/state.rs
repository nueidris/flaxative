//! [`Streams`]: what the store knows about screen shares beyond the voice states (spec
//! §6.1).

use std::collections::BTreeMap;

use fluxer_proto::stream::StreamKey;

use crate::ids::TimerId;
use crate::voice::port::{AudioNode, CaptureSources, ShareId};
use crate::voice::stream::audio_prefs::StreamAudioPrefs;
use crate::voice::stream::codec::CodecNegotiation;
use crate::voice::stream::device::DeviceShare;
use crate::voice::stream::golive::{GoLive, GoLiveLink};
use crate::voice::stream::params::LocalCodecs;
use crate::voice::stream::previews::Previews;
use crate::voice::stream::watch::{RemoteStream, RemoteStreamState, WatchLink};

/// The screen-share part of [`Voice`](crate::voice::Voice).
///
/// Who shares, and who watches what, is in the voice states (`self_stream` and
/// `viewer_stream_keys`); the room's publications are in [`LiveRoom`](crate::voice::LiveRoom).
/// The selectors in [`selectors::streams`](crate::selectors::streams) put them together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Streams {
    /// The streams this connection watches, in the order they were added; its own key is
    /// not among them. Sent as `viewer_stream_keys` (with the own key while sharing).
    pub watching: Vec<StreamKey>,
    /// The volume and mute of each stream, kept in the local settings.
    pub audio_prefs: StreamAudioPrefs,
    /// How each watched publication plays, by LiveKit publication id.
    pub remote: BTreeMap<String, RemoteStream>,
    /// The screens and windows the capture backend last listed, for the in-app picker;
    /// `None` until it has listed any.
    pub capture_sources: Option<CaptureSources>,
    /// What the capture backend last listed for the "Audio sources" submenu (Linux).
    pub audio_targets: AudioTargets,
    /// Ends a listing the capture backend never answers ([`AUDIO_TARGETS_TIMEOUT`]; #357).
    ///
    /// [`AUDIO_TARGETS_TIMEOUT`]: crate::voice::stream::golive::AUDIO_TARGETS_TIMEOUT
    pub(crate) audio_targets_timer: Option<TimerId>,
    /// See [`Self::routes_audio`].
    pub(crate) routes_audio: Option<bool>,
    /// This client's own share.
    pub outgoing: GoLive,
    /// Capture devices as the share's source: the picker's preview, the pairs, the line
    /// input (Capture card spec §3, §5).
    pub device: DeviceShare,
    /// The codec of the own share: what the room's participants decode, the codec chosen.
    pub negotiation: CodecNegotiation,
    /// What this build encodes and decodes, once `flaxative-voice` reported it. It belongs to
    /// the process and outlives the account.
    pub codecs: Option<LocalCodecs>,
    /// The GPUs and their hardware encoders, once `flaxative-voice` reported them (#857).
    pub encoder_gpus: Vec<crate::voice::gpu::EncoderGpu>,
    /// The own share's preview uploads and what is known of the others' previews.
    pub previews: Previews,
    /// The viewer chimes, the streamers last seen and the preferences' prune timer.
    pub(crate) watch: WatchLink,
    /// Where the own share is, and what its start and stop wait for.
    pub(crate) golive: GoLiveLink,
    /// The id given to the last share published; it outlives the share, and the account,
    /// so that no two shares of the process have the same.
    pub(crate) last_share: ShareId,
}

/// The sound server's nodes for the "Audio sources" submenu (audio spec §3.3), asked for
/// with [`UserAction::RefreshAudioSources`](crate::UserAction::RefreshAudioSources).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AudioTargets {
    /// Never asked for.
    #[default]
    NotAsked,
    /// Asked for; the answer is outstanding, for at most
    /// [`AUDIO_TARGETS_TIMEOUT`](crate::voice::stream::golive::AUDIO_TARGETS_TIMEOUT), then
    /// back to `NotAsked`.
    Loading,
    /// The backend has no PipeWire: the submenu is hidden.
    Unavailable,
    /// The routable nodes, as listed.
    Listed(Vec<AudioNode>),
}

impl Streams {
    /// Whether the capture backend routes the sound of applications (PipeWire), once it
    /// answered a listing. Unlike [`Self::audio_targets`] it stays while a refresh runs.
    #[must_use]
    pub const fn routes_audio(&self) -> Option<bool> {
        self.routes_audio
    }

    /// Whether this connection watches `key`.
    #[must_use]
    pub fn is_watching(&self, key: &StreamKey) -> bool {
        self.watching.contains(key)
    }

    /// How a watched stream plays: its current publication, or the one that ended. `None`
    /// when it is not watched or the room has not published it yet.
    #[must_use]
    pub fn remote_for(&self, key: &StreamKey) -> Option<&RemoteStream> {
        self.remote
            .values()
            .filter(|stream| stream.key == *key)
            .max_by_key(|stream| stream.state != RemoteStreamState::Ended)
    }
}
