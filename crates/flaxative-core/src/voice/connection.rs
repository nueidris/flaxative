//! This client's own voice connection (Voice spec §5.1 and §5.2 from "Join" through
//! "Effective mute").
//!
//! ```text
//! Idle --JoinVoice: op 4--> AwaitingServer --VOICE_SERVER_UPDATE: Connect--> Connecting
//!   ^                         | 15 s / op 12                                     |
//!   |                         v                                    room Connected v
//!   +--Dismiss--------------Failed <--room lost / connect failed-- Connected <-> Reconnecting
//!   +--LeaveVoice / kicked (own VOICE_STATE_UPDATE without channel)-- any state
//! ```
//!
//! Two things are kept in step with the state after every event: the gateway knows the
//! user's mute and deafen switches (op 4 with the connection id), and the published
//! microphone track is muted exactly while the microphone is effectively muted.

use std::time::Duration;

use fluxer_proto::gateway::{
    GatewayError, GatewayErrorCode, VoiceServerUpdate, VoiceState, VoiceStateUpdateParams,
};
use fluxer_proto::{GatewayEvent, ReadyPayload, Snowflake, Timestamp};
use url::Url;

use crate::channels::Channels;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, GatewayState, UserAction};
use crate::guilds::Guilds;
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::notif_settings::Clock;
use crate::voice::confirm::Then;
use crate::voice::port::{AudioCommand, Chime, DisconnectReason, VoiceCommand, VoiceEvent};
use crate::voice::settings::sends_stereo;
use crate::voice::{RefusalModal, Voice};

/// How long the server has to answer an op 4 with `VOICE_SERVER_UPDATE`.
pub const JOIN_TIMEOUT: Duration = Duration::from_secs(15);

/// Where a voice connection is, or wants to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VoiceTarget {
    /// The guild; `None` for a DM call.
    pub guild_id: Option<Snowflake>,
    pub channel_id: Snowflake,
}

/// The connection a move started from: where the client still is until the server answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MovingFrom {
    /// The channel the connection is in. Follows the server if it reports another one.
    pub channel_id: Snowflake,
    pub connection_id: String,
    /// The LiveKit endpoint of that channel's room, and when it was joined: what a move
    /// that fails goes back to.
    pub endpoint: String,
    pub since: Timestamp,
    /// The server took the connection out of that channel (its `VOICE_STATE_UPDATE` without
    /// a channel, sent as it accepts the move): there is no going back to it any more.
    pub left: bool,
    /// Not a move but a join again into the same channel: the server lost the connection
    /// with the gateway session that ended (a new `READY` without it, #1410). The room stays
    /// up until the new one replaces it, and the answer carries a new connection id.
    pub rejoin: bool,
}

/// This client's own voice connection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum VoiceConnection {
    /// Not in voice.
    #[default]
    Idle,
    /// Op 4 sent; waiting for `VOICE_SERVER_UPDATE`.
    AwaitingServer {
        guild_id: Option<Snowflake>,
        channel_id: Snowflake,
        /// The timer that ends the wait after [`JOIN_TIMEOUT`].
        since: TimerId,
        /// Set when this is a move between channels of a guild: the room of the channel the
        /// client comes from stays up meanwhile, and a move that fails goes back to it.
        moving: Option<MovingFrom>,
    },
    /// `VOICE_SERVER_UPDATE` received; the room is being joined.
    Connecting {
        target: VoiceTarget,
        connection_id: String,
        /// The LiveKit endpoint, for the connection details.
        endpoint: String,
    },
    /// In the room.
    Connected {
        target: VoiceTarget,
        connection_id: String,
        /// The LiveKit endpoint, for the connection details (#122).
        endpoint: String,
        /// When the room was joined, by the store's clock (#109): the connection details'
        /// duration. A reconnection keeps it; a new room (a move, a replaced room) starts
        /// it again, as the original's `connectionStartTime` does.
        since: Timestamp,
    },
    /// The room connection dropped; the session is restoring it.
    Reconnecting {
        target: VoiceTarget,
        connection_id: String,
        /// As in [`VoiceConnection::Connected`].
        endpoint: String,
        since: Timestamp,
    },
    /// The attempt or the connection ended in an error ("Connection failed · Try again").
    Failed {
        target: VoiceTarget,
        reason: VoiceFailure,
    },
}

/// Why a voice connection failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceFailure {
    /// The server did not answer the op 4 within [`JOIN_TIMEOUT`].
    Timeout,
    /// The gateway refused (op 12).
    Gateway(GatewayErrorCode),
    /// The room could not be joined, or was lost and not restored; the session's words.
    Room(String),
    /// The channel is end-to-end encrypted and this client did not announce that it can
    /// take part (`VOICE_E2EE_REQUIRED`).
    E2eeRequired,
    /// The call needs what this client does not have: the FluxerVoice engine, or an
    /// encryption it was refused for although it announced its own (`VOICE_E2EE_REQUIRED`
    /// with the experimental setting on).
    Unsupported,
}

/// What a join refused with `VOICE_E2EE_REQUIRED` says under "Connection failed".
pub const E2EE_REQUIRED_MESSAGE: &str = "This channel requires end-to-end encryption, which is \
     experimental in this client. Enable it in Advanced settings.";

/// What [`VoiceFailure::Unsupported`] says under "Connection failed".
pub const UNSUPPORTED_MESSAGE: &str = "This call uses a voice engine or encryption that this \
     client does not support yet.";

impl VoiceFailure {
    /// The explanation shown with "Connection failed", for the failures that have one;
    /// `None` for the others, which show only the status line as the original does.
    #[must_use]
    pub const fn message(&self) -> Option<&'static str> {
        match self {
            Self::E2eeRequired => Some(E2EE_REQUIRED_MESSAGE),
            Self::Unsupported => Some(UNSUPPORTED_MESSAGE),
            Self::Timeout | Self::Gateway(_) | Self::Room(_) => None,
        }
    }
}

impl VoiceConnection {
    /// The channel the connection is in or heading for; a failed one names the channel it
    /// was for.
    #[must_use]
    pub fn target(&self) -> Option<VoiceTarget> {
        match self {
            Self::Idle => None,
            Self::AwaitingServer {
                guild_id,
                channel_id,
                ..
            } => Some(VoiceTarget {
                guild_id: *guild_id,
                channel_id: *channel_id,
            }),
            Self::Connecting { target, .. }
            | Self::Connected { target, .. }
            | Self::Reconnecting { target, .. }
            | Self::Failed { target, .. } => Some(*target),
        }
    }

    /// The connection id the server gave, once it has. The LiveKit identity of this client
    /// is `user_<user id>_<connection id>`.
    #[must_use]
    pub fn connection_id(&self) -> Option<&str> {
        match self {
            Self::Idle | Self::Failed { .. } => None,
            Self::AwaitingServer { moving, .. } => {
                moving.as_ref().map(|from| from.connection_id.as_str())
            }
            Self::Connecting { connection_id, .. }
            | Self::Connected { connection_id, .. }
            | Self::Reconnecting { connection_id, .. } => Some(connection_id),
        }
    }

    /// Whether the client is in a room right now (also while that room reconnects, and
    /// while a move away from it waits for the server).
    #[must_use]
    pub fn is_live(&self) -> bool {
        matches!(
            self,
            Self::Connected { .. }
                | Self::Reconnecting { .. }
                | Self::AwaitingServer {
                    moving: Some(_),
                    ..
                }
        )
    }
}

/// What the store has told the runtime and the gateway, so that it tells them again only
/// when something changed.
#[derive(Clone, Debug, Default)]
pub(crate) struct Link {
    /// A `Connect` was sent and neither a `Disconnect` nor the room's end followed.
    room_requested: bool,
    /// `StartCapture` was sent and `StopCapture` was not.
    capturing: bool,
    /// What the microphone track was last told; `None` for a room that has not been told.
    mic_muted: Option<bool>,
    /// The microphone bitrate ceiling the room was last told, in bit/s (#1561): with the
    /// `Connect`, then each change of its channel's bitrate or its guild's maximum.
    mic_bitrate: Option<u32>,
    /// Whether the room was last told to send the microphone in two channels (#1562): with
    /// the `Connect`, then each change of the channel's bitrate or the stereo settings.
    mic_stereo: Option<bool>,
    /// What the gateway was last sent for this connection.
    sent: Option<Announced>,
    /// The next room is joined as a move from another account's call (multi-instance spec
    /// §8): its self-join chime is not played, as for a move between channels.
    arriving_by_move: bool,
    /// The sound to play when the room asked for is joined: the self-join chime for a fresh
    /// join; nothing for a move (its sound played at the click) or a replaced room.
    join_chime: Option<Chime>,
    /// A move between channels of a guild was asked for with this connection id and the
    /// server has not yet said that the connection left the channel it comes from. The
    /// gateway accepts such a move by first announcing the connection without a channel
    /// (`guild_voice_connection_move.erl`, `disconnect_old_connection`), then sends
    /// `VOICE_SERVER_UPDATE` for the new channel, in either order as they reach the client,
    /// and the state in the new channel once the media server saw the client there. That
    /// one announcement is the move, not the end of the connection (issue #1540).
    move_leave_expected: Option<String>,
}

/// What an op 4 says about this client besides where it is: the user's switches, its own
/// camera, its own screen share and the streams it watches (its own key among them while it
/// shares). Every op 4 carries all of it; a list left empty would stop the watching, a
/// `self_stream` or `self_video` left out would end the share or the camera.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Announced {
    self_mute: bool,
    self_deaf: bool,
    /// The camera, once the room published it in this channel (Camera spec §6.1).
    pub(crate) self_video: bool,
    pub(crate) self_stream: bool,
    pub(crate) viewer_stream_keys: Vec<String>,
}

/// How a connection is taken down.
#[derive(Clone, Copy)]
struct Close {
    /// Send `VoiceCommand::Disconnect` if a room was asked for.
    leave_room: bool,
    /// Send the op 4 leave form if the server gave a connection id.
    tell_gateway: bool,
    /// Play the disconnect sound if the client was in a room.
    chime: bool,
}

impl Voice {
    /// The server's state of this client's own connection, if it is in voice.
    #[must_use]
    pub fn own_state(&self) -> Option<&VoiceState> {
        self.states.by_connection(self.connection.connection_id()?)
    }

    /// Whether the microphone is open for a call (`StartCapture` without `StopCapture`).
    pub(crate) fn is_capturing(&self) -> bool {
        self.link.capturing
    }

    /// Runs the connection machine for one event. Called only while an account is logged
    /// in, after the voice states and the settings took the event in. `channels` is where
    /// the bitrate of the channel is looked up when the capture starts.
    pub(crate) fn reduce_connection(
        &mut self,
        machine: &mut MachineVoice,
        event: &CoreEvent,
        me: Snowflake,
        channels: &Channels,
        guilds: &Guilds,
        clock: Clock,
        effects: &mut Effects<'_>,
    ) {
        self.confirm.set_me(me);
        if let CoreEvent::GatewayState(state) = event {
            self.confirm
                .set_gateway_live(matches!(state, GatewayState::Ready { .. }));
        }
        match event {
            CoreEvent::User(action) => self.on_user(machine, action, channels, effects),
            CoreEvent::Gateway(event) => {
                self.on_gateway(machine, event, me, channels, guilds, effects);
            }
            CoreEvent::GatewayError(error) => self.on_gateway_error(machine, error, effects),
            CoreEvent::Timer(id) => self.on_timer(*id, effects),
            CoreEvent::Voice(event) => self.on_room(machine, event, channels, clock, effects),
            _ => {}
        }
        // Before the gateway is told: the watched streams go into the op 4. Watching may
        // join a channel itself.
        self.reduce_watch(machine, event, channels, effects);
        if let Some(connection_id) = self.connection.connection_id() {
            self.confirm.remember_connection(connection_id);
        }
        self.sync(machine, effects);
        // After the channels and the guilds took the event in (a `CHANNEL_UPDATE`, a
        // `GUILD_UPDATE`) and after the connection: the room's microphone follows.
        self.sync_mic_publish(machine, channels, guilds, effects);
        // After the connection: the live room reads where this client is now.
        self.reduce_live(machine, event, me, effects);
        // After the live room: the watched streams' playback follows its publications.
        self.reduce_remote_streams(machine, event, effects);
        self.reduce_advert(machine, event, me, effects);
    }

    /// Leaves the room when the account logs out. The gateway connection goes down with the
    /// session, which ends the connection on the server.
    pub(crate) fn end_session(&mut self, effects: &mut Effects<'_>) {
        self.close(
            Close {
                leave_room: true,
                tell_gateway: false,
                chime: false,
            },
            effects,
        );
    }

    fn on_user(
        &mut self,
        machine: &mut MachineVoice,
        action: &UserAction,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::JoinVoice {
                guild_id,
                channel_id,
            } => {
                let target = VoiceTarget {
                    guild_id: *guild_id,
                    channel_id: *channel_id,
                };
                // A new attempt replaces the refusal of the last one.
                self.refusal = None;
                if self.is_full(target, channels) {
                    // The original's pre-check (`VoiceChannelConnector.tsx:55-63`): the
                    // "Voice channel full" modal and no request; the connection stays.
                    self.refusal = Some(GatewayErrorCode::VoiceChannelFull);
                } else {
                    // Then `checkMultipleConnections` (#1539).
                    self.join_or_ask(machine, target, Then::Join, channels, effects);
                }
            }
            UserAction::LeaveVoice => self.leave(effects),
            UserAction::RetryVoice => {
                if let VoiceConnection::Failed { target, .. } = &self.connection {
                    let target = *target;
                    self.join_or_ask(machine, target, Then::Join, channels, effects);
                }
            }
            UserAction::ConfirmVoiceConnection(choice) => {
                self.answer_confirm(machine, *choice, channels, effects);
            }
            UserAction::DismissVoiceError => {
                self.refusal = None;
                self.stream_audio_failed = false;
                self.encoder_fallback = false;
                if matches!(self.connection, VoiceConnection::Failed { .. }) {
                    self.connection = VoiceConnection::Idle;
                }
            }
            UserAction::ToggleSelfMute => {
                self.toggle_self_mute(machine);
                effects.push(Effect::Audio(AudioCommand::PlayChime(
                    if machine.local.self_mute {
                        Chime::Mute
                    } else {
                        Chime::Unmute
                    },
                )));
            }
            UserAction::ToggleSelfDeaf => {
                self.toggle_self_deaf(machine);
                effects.push(Effect::Audio(AudioCommand::PlayChime(
                    if machine.local.self_deaf {
                        Chime::Deafen
                    } else {
                        Chime::Undeafen
                    },
                )));
            }
            _ => {}
        }
    }

    /// Whether joining `target` would go over its user limit: the connections in it other
    /// than this client's own reach the limit. A channel the connection is in or heading for
    /// is never full to it.
    pub(crate) fn is_full(&self, target: VoiceTarget, channels: &Channels) -> bool {
        let heading_there = !matches!(
            self.connection,
            VoiceConnection::Idle | VoiceConnection::Failed { .. }
        ) && self.connection.target() == Some(target);
        if heading_there || target.guild_id.is_none() {
            return false;
        }
        let Some(limit) = super::channel_user_limit(channels, target.channel_id) else {
            return false;
        };
        let own = self.connection.connection_id();
        let others = self
            .states
            .in_channel(target.channel_id)
            .filter(|state| Some(state.connection_id.as_str()) != own)
            .count();
        u32::try_from(others).unwrap_or(u32::MAX) >= limit
    }

    /// The user left voice, or gave up joining.
    pub(super) fn leave(&mut self, effects: &mut Effects<'_>) {
        self.close(
            Close {
                leave_room: true,
                tell_gateway: true,
                chime: true,
            },
            effects,
        );
    }

    /// The user clicked a voice channel, or answered or started a call.
    pub(super) fn join(
        &mut self,
        machine: &MachineVoice,
        target: VoiceTarget,
        effects: &mut Effects<'_>,
    ) {
        match &self.connection {
            VoiceConnection::Idle | VoiceConnection::Failed { .. } => {}
            // Already there, or on the way.
            other if other.target() == Some(target) => return,
            // Another channel of the same guild: the connection moves.
            VoiceConnection::Connected {
                target: current,
                connection_id,
                endpoint,
                since,
            } if current.guild_id.is_some() && current.guild_id == target.guild_id => {
                let from = MovingFrom {
                    channel_id: current.channel_id,
                    connection_id: connection_id.clone(),
                    endpoint: endpoint.clone(),
                    since: *since,
                    left: false,
                    rejoin: false,
                };
                // The original plays the move sound as the user moves (not while deafened),
                // and no join sound when the new room is joined.
                if !self.effective_deaf(machine) {
                    effects.push(Effect::Audio(AudioCommand::PlayChime(Chime::UserMove)));
                }
                self.send_state(machine, target, Some(from.connection_id.clone()), effects);
                self.link.move_leave_expected = Some(from.connection_id.clone());
                self.connection = VoiceConnection::AwaitingServer {
                    guild_id: target.guild_id,
                    channel_id: target.channel_id,
                    since: effects.schedule(JOIN_TIMEOUT),
                    moving: Some(from),
                };
                return;
            }
            // Anything else in progress is given up first.
            _ => self.close(
                Close {
                    leave_room: true,
                    tell_gateway: true,
                    chime: true,
                },
                effects,
            ),
        }
        self.start_join(machine, target, effects);
    }

    /// A fresh join: op 4 without a connection id, then up to [`JOIN_TIMEOUT`] of waiting.
    fn start_join(
        &mut self,
        machine: &MachineVoice,
        target: VoiceTarget,
        effects: &mut Effects<'_>,
    ) {
        self.send_state(machine, target, None, effects);
        self.connection = VoiceConnection::AwaitingServer {
            guild_id: target.guild_id,
            channel_id: target.channel_id,
            since: effects.schedule(JOIN_TIMEOUT),
            moving: None,
        };
    }

    /// Sends op 4 for `target` with the user's switches and the watched streams (the fork's
    /// `sendVoiceStateConnect`).
    fn send_state(
        &mut self,
        machine: &MachineVoice,
        target: VoiceTarget,
        connection_id: Option<String>,
        effects: &mut Effects<'_>,
    ) {
        let announced = self.announced(machine, target);
        self.send_with(target, connection_id, announced, effects);
    }

    /// Sends op 4 for `target` saying `announced`.
    fn send_with(
        &mut self,
        target: VoiceTarget,
        connection_id: Option<String>,
        announced: Announced,
        effects: &mut Effects<'_>,
    ) {
        let mut params = VoiceStateUpdateParams::join(
            target.guild_id,
            target.channel_id,
            announced.self_mute,
            announced.self_deaf,
        );
        params.self_video = announced.self_video;
        params.self_stream = announced.self_stream;
        params
            .viewer_stream_keys
            .clone_from(&announced.viewer_stream_keys);
        params.connection_id = connection_id;
        effects.push(Effect::SendGateway(params.into_envelope()));
        self.link.sent = Some(announced);
    }

    /// Sends op 4 for the connection, which is in `target`, saying `announced`: a step of the
    /// screen share's start or stop that differs from what the state says.
    pub(crate) fn send_announced(
        &mut self,
        target: VoiceTarget,
        announced: Announced,
        effects: &mut Effects<'_>,
    ) {
        let connection_id = self.connection.connection_id().map(str::to_owned);
        self.send_with(target, connection_id, announced, effects);
    }

    /// Whether the last op 4 said `self_stream: true`.
    pub(crate) fn sent_self_stream(&self) -> bool {
        self.link.sent.as_ref().is_some_and(|sent| sent.self_stream)
    }

    fn on_gateway(
        &mut self,
        machine: &MachineVoice,
        event: &GatewayEvent,
        me: Snowflake,
        channels: &Channels,
        guilds: &Guilds,
        effects: &mut Effects<'_>,
    ) {
        match event {
            // A new gateway session whose `READY` lists the guild without this client's
            // connection: the server ended it with the old session (`session_lifecycle.erl`
            // `try_voice_disconnect`), and an op 4 naming it would be refused. The client
            // joins the same channel again, keeping the room up until the new one is there.
            GatewayEvent::Ready(ready) if self.lost_with_the_session(ready) => {
                self.rejoin(machine, effects);
            }
            // The gateway connection was replaced: whatever op 4 said last may not have
            // arrived, and the server needs to hear that this session still holds the
            // connection. The room stays up meanwhile.
            GatewayEvent::Ready(_) | GatewayEvent::Resumed => self.resend_state(machine, effects),
            GatewayEvent::VoiceServerUpdate(update) => {
                self.on_server_update(machine, update, channels, guilds, effects);
            }
            GatewayEvent::VoiceStateUpdate(state) => self.on_voice_state(state, me, effects),
            // The guild is gone (left, removed, an outage) and its channels with it.
            GatewayEvent::GuildDelete { id, .. }
                if self
                    .connection
                    .target()
                    .is_some_and(|target| target.guild_id == Some(*id))
                    && !matches!(self.connection, VoiceConnection::Failed { .. }) =>
            {
                self.close(
                    Close {
                        leave_room: true,
                        tell_gateway: false,
                        chime: true,
                    },
                    effects,
                );
            }
            _ => {}
        }
    }

    /// The channel whose room is up or being joined: the one being joined, or during a move
    /// between channels, the one the room is still in.
    fn room_channel(&self) -> Option<Snowflake> {
        match &self.connection {
            VoiceConnection::Connecting { target, .. }
            | VoiceConnection::Connected { target, .. }
            | VoiceConnection::Reconnecting { target, .. } => Some(target.channel_id),
            VoiceConnection::AwaitingServer {
                moving: Some(from), ..
            } => Some(from.channel_id),
            VoiceConnection::AwaitingServer { moving: None, .. }
            | VoiceConnection::Idle
            | VoiceConnection::Failed { .. } => None,
        }
    }

    /// Tells the room the microphone bitrate of its channel when that changed since the
    /// room was told (#1561, the original's `refreshMicrophonePublishSettingsForChannel` on
    /// `CHANNEL_UPDATE`): another bitrate for the channel, another maximum for its guild.
    /// Other channels' changes do nothing. Then whether the microphone goes out in two
    /// channels (#1562): the original republishes it when the stereo setting changes; here
    /// also when the channel's bitrate crosses the stereo threshold, since the capture
    /// follows it ([`capture_config`](crate::voice::capture_config)).
    fn sync_mic_publish(
        &mut self,
        machine: &MachineVoice,
        channels: &Channels,
        guilds: &Guilds,
        effects: &mut Effects<'_>,
    ) {
        if !self.link.room_requested {
            return;
        }
        let (Some(told), Some(channel_id)) = (self.link.mic_bitrate, self.room_channel()) else {
            return;
        };
        let bitrate = channel_mic_bitrate(channel_id, channels, guilds);
        if bitrate != told {
            tracing::debug!(
                kbps = bitrate / 1000,
                "voice: the channel's microphone bitrate changed"
            );
            effects.push(Effect::Voice(VoiceCommand::SetMicrophoneBitrate(bitrate)));
            self.link.mic_bitrate = Some(bitrate);
        }
        let stereo = sends_stereo(&machine.settings, bitrate);
        if self.link.mic_stereo != Some(stereo) {
            tracing::debug!(stereo, "voice: the microphone's channel count changed");
            effects.push(Effect::Voice(VoiceCommand::SetMicrophoneStereo(stereo)));
            self.link.mic_stereo = Some(stereo);
        }
    }

    /// Whether `ready` shows that the server no longer has this client's guild connection:
    /// in a room or on the way into one, and the guild is listed (available) without it. A
    /// DM call's connections are not in `READY`, so a call is never judged lost here.
    fn lost_with_the_session(&self, ready: &ReadyPayload) -> bool {
        let (Some(target), Some(connection_id)) =
            (self.connection.target(), self.connection.connection_id())
        else {
            return false;
        };
        if !matches!(
            self.connection,
            VoiceConnection::Connecting { .. }
                | VoiceConnection::Connected { .. }
                | VoiceConnection::Reconnecting { .. }
        ) {
            return false;
        }
        let Some(guild_id) = target.guild_id else {
            return false;
        };
        ready
            .guilds
            .iter()
            .find(|guild| guild.id == guild_id && !guild.unavailable)
            .is_some_and(|guild| {
                !guild
                    .voice_states
                    .iter()
                    .any(|state| state.connection_id == connection_id)
            })
    }

    /// Joins the channel of the lost connection again (op 4 without a connection id), the
    /// room staying up meanwhile; no chime. A refusal or no answer ends the call as a move
    /// that left its channel does.
    fn rejoin(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        let (target, connection_id, endpoint, since) = match &self.connection {
            VoiceConnection::Connected {
                target,
                connection_id,
                endpoint,
                since,
            }
            | VoiceConnection::Reconnecting {
                target,
                connection_id,
                endpoint,
                since,
                ..
            } => (*target, connection_id.clone(), endpoint.clone(), *since),
            // Not in the room yet: there is no join time. A rejoin never goes back to the
            // room it came from (`left`), so `since` is never read.
            VoiceConnection::Connecting {
                target,
                connection_id,
                endpoint,
            } => (
                *target,
                connection_id.clone(),
                endpoint.clone(),
                Timestamp::UNIX_EPOCH,
            ),
            _ => return,
        };
        tracing::info!(
            channel = %target.channel_id,
            "voice: the new gateway session lost the connection; joining again"
        );
        self.send_state(machine, target, None, effects);
        // The voice states kept the old connection through the `READY` as this client's own;
        // the server has none, and the new one comes with its own `VOICE_STATE_UPDATE`.
        self.states.remove_connection(&connection_id);
        // A removal of the old connection that still arrives is the one expected.
        self.link.move_leave_expected = Some(connection_id.clone());
        self.connection = VoiceConnection::AwaitingServer {
            guild_id: target.guild_id,
            channel_id: target.channel_id,
            since: effects.schedule(JOIN_TIMEOUT),
            moving: Some(MovingFrom {
                channel_id: target.channel_id,
                connection_id,
                endpoint,
                since,
                left: true,
                rejoin: true,
            }),
        };
    }

    fn resend_state(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        if matches!(
            self.connection,
            VoiceConnection::Idle | VoiceConnection::Failed { .. }
        ) {
            return;
        }
        if let Some(target) = self.connection.target() {
            let connection_id = self.connection.connection_id().map(str::to_owned);
            self.send_state(machine, target, connection_id, effects);
        }
    }

    fn on_server_update(
        &mut self,
        machine: &MachineVoice,
        update: &VoiceServerUpdate,
        channels: &Channels,
        guilds: &Guilds,
        effects: &mut Effects<'_>,
    ) {
        let (connection_id, channel_id) = match update {
            VoiceServerUpdate::Sfu {
                connection_id,
                channel_id,
                ..
            }
            | VoiceServerUpdate::FluxerVoice {
                connection_id,
                channel_id,
                ..
            } => (connection_id, channel_id),
            VoiceServerUpdate::P2p => {
                tracing::debug!("ignoring a peer-to-peer voice server update");
                return;
            }
        };
        let target = match &self.connection {
            VoiceConnection::AwaitingServer {
                guild_id,
                channel_id: awaited,
                moving,
                ..
            } => {
                // The gateway keeps the connection id of a move; a join again gets a new one.
                let other_connection = moving
                    .as_ref()
                    .is_some_and(|from| !from.rejoin && from.connection_id != *connection_id);
                let other_channel = channel_id.is_some_and(|channel| channel != *awaited);
                if other_connection || other_channel {
                    tracing::debug!("ignoring a voice server update that is not the answer");
                    return;
                }
                VoiceTarget {
                    guild_id: *guild_id,
                    channel_id: *awaited,
                }
            }
            // A new token, another region, or the room of the channel a moderator moved
            // the connection to: the room is replaced without leaving.
            VoiceConnection::Connecting {
                target,
                connection_id: current,
                ..
            }
            | VoiceConnection::Connected {
                target,
                connection_id: current,
                ..
            }
            | VoiceConnection::Reconnecting {
                target,
                connection_id: current,
                ..
            } => {
                if current != connection_id {
                    tracing::debug!("ignoring a voice server update for another connection");
                    return;
                }
                VoiceTarget {
                    guild_id: target.guild_id,
                    channel_id: channel_id.unwrap_or(target.channel_id),
                }
            }
            VoiceConnection::Idle | VoiceConnection::Failed { .. } => {
                tracing::debug!("ignoring a voice server update outside a connection");
                return;
            }
        };

        let VoiceServerUpdate::Sfu {
            token,
            endpoint,
            e2ee_key,
            ..
        } = update
        else {
            tracing::warn!("the call is on a voice engine this client does not support");
            // Holds the server's connection id, so that closing gives the connection back.
            self.connection = VoiceConnection::Connecting {
                target,
                connection_id: connection_id.clone(),
                endpoint: String::new(),
            };
            self.fail(
                VoiceFailure::Unsupported,
                Close {
                    leave_room: true,
                    tell_gateway: true,
                    chime: true,
                },
                effects,
            );
            return;
        };

        // The original's self-join chime: when the room of a fresh join is joined, never for
        // a move or for a room that replaces the one the client is in.
        // Nor for a join that is a move from another account's call (multi-instance spec §8).
        let by_move = std::mem::take(&mut self.link.arriving_by_move);
        self.link.join_chime = (matches!(
            self.connection,
            VoiceConnection::AwaitingServer { moving: None, .. }
        ) && !by_move)
            .then_some(Chime::UserJoin);
        self.connection = VoiceConnection::Connecting {
            target,
            connection_id: connection_id.clone(),
            endpoint: endpoint.clone(),
        };
        match Url::parse(endpoint) {
            Ok(url) => {
                // Without the experimental setting the client identified as not capable; a key
                // the server sends all the same is not used (Voice spec §8).
                let e2ee_key = e2ee_key
                    .as_ref()
                    .filter(|_| machine.settings.experimental_e2ee)
                    .cloned();
                let max_bitrate = channel_mic_bitrate(target.channel_id, channels, guilds);
                let stereo = sends_stereo(&machine.settings, max_bitrate);
                effects.push(Effect::Voice(VoiceCommand::Connect {
                    url,
                    token: token.clone(),
                    e2ee_key,
                    max_bitrate,
                    stereo,
                }));
                tracing::debug!(
                    kbps = max_bitrate / 1000,
                    stereo,
                    "voice: joining with the channel's microphone bitrate"
                );
                self.link.room_requested = true;
                self.link.mic_bitrate = Some(max_bitrate);
                self.link.mic_stereo = Some(stereo);
                // The new room's track starts muted, whatever the old one was.
                self.link.mic_muted = None;
                // And it announces its participants from scratch.
                self.live.reset_room();
            }
            Err(error) => {
                tracing::warn!(%error, "the voice server update has an unusable endpoint");
                self.fail(
                    VoiceFailure::Room(format!("unusable voice endpoint: {error}")),
                    Close {
                        leave_room: true,
                        tell_gateway: true,
                        chime: true,
                    },
                    effects,
                );
            }
        }
    }

    /// A `VOICE_STATE_UPDATE`. Only one for this client's own connection matters here:
    /// without a channel it ends the connection (kicked, channel deleted), unless it is the
    /// server taking the connection out of the channel a move comes from; with another
    /// channel the connection was moved by a moderator.
    fn on_voice_state(&mut self, state: &VoiceState, me: Snowflake, effects: &mut Effects<'_>) {
        if state.user_id != me
            || self.connection.connection_id() != Some(state.connection_id.as_str())
        {
            return;
        }
        if self.link.move_leave_expected.as_deref() == Some(state.connection_id.as_str()) {
            match state.channel_id {
                // The move was accepted: the connection left the channel it comes from and
                // goes on to the new one with `VOICE_SERVER_UPDATE`.
                None => {
                    self.link.move_leave_expected = None;
                    if let VoiceConnection::AwaitingServer {
                        moving: Some(from), ..
                    } = &mut self.connection
                    {
                        from.left = true;
                    }
                    tracing::debug!("the server took the connection out of the channel it left");
                    return;
                }
                // A server that moves the connection in place: no leave is coming.
                Some(channel_id)
                    if self
                        .connection
                        .target()
                        .is_some_and(|target| target.channel_id == channel_id) =>
                {
                    self.link.move_leave_expected = None;
                }
                Some(_) => {}
            }
        }
        let Some(channel_id) = state.channel_id else {
            self.close(
                Close {
                    leave_room: true,
                    tell_gateway: false,
                    chime: true,
                },
                effects,
            );
            return;
        };
        match &mut self.connection {
            VoiceConnection::Connecting { target, .. }
            | VoiceConnection::Connected { target, .. }
            | VoiceConnection::Reconnecting { target, .. } => target.channel_id = channel_id,
            VoiceConnection::AwaitingServer {
                moving: Some(from), ..
            } => from.channel_id = channel_id,
            _ => {}
        }
    }

    fn on_gateway_error(
        &mut self,
        machine: &MachineVoice,
        error: &GatewayError,
        effects: &mut Effects<'_>,
    ) {
        let reason = match &error.code {
            GatewayErrorCode::VoiceE2eeRequired if machine.settings.experimental_e2ee => {
                VoiceFailure::Unsupported
            }
            GatewayErrorCode::VoiceE2eeRequired => VoiceFailure::E2eeRequired,
            code => VoiceFailure::Gateway(code.clone()),
        };
        let silent = error.code == GatewayErrorCode::VoicePermissionDenied;
        match &self.connection {
            // The original aborts a join it may not make without a word.
            VoiceConnection::AwaitingServer { moving: None, .. } if silent => self.close(
                Close {
                    leave_room: false,
                    tell_gateway: false,
                    chime: false,
                },
                effects,
            ),
            // A first join refused with a modal ends without a panel: the modal alone says
            // why (`preConnectAbortGatewayErrorCodes`, `abortConnection` of
            // `MediaEngineFacadeStateMachine.ts:395-497`; #634).
            VoiceConnection::AwaitingServer { moving: None, .. }
                if RefusalModal::for_code(&error.code).is_some() =>
            {
                self.close(
                    Close {
                        leave_room: false,
                        tell_gateway: false,
                        chime: false,
                    },
                    effects,
                );
                self.refusal = Some(error.code.clone());
            }
            VoiceConnection::AwaitingServer { moving: None, .. } => self.fail(
                reason,
                Close {
                    leave_room: false,
                    tell_gateway: false,
                    chime: false,
                },
                effects,
            ),
            // Refused after the server took the connection out of the channel it came from:
            // there is nothing to stay in.
            VoiceConnection::AwaitingServer {
                moving: Some(MovingFrom { left: true, .. }),
                ..
            } => self.fail(
                reason,
                Close {
                    leave_room: true,
                    tell_gateway: true,
                    chime: true,
                },
                effects,
            ),
            VoiceConnection::AwaitingServer {
                moving: Some(_), ..
            } => {
                tracing::debug!(code = %error.code, "the voice move was refused");
                self.abandon_move();
                // The room stays; the refusal still shows its modal, as the original's.
                if RefusalModal::for_code(&error.code).is_some() {
                    self.refusal = Some(error.code.clone());
                }
            }
            VoiceConnection::Connecting { .. }
            | VoiceConnection::Connected { .. }
            | VoiceConnection::Reconnecting { .. }
                if connection_is_gone(&error.code) =>
            {
                self.fail(
                    reason,
                    Close {
                        leave_room: true,
                        tell_gateway: false,
                        chime: true,
                    },
                    effects,
                );
            }
            _ => {}
        }
    }

    fn on_timer(&mut self, id: TimerId, effects: &mut Effects<'_>) {
        match &self.connection {
            VoiceConnection::AwaitingServer {
                since,
                moving: None,
                ..
            } if *since == id => self.fail(
                VoiceFailure::Timeout,
                Close {
                    leave_room: false,
                    tell_gateway: false,
                    chime: false,
                },
                effects,
            ),
            // The connection already left the channel it came from: the move failed, and the
            // room of that channel is left too.
            VoiceConnection::AwaitingServer {
                since,
                moving: Some(MovingFrom { left: true, .. }),
                ..
            } if *since == id => self.fail(
                VoiceFailure::Timeout,
                Close {
                    leave_room: true,
                    tell_gateway: true,
                    chime: true,
                },
                effects,
            ),
            VoiceConnection::AwaitingServer {
                since,
                moving: Some(_),
                ..
            } if *since == id => {
                tracing::debug!("the voice move was not answered");
                self.abandon_move();
            }
            _ => {}
        }
    }

    /// A move that did not happen: the client is still in the room it came from.
    fn abandon_move(&mut self) {
        self.link.move_leave_expected = None;
        if let VoiceConnection::AwaitingServer {
            guild_id,
            moving: Some(from),
            ..
        } = &self.connection
        {
            self.connection = VoiceConnection::Connected {
                target: VoiceTarget {
                    guild_id: *guild_id,
                    channel_id: from.channel_id,
                },
                connection_id: from.connection_id.clone(),
                endpoint: from.endpoint.clone(),
                since: from.since,
            };
        }
    }

    /// What the gateway is told for a connection in `target`: the user's switches, with
    /// push-to-talk counting as muted while the key is not held, the camera and the screen
    /// share once each is published there, and the watched streams it accepts there,
    /// followed by the own key while sharing.
    pub(crate) fn announced(&self, machine: &MachineVoice, target: VoiceTarget) -> Announced {
        let own_key = self.own_stream_key(target);
        let mut viewer_stream_keys = self.announced_keys(target);
        let self_stream = own_key.is_some();
        viewer_stream_keys.extend(own_key);
        Announced {
            self_mute: machine.announced_self_mute(),
            self_deaf: machine.local.self_deaf,
            self_video: self.camera_announced(target),
            self_stream,
            viewer_stream_keys,
        }
    }

    fn on_room(
        &mut self,
        machine: &MachineVoice,
        event: &VoiceEvent,
        channels: &Channels,
        clock: Clock,
        effects: &mut Effects<'_>,
    ) {
        if !self.link.room_requested {
            // What a room that was already left still had to say.
            return;
        }
        match event {
            VoiceEvent::Connected => {
                if let VoiceConnection::Connecting {
                    target,
                    connection_id,
                    endpoint,
                } = &self.connection
                {
                    self.connection = VoiceConnection::Connected {
                        target: *target,
                        connection_id: connection_id.clone(),
                        endpoint: endpoint.clone(),
                        since: clock.now(),
                    };
                    self.link.mic_muted = None;
                    if !self.link.capturing {
                        self.link.capturing = true;
                        let config = self.capture_config(machine, channels);
                        effects.push(Effect::Audio(AudioCommand::StartCapture(config)));
                        self.engine.capture = Some(config);
                    }
                    // Played while deafened too, as the original does.
                    if let Some(chime) = self.link.join_chime.take() {
                        effects.push(Effect::Audio(AudioCommand::PlayChime(chime)));
                    }
                }
            }
            VoiceEvent::Reconnecting => {
                if let VoiceConnection::Connected {
                    target,
                    connection_id,
                    endpoint,
                    since,
                } = &self.connection
                {
                    self.connection = VoiceConnection::Reconnecting {
                        target: *target,
                        connection_id: connection_id.clone(),
                        endpoint: endpoint.clone(),
                        since: *since,
                    };
                }
            }
            VoiceEvent::Reconnected => {
                if let VoiceConnection::Reconnecting {
                    target,
                    connection_id,
                    endpoint,
                    since,
                } = &self.connection
                {
                    self.connection = VoiceConnection::Connected {
                        target: *target,
                        connection_id: connection_id.clone(),
                        endpoint: endpoint.clone(),
                        since: *since,
                    };
                }
            }
            VoiceEvent::ConnectFailed { error } => {
                if matches!(self.connection, VoiceConnection::Connecting { .. }) {
                    self.link.room_requested = false;
                    self.room_ended(VoiceFailure::Room(error.clone()), effects);
                }
            }
            // The answer to this client's own `Disconnect` is not news.
            VoiceEvent::Disconnected { reason } if *reason != DisconnectReason::ClientInitiated => {
                self.link.room_requested = false;
                self.room_ended(VoiceFailure::Room(reason.to_string()), effects);
            }
            _ => {}
        }
    }

    /// The room is gone without the user having asked: the connection failed, and the
    /// server is told so that nobody sees a ghost in the channel.
    fn room_ended(&mut self, reason: VoiceFailure, effects: &mut Effects<'_>) {
        self.fail(
            reason,
            Close {
                leave_room: false,
                tell_gateway: true,
                chime: true,
            },
            effects,
        );
    }

    fn fail(&mut self, reason: VoiceFailure, how: Close, effects: &mut Effects<'_>) {
        let target = self.connection.target();
        self.close(how, effects);
        if let Some(target) = target {
            self.connection = VoiceConnection::Failed { target, reason };
        }
    }

    /// Ends whatever is going on and goes to `Idle`: the room, the capture, and (if asked)
    /// the server's side of the connection, in that order.
    fn close(&mut self, how: Close, effects: &mut Effects<'_>) {
        // The camera's capture stops first, before the room or the gateway hears anything
        // (Camera spec §13.2).
        self.camera_connection_closed(effects);
        let connection = std::mem::replace(&mut self.connection, VoiceConnection::Idle);
        // In a room, or on the way into one: leaving it is heard, also before the room
        // answered (a join that takes long is left by the user while still connecting).
        let had_room = self.link.room_requested || self.link.capturing;
        if how.leave_room && self.link.room_requested {
            effects.push(Effect::Voice(VoiceCommand::Disconnect));
        }
        let was_capturing = self.link.capturing;
        if was_capturing {
            effects.push(Effect::Audio(AudioCommand::StopCapture));
        }
        if how.tell_gateway
            && let Some(connection_id) = connection.connection_id()
        {
            let guild_id = connection.target().and_then(|target| target.guild_id);
            let leave = VoiceStateUpdateParams::leave(guild_id, Some(connection_id.to_owned()));
            effects.push(Effect::SendGateway(leave.into_envelope()));
        }
        if how.chime && had_room {
            effects.push(Effect::Audio(AudioCommand::PlayChime(
                Chime::VoiceDisconnect,
            )));
        }
        self.link.room_requested = false;
        self.link.capturing = false;
        self.link.mic_muted = None;
        self.link.mic_bitrate = None;
        self.link.mic_stereo = None;
        self.link.sent = None;
        self.link.join_chime = None;
        self.link.arriving_by_move = false;
        self.link.move_leave_expected = None;
        self.live.clear();
    }

    /// The join on its way is a move from another account's call (multi-instance spec §8):
    /// the move chime played as the other account left, so its room is joined without the
    /// self-join chime. Nothing while no join is on its way.
    pub(crate) fn arrive_by_move(&mut self) {
        if matches!(
            self.connection,
            VoiceConnection::AwaitingServer { moving: None, .. }
        ) {
            self.link.arriving_by_move = true;
        }
    }

    /// Whether this connection is in a call or on its way into one: anything but idle or
    /// failed. The [`Client`](crate::Client) lets one account at a time be so (spec §8).
    #[must_use]
    pub fn in_voice(&self) -> bool {
        !matches!(
            self.connection,
            VoiceConnection::Idle | VoiceConnection::Failed { .. }
        )
    }

    /// Tells the gateway what the state says, if the last op 4 said something else.
    pub(crate) fn sync_announced(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        if let Some(connection_id) = self.connection.connection_id().map(str::to_owned)
            && let Some(target) = self.connection.target()
            && self.link.sent.as_ref() != Some(&self.announced(machine, target))
        {
            self.send_state(machine, target, Some(connection_id), effects);
        }
    }

    /// The machine's mute or deafen changed outside this account's reducers (multi-instance
    /// plan, Task 10): the voice state (op 4) and the microphone track follow it.
    pub(crate) fn follow_local(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        self.sync(machine, effects);
    }

    /// Brings the gateway and the microphone track in line with the state.
    fn sync(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        self.sync_announced(machine, effects);
        if self.connection.is_live() {
            let muted = self.mic_withheld(machine);
            if self.link.mic_muted != Some(muted) {
                effects.push(Effect::Voice(VoiceCommand::SetMicrophoneMuted(muted)));
                self.link.mic_muted = Some(muted);
            }
        }
    }
}

/// Gateway errors that mean the server no longer has this client's connection.
fn connection_is_gone(code: &GatewayErrorCode) -> bool {
    matches!(
        code,
        GatewayErrorCode::VoiceConnectionNotFound
            | GatewayErrorCode::VoiceUserNotInVoice
            | GatewayErrorCode::VoicePendingExpired
            | GatewayErrorCode::VoiceNonceMismatch
    )
}

/// The microphone bitrate ceiling of a call in `channel_id`, in bit/s
/// ([`mic_bitrate`](crate::voice::mic_bitrate)): its bitrate within its guild's maximum, the
/// default for a channel without one (a DM call) or one the store does not have.
fn channel_mic_bitrate(channel_id: Snowflake, channels: &Channels, guilds: &Guilds) -> u32 {
    let channel = channels.by_id.get(&channel_id);
    let features = channel
        .and_then(|channel| channel.guild_id)
        .and_then(|guild_id| guilds.by_id.get(&guild_id))
        .map_or(&[][..], |record| record.guild.features.as_slice());
    crate::voice::mic_bitrate(channel.and_then(|channel| channel.bitrate), features)
}
