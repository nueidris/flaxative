//! When the overlay is shown (Overlay spec §7, with the capture rule of §11): [`wanted`], a
//! pure rule table over the store.
//!
//! In every "When" mode, while a game is detected and the back end tells which process owns
//! the window in front, the panel shows only while that is the game's
//! ([`HiddenBecause::GameNotInFront`], #1553).
//!
//! The preview (§9) is not decided here: it is the presenter's, for ten seconds, whatever
//! the verdict says but [`HiddenBecause::NoBackend`]. "Shown" can still show nothing: an
//! empty frame unmaps the window.

use fluxer_proto::status::{VoiceStatusConnectionState, VoiceStatusPayload};

use crate::app::App;
use crate::games;
use crate::selectors::voice_status::voice_status;
use crate::voice::stream::GoLive;
use crate::voice::{SourceChoice, SourceKind};

use super::ports::CaptureExclusion;
use super::settings::ShowWhen;

/// Whether the overlay is wanted on screen, and if not, why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Verdict {
    Shown,
    Hidden(HiddenBecause),
}

impl Verdict {
    /// Whether the overlay is wanted.
    #[must_use]
    pub const fn is_shown(self) -> bool {
        matches!(self, Self::Shown)
    }
}

/// Why the overlay is hidden: the rows of spec §7, in the order they are checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HiddenBecause {
    /// "Show a voice overlay over games" is off (or the settings are not loaded yet).
    Disabled,
    /// No back end is ready; the settings say why. The only reason the preview obeys.
    NoBackend,
    /// Not in a call: no channel, disconnected, or still connecting for the first time.
    NotInCall,
    /// "Toggle voice overlay" hid it, until pressed again or the next call is joined.
    Toggled,
    /// The session is locked.
    Locked,
    /// "Only while Flaxative is not focused", and Flaxative's window is shown and focused.
    Focused,
    /// This client shares a screen, the back end cannot keep the window out of captures, and
    /// "Show in screen captures" is off (§11).
    SharingScreen,
    /// "Only while a game is running", game detection is on, and no game is running (Game
    /// activity spec §11). Appended; checked just before [`Focused`](Self::Focused).
    NoGame,
    /// Streaming privacy is on (Settings spec §11). Appended; checked just after
    /// [`NoBackend`](Self::NoBackend).
    Streaming,
    /// A game is detected, the back end tells which process owns the window in front, and
    /// it is not one of the game's: the panel shows only over the game (#1553), whatever
    /// "When" says. Appended; checked just after [`Focused`](Self::Focused).
    GameNotInFront,
}

impl HiddenBecause {
    /// The reason in a few words, for the log (no name, no game).
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Disabled => "off",
            Self::NoBackend => "no back end",
            Self::NotInCall => "not in call",
            Self::Toggled => "hidden by the toggle shortcut",
            Self::Locked => "locked",
            Self::Focused => crate::product_text!("", " focused"),
            Self::SharingScreen => "sharing the screen",
            Self::NoGame => "no game running",
            Self::Streaming => "streaming privacy",
            Self::GameNotInFront => "the game is not in front",
        }
    }
}

/// Spec §7's table over the store.
#[must_use]
pub fn wanted(app: &App) -> Verdict {
    wanted_with(app, voice_status(app).as_ref())
}

/// [`wanted`], with the status snapshot already made.
pub(crate) fn wanted_with(app: &App, status: Option<&VoiceStatusPayload>) -> Verdict {
    match hidden_because(app, status) {
        Some(because) => Verdict::Hidden(because),
        None => Verdict::Shown,
    }
}

fn hidden_because(app: &App, status: Option<&VoiceStatusPayload>) -> Option<HiddenBecause> {
    let Some(settings) = app
        .machine
        .settings
        .as_ref()
        .map(|settings| &*settings.overlay)
        .filter(|settings| settings.enabled)
    else {
        return Some(HiddenBecause::Disabled);
    };
    let exclusion = match &app.machine.overlay.availability {
        super::OverlayAvailability::Ready { exclusion, .. } => *exclusion,
        _ => return Some(HiddenBecause::NoBackend),
    };
    if crate::settings::streamer::active(app) {
        return Some(HiddenBecause::Streaming);
    }
    if !in_call(status) {
        return Some(HiddenBecause::NotInCall);
    }
    if app.machine.overlay.hidden {
        return Some(HiddenBecause::Toggled);
    }
    if app.machine.overlay.locked {
        return Some(HiddenBecause::Locked);
    }
    // "Only while a game is running" (Game activity spec §11): hidden unless a game is
    // detected — hidden-from-activity ones count, this is local — then as `Unfocused`. With
    // detection off it is `Unfocused`.
    if settings.show_when == ShowWhen::GameRunning
        && games::detecting(
            app.machine
                .settings
                .as_ref()
                .map(|settings| &*settings.games),
        )
        && games::rules::current(app).is_none()
    {
        return Some(HiddenBecause::NoGame);
    }
    if matches!(
        settings.show_when,
        ShowWhen::Unfocused | ShowWhen::GameRunning
    ) && app.machine.ui.window_focused
        && app.machine.shell.window.shown()
    {
        return Some(HiddenBecause::Focused);
    }
    // Only over the game (#1553), in every "When" mode: with no game detected, or the
    // window in front not known, as before.
    if let Some(front) = app.machine.overlay.front_pid
        && let Some(game) = games::rules::current(app)
        && !game.game.pids.contains(&front)
    {
        return Some(HiddenBecause::GameNotInFront);
    }
    if !settings.in_captures
        && exclusion != CaptureExclusion::Excluded
        && own_share_kind(app).is_some_and(|kind| kind != SourceKind::Window)
    {
        return Some(HiddenBecause::SharingScreen);
    }
    None
}

/// In a call: the snapshot names a channel and the connection is up or being restored.
fn in_call(status: Option<&VoiceStatusPayload>) -> bool {
    status.is_some_and(|status| {
        status.channel.is_some()
            && matches!(
                status.connection_state,
                VoiceStatusConnectionState::Connected | VoiceStatusConnectionState::Reconnecting
            )
    })
}

/// What this client's own share captures, from the moment its capture is asked to start
/// (the first frames may contain the overlay) to its stop. The system picker does not say
/// whether a monitor or a window was chosen, and a source the list no longer names is not
/// known: both count as a screen.
fn own_share_kind(app: &App) -> Option<SourceKind> {
    let source = match &app.voice.streams.outgoing {
        GoLive::Starting { source, .. } | GoLive::Live { source, .. } => source,
        GoLive::Picking { switch: true } => match app.voice.running_share()? {
            GoLive::Starting { source, .. } | GoLive::Live { source, .. } => source,
            _ => return None,
        },
        _ => return None,
    };
    Some(match source {
        // A capture device's picture comes from the device, never from this desktop, so
        // the overlay cannot be in it (Capture card plan, #183).
        SourceChoice::Device(_) => return None,
        SourceChoice::SystemPicker => SourceKind::SystemPicker,
        SourceChoice::Source(id) => app
            .voice
            .streams
            .capture_sources
            .as_ref()
            .and_then(|sources| sources.sources.iter().find(|source| &source.id == id))
            .map_or(SourceKind::Screen, |source| source.kind),
    })
}
