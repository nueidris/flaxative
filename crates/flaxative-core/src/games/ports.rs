//! What crosses game activity's boundary (Game activity spec §7, §6.5, §13): the user's
//! actions ([`GamesAction`], in [`UserAction::Games`](crate::UserAction::Games)), what the
//! games runtime reports ([`GamesEvent`], in [`CoreEvent::Games`](crate::CoreEvent::Games))
//! and what the store asks of it ([`GamesCommand`], in [`Effect::Games`](crate::Effect::Games)).
//!
//! The types the store keeps live here, not in `flaxative-platform`: the runtime converts the
//! detector's own types into these. None of them names a game, an executable, a process id or
//! an app id in its `Debug` (spec §9.4).

use std::fmt;

use super::settings::{AddedGame, GameKey, GamesSettingChange};

/// Where a detected game comes from. Append-only: a new launcher goes at the end of
/// [`Source::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// A Steam app, named from its manifest.
    Steam,
    /// A game the user added by hand.
    Added,
}

impl Source {
    /// Every source (append-only).
    pub const ALL: [Self; 2] = [Self::Steam, Self::Added];

    /// The kind as logs and the settings name it ("steam", "added"); never the game.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::Added => "added",
        }
    }
}

/// A game one scan saw running. Its `Debug` prints the source and counts only.
#[derive(Clone, PartialEq, Eq)]
pub struct SeenGame {
    pub key: GameKey,
    /// The display name: the Steam manifest's, or the one the user typed.
    pub name: String,
    pub source: Source,
    /// The game's processes (for quick share's window and sound, spec §10).
    pub pids: Vec<u32>,
    /// When its oldest process started, in Unix milliseconds, when the system says.
    pub started_ms: Option<u64>,
}

impl fmt::Debug for SeenGame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeenGame")
            .field("source", &self.source)
            .field("pids", &self.pids.len())
            .field("started", &self.started_ms.is_some())
            .finish_non_exhaustive()
    }
}

/// A running program the user could add by hand (spec §7): built on demand when "Add a game"
/// opens, shown only there, never stored. Its `Debug` prints nothing of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The executable's file name, as the detector reads it.
    pub exe: String,
    /// When the program started, in Unix milliseconds, when the system says (the list is
    /// newest first).
    pub started_ms: Option<u64>,
}

impl fmt::Debug for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Candidate(..)")
    }
}

/// Why game detection is not available (spec §6.5). Append-only: a new reason goes at the
/// end of [`Reason::ALL`] with its [sentence](Reason::sentence).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reason {
    /// `FLUXER_GAMES_FORBID` is set (tests and CI never look at real processes).
    Forbidden,
    /// `--no-games` was given.
    Off,
    /// The client runs in a Flatpak or Snap sandbox and cannot see the host's processes.
    Sandboxed,
    /// `/proc` gives nothing.
    NoProc,
    /// No back end for this system.
    Unsupported,
    /// The detector failed (an error or a panic of its thread); nothing restarts until the
    /// switch is turned off and on.
    Failed,
}

impl Reason {
    /// Every reason (append-only).
    pub const ALL: [Self; 6] = [
        Self::Forbidden,
        Self::Off,
        Self::Sandboxed,
        Self::NoProc,
        Self::Unsupported,
        Self::Failed,
    ];

    /// What the settings say (spec §6.5, §9.2).
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::Forbidden => crate::product_text!("Game detection is turned off for this run of ", "."),
            Self::Off => "Game detection is turned off by the --no-games option.",
            Self::Sandboxed => {
                crate::product_text!("", " runs in a sandbox (Flatpak or Snap) and cannot see the programs you \
                 run.")
            }
            Self::NoProc => crate::product_text!("This system does not let ", " see the programs you run."),
            Self::Unsupported => "Game detection is not available on this system.",
            Self::Failed => {
                "Game detection stopped after an error. Turn it off and on again to retry."
            }
        }
    }
}

/// Whether games can be detected on this machine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GamesAvailability {
    /// The runtime has not reported yet (detection was never on in this run).
    #[default]
    Unknown,
    /// A detector is ready.
    Ready,
    /// None, for this reason.
    Unavailable(Reason),
}

/// What the user does with game activity (Settings → Privacy & safety → Game activity, the
/// own activity line's menu, the "Add a game" dialog, the notice).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GamesAction {
    /// A switch or "Stream with" changed.
    Set(GamesSettingChange),
    /// "Show as activity" off, or "Don't show <game>".
    Hide(GameKey),
    /// "Show as activity" on.
    Unhide(GameKey),
    /// "Add a game": the dialog's choice.
    Add(AddedGame),
    /// "Remove" on an added game.
    Remove(GameKey),
    /// "Add a game" opened its dialog: the candidates are asked for (only while detection is
    /// on).
    OpenAddDialog,
    /// The one-time notice was answered ("Set up" or "No thanks").
    DismissNotice,
    /// The "Add a game" dialog closed without adding: the candidates are dropped.
    CloseAddDialog,
}

/// What the games runtime reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GamesEvent {
    /// One scan: the games running at `at_ms` (store time, Unix milliseconds).
    Scan { at_ms: u64, games: Vec<SeenGame> },
    /// Whether a detector is ready, or why not.
    Availability(GamesAvailability),
    /// The answer to [`GamesCommand::ListCandidates`], newest first.
    Candidates(Vec<Candidate>),
}

/// What the store asks of the games runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GamesCommand {
    /// Scan (`true`, when "Detect the games I run" turns on or loads on) or stop and let go
    /// of everything (`false`).
    Watch(bool),
    /// The games added by hand, to match by executable name; sent before `Watch(true)` and
    /// whenever the list changes while detection is on.
    SetAdded(Vec<AddedGame>),
    /// Build the candidates list once for the "Add a game" dialog.
    ListCandidates,
}
