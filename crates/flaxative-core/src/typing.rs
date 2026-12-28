//! Typing: who else is typing where, and telling the server that the user is.
//!
//! The store has no clock, so both time limits are timers. Every `TYPING_START` starts a
//! [`TYPING_EXPIRY`] timer and remembers its id for that user; the indicator goes away when
//! the timer with the remembered id fires, so an earlier timer of the same user (who kept
//! typing) is ignored. Outgoing typing works the same way with [`TYPING_THROTTLE`].

use std::collections::HashMap;
use std::time::Duration;

use fluxer_proto::{GatewayEvent, Snowflake};

use crate::app::App;
use crate::channels::Channels;
use crate::effect::{ApiRequest, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::ids::TimerId;

/// How long a typing indicator stays without another `TYPING_START`
/// (`fork:fluxer_app/src/features/typing/rolling/TypingSendThrottle.ts`).
pub const TYPING_EXPIRY: Duration = Duration::from_secs(10);

/// The shortest time between two typing announcements for one channel (same file).
pub const TYPING_THROTTLE: Duration = Duration::from_secs(8);

/// How long the composer waits after the first keystroke before announcing typing
/// (`TYPING_ROLLING_SEND_DELAY_MS`, same file).
pub const TYPING_SEND_DELAY: Duration = Duration::from_millis(1500);

/// After this long without an announcement the next keystroke announces at once
/// (`TYPING_ROLLING_IMMEDIATE_SEND_IDLE_MS`, same file).
pub const TYPING_IDLE_SEND: Duration = Duration::from_secs(16);

/// Who is typing where.
#[derive(Clone, Debug, Default)]
pub struct TypingState {
    /// Channel, then user, to the timer that ends that user's indicator. (The plan has an
    /// `Instant` here; the store does not read a clock, see the module docs.)
    pub by_channel: HashMap<Snowflake, HashMap<Snowflake, TimerId>>,
    /// Channels the user's own typing was announced in, to the timer that ends the window.
    announced: HashMap<Snowflake, TimerId>,
    /// The Foundation path's drafts as typed, for the typing rule's previous value and the
    /// echo of a sent draft (Daily use 22b).
    drafts: SendEcho,
}

impl TypingState {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        me: Snowflake,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::Gateway(event) => match event {
                GatewayEvent::TypingStart {
                    channel_id,
                    user_id,
                    ..
                } => {
                    if *user_id == me || !channels.by_id.contains_key(channel_id) {
                        return;
                    }
                    let timer = effects.schedule(TYPING_EXPIRY);
                    self.by_channel
                        .entry(*channel_id)
                        .or_default()
                        .insert(*user_id, timer);
                }
                // Whoever sent a message has stopped typing it.
                GatewayEvent::MessageCreate(message) => {
                    self.stop(message.channel_id, message.author.id);
                }
                GatewayEvent::ChannelDelete(channel) => {
                    self.by_channel.remove(&channel.id);
                    self.announced.remove(&channel.id);
                    self.drafts.forget(channel.id);
                }
                // A new session: whatever was missed includes people stopping.
                GatewayEvent::Ready(_) => self.by_channel.clear(),
                _ => {}
            },
            CoreEvent::User(UserAction::DraftChanged { channel_id, text }) => {
                let previous = self.drafts.previous(*channel_id).to_owned();
                if self.drafts.changed(*channel_id, text) {
                    // The echo of the draft just sent: nobody is typing.
                    return;
                }
                if composer_typing(Some(&previous), text, false, true) != TypingDecision::Start
                    || self.announced.contains_key(channel_id)
                    || !channels.by_id.contains_key(channel_id)
                {
                    return;
                }
                effects.api(ApiRequest::Typing {
                    channel_id: *channel_id,
                });
                let timer = effects.schedule(TYPING_THROTTLE);
                self.announced.insert(*channel_id, timer);
            }
            // The server ends the indicator with the message, so the next keystroke
            // announces again.
            CoreEvent::User(UserAction::SendDraft(channel_id)) => {
                self.announced.remove(channel_id);
                self.drafts.sent(*channel_id);
            }
            CoreEvent::User(UserAction::SelectChannel(_)) => self.drafts.end_guards(),
            CoreEvent::Timer(timer) => self.expire(*timer),
            _ => {}
        }
    }

    fn stop(&mut self, channel_id: Snowflake, user_id: Snowflake) {
        if let Some(users) = self.by_channel.get_mut(&channel_id) {
            users.remove(&user_id);
            if users.is_empty() {
                self.by_channel.remove(&channel_id);
            }
        }
    }

    fn expire(&mut self, timer: TimerId) {
        self.announced.retain(|_, window| *window != timer);
        self.by_channel.retain(|_, users| {
            users.retain(|_, expiry| *expiry != timer);
            !users.is_empty()
        });
    }
}

/// What a change of the composer's text does to the user's typing announcement
/// ([`composer_typing`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypingDecision {
    /// Announce (or keep announcing) typing.
    Start,
    /// The text was emptied: a planned announcement is cancelled.
    Stop,
    /// Nothing changes.
    None,
}

/// The original's `decideComposerTyping` (`RollingComposerTypingGate.ts:15-37`, Daily use
/// 22b): `previous` is the composer's text before the change (`None` right after a channel
/// change), `value` the text now. Nothing while the composer is disabled (`enabled: false`),
/// while a message is edited, or when the text did not change; an emptied text stops; a
/// reaction shorthand (`+`, `+:name:`), a slash command or a replace command (`s/a/b`)
/// announces nothing; anything else starts.
#[must_use]
pub fn composer_typing(
    previous: Option<&str>,
    value: &str,
    editing: bool,
    enabled: bool,
) -> TypingDecision {
    if !enabled || editing || previous.is_none_or(|previous| previous == value) {
        return TypingDecision::None;
    }
    let content = value.trim();
    if content.is_empty() {
        return TypingDecision::Stop;
    }
    if is_reaction_shorthand(value)
        || is_emoji_reaction_shorthand(value)
        || value.starts_with('/')
        || crate::chat::composer::is_replace_command(value)
    {
        return TypingDecision::None;
    }
    TypingDecision::Start
}

/// `\w` of a JavaScript regular expression.
fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `REACTION_SHORTHAND_REGEX`, `/^\+(?!\w+):?(?!:)(\w+)?:?$/`
/// (`RollingComposerTypingGate.ts:6`): `+`, `+:`, `+:name`, `+:name:`.
fn is_reaction_shorthand(value: &str) -> bool {
    let Some(rest) = value.strip_prefix('+') else {
        return false;
    };
    if rest.starts_with(is_word) {
        return false;
    }
    let rest = rest.strip_prefix(':').unwrap_or(rest);
    if rest.starts_with(':') {
        return false;
    }
    matches!(rest.trim_start_matches(is_word), "" | ":")
}

/// `EMOJI_REACTION_REGEX`, `/^\s*\+:([a-z0-9_+~-]*):?$/i`
/// (`feat/messaging/utils/SlashCommandUtils.ts:8`).
fn is_emoji_reaction_shorthand(value: &str) -> bool {
    let Some(rest) = value.trim_start().strip_prefix("+:") else {
        return false;
    };
    let rest = rest.strip_suffix(':').unwrap_or(rest);
    rest.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '~' | '-'))
}

/// The draft echo race of #400 (Daily use 22b): a composer whose view has not caught up
/// with a send tells the store the text it still shows (a cursor move, a late snapshot
/// typed on). That text, the one just sent, is an echo: it must not bring the draft back.
/// The guard holds until the text changes to anything else or another channel is opened.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SendEcho {
    /// The text of each channel as last typed (the Foundation path has no other record of
    /// it once the send removed `ui.drafts`).
    typed: HashMap<Snowflake, String>,
    /// The text just sent in each channel, until the composer shows something else.
    sent: HashMap<Snowflake, String>,
}

impl SendEcho {
    /// The text of `channel_id` changed to `text`; `true` when it is the echo of the text
    /// just sent, which the caller ignores.
    pub(crate) fn changed(&mut self, channel_id: Snowflake, text: &str) -> bool {
        if self.is_echo(channel_id, text) {
            return true;
        }
        self.sent.remove(&channel_id);
        if text.is_empty() {
            self.typed.remove(&channel_id);
        } else {
            self.typed.insert(channel_id, text.to_owned());
        }
        false
    }

    /// Whether `text` is the echo of what was just sent in `channel_id`.
    pub(crate) fn is_echo(&self, channel_id: Snowflake, text: &str) -> bool {
        self.sent.get(&channel_id).is_some_and(|sent| sent == text)
    }

    /// The text of `channel_id` as last typed.
    pub(crate) fn previous(&self, channel_id: Snowflake) -> &str {
        self.typed.get(&channel_id).map_or("", String::as_str)
    }

    /// The text typed in `channel_id` was sent.
    pub(crate) fn sent(&mut self, channel_id: Snowflake) {
        if let Some(text) = self.typed.remove(&channel_id) {
            self.sent_text(channel_id, text);
        }
    }

    /// `text` was sent from `channel_id`'s composer, which the send emptied.
    pub(crate) fn sent_text(&mut self, channel_id: Snowflake, text: String) {
        self.typed.remove(&channel_id);
        if text.trim().is_empty() {
            self.sent.remove(&channel_id);
        } else {
            self.sent.insert(channel_id, text);
        }
    }

    /// Another channel is opened: its composer is built from the store again, so nothing it
    /// says is an echo.
    pub(crate) fn end_guards(&mut self) {
        self.sent.clear();
    }

    /// The channel is gone.
    pub(crate) fn forget(&mut self, channel_id: Snowflake) {
        self.typed.remove(&channel_id);
        self.sent.remove(&channel_id);
    }
}

/// The composer's own typing announcements (Text chat spec §6.2 "Typing"), the original's
/// `RollingTypingSender` with `planTypingSend`
/// (`fork:fluxer_app/src/features/typing/rolling/TypingSendThrottle.ts`): the first
/// announcement goes out [`TYPING_SEND_DELAY`] after typing starts, then at most one per
/// [`TYPING_THROTTLE`] (counted from when it was planned, as the original's `prevSend`), and at
/// once when the last one is [`TYPING_IDLE_SEND`] old.
///
/// The store has no clock, so the ages are timers: `window` ends the throttle
/// ([`TYPING_THROTTLE`] after the plan), then `idle` reaches [`TYPING_IDLE_SEND`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RollingTyping {
    slot: Option<TypingSlot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TypingSlot {
    channel_id: Snowflake,
    /// The delayed announcement, until it fires.
    send: Option<TimerId>,
    phase: TypingPhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TypingPhase {
    /// Less than [`TYPING_THROTTLE`] since the plan: keystrokes are throttled.
    Throttled(TimerId),
    /// Past the throttle, less than [`TYPING_IDLE_SEND`]: the next keystroke waits
    /// [`TYPING_SEND_DELAY`].
    Recent(TimerId),
    /// [`TYPING_IDLE_SEND`] or more: the next keystroke announces at once.
    Idle,
}

impl RollingTyping {
    /// A keystroke that should announce typing in `channel_id` (the composer decided:
    /// non-blank text that changed, not a command, not while editing).
    pub(crate) fn start(&mut self, channel_id: Snowflake, effects: &mut Effects<'_>) {
        let delay = match &self.slot {
            Some(slot) if slot.channel_id == channel_id => match slot.phase {
                _ if slot.send.is_some() => return,
                TypingPhase::Throttled(_) => return,
                TypingPhase::Recent(_) => Some(TYPING_SEND_DELAY),
                TypingPhase::Idle => None,
            },
            // Another channel's slot is dropped (`dropSlot: true`).
            _ => Some(TYPING_SEND_DELAY),
        };
        let send = match delay {
            Some(delay) => Some(effects.schedule(delay)),
            None => {
                effects.api(ApiRequest::Typing { channel_id });
                None
            }
        };
        let window = effects.schedule(TYPING_THROTTLE);
        self.slot = Some(TypingSlot {
            channel_id,
            send,
            phase: TypingPhase::Throttled(window),
        });
    }

    /// The composer of `channel_id` was emptied: a scheduled announcement is cancelled.
    pub(crate) fn stop(&mut self, channel_id: Snowflake) {
        if self
            .slot
            .as_ref()
            .is_some_and(|slot| slot.channel_id == channel_id && slot.send.is_some())
        {
            self.slot = None;
        }
    }

    /// The user sent a message: the next keystroke starts over.
    pub(crate) fn sent(&mut self) {
        self.slot = None;
    }

    /// A timer fired; `true` when it was one of these.
    pub(crate) fn on_timer(&mut self, timer: TimerId, effects: &mut Effects<'_>) -> bool {
        let Some(slot) = &mut self.slot else {
            return false;
        };
        if slot.send == Some(timer) {
            slot.send = None;
            effects.api(ApiRequest::Typing {
                channel_id: slot.channel_id,
            });
            return true;
        }
        match slot.phase {
            TypingPhase::Throttled(window) if window == timer => {
                let rest = TYPING_IDLE_SEND.saturating_sub(TYPING_THROTTLE);
                slot.phase = TypingPhase::Recent(effects.schedule(rest));
                true
            }
            TypingPhase::Recent(idle) if idle == timer => {
                slot.phase = TypingPhase::Idle;
                true
            }
            _ => false,
        }
    }
}

/// The users typing in `channel` (never the logged-in user), ordered by id.
#[must_use]
pub fn typing_users(app: &App, channel: Snowflake) -> Vec<Snowflake> {
    let mut users: Vec<Snowflake> = app
        .typing
        .by_channel
        .get(&channel)
        .map(|users| users.keys().copied().collect())
        .unwrap_or_default();
    users.sort_unstable();
    users
}
