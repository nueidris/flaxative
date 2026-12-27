//! What crosses the overlay's boundary (Overlay spec §5.1, §5.2, §6.4): the user's actions
//! ([`OverlayAction`], in [`UserAction::Overlay`](crate::UserAction::Overlay)), what the
//! runtime reports ([`OverlayEvent`], in [`CoreEvent::Overlay`](crate::CoreEvent::Overlay)) and
//! what the store asks of it ([`OverlayCommand`], in [`Effect::Overlay`](crate::Effect::Overlay)).
//!
//! The availability types live here, not in `flaxative-platform`, because the store keeps them
//! (`app.machine.overlay.availability`) and the settings page shows them; `flaxative-platform::overlay`
//! uses these.

use super::settings::OverlaySettingChange;

/// What the user does with the overlay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayAction {
    /// A control of Settings → Voice & video → Overlay changed.
    Set(OverlaySettingChange),
    /// "Toggle voice overlay": hides the panel until it is pressed again or the next call is
    /// joined. Does nothing while the overlay is disabled.
    ToggleHidden,
    /// "Show a preview": ten seconds of the panel with sample rows (spec §9).
    Preview,
}

/// What the overlay runtime reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayEvent {
    /// Whether a back end can show the overlay, and which; or why not.
    Availability(OverlayAvailability),
    /// The outputs the back end knows, for the "Display" list. Replaces the last list.
    Outputs(Vec<OverlayOutput>),
    /// The process that owns the window in front (the active or foreground window), where
    /// the back end can tell (X11, Windows); `None` when it cannot, or no longer can (#1553).
    /// Appended.
    FrontWindow(Option<u32>),
}

/// What the store asks of the overlay runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverlayCommand {
    /// Show the panel with sample rows for ten seconds, in the chosen corner (spec §9).
    Preview,
}

/// Whether the overlay can be shown on this desktop (spec §6.4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OverlayAvailability {
    /// The runtime has not looked yet.
    #[default]
    Unknown,
    /// A back end is ready.
    Ready {
        backend: OverlayBackend,
        /// The settings say "Experimental on GNOME" (the X11 back end through XWayland).
        experimental: bool,
        /// Whether the back end can keep the window out of screen captures (spec §11).
        exclusion: CaptureExclusion,
    },
    /// No back end on this desktop, for this reason.
    Unavailable(Unavailable),
    /// The back end failed (an error or a panic of the overlay's thread); the overlay stays
    /// off until the setting is switched off and on (spec §5.4). The reason has no name,
    /// avatar or pixel in it.
    Failed(String),
}

impl OverlayAvailability {
    /// Whether a back end is ready.
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

/// The window technique that shows the overlay (spec §6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverlayBackend {
    /// `zwlr_layer_shell_v1` on Wayland (§6.1).
    LayerShell,
    /// An override-redirect window on X11, or through XWayland (§6.2).
    X11,
    /// A layered window on Windows (§6.3).
    Windows,
    /// The fake surface of `--devserver` and the tests.
    Fake,
}

/// Whether the window is kept out of screen captures when asked (spec §5.2, §11).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureExclusion {
    /// The OS leaves the window out of captures (Windows 10 2004 or later).
    Excluded,
    /// The OS cannot: the client hides the overlay while it shares a screen.
    NotSupported,
    /// Not known yet (not checked on a real machine): treated as [`Self::NotSupported`].
    Unknown,
}

/// Why no back end can show the overlay (spec §6.4). Append-only: a new reason goes at the
/// end of [`Unavailable::ALL`] with its [sentence](Unavailable::sentence).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unavailable {
    /// `FLUXER_OVERLAY_FORBID` is set (tests and CI never touch a real display).
    Forbidden,
    /// `--no-overlay` was given.
    Off,
    /// A gamescope session (Steam Deck Game Mode).
    GamescopeSession,
    /// GNOME on Wayland, when the XWayland fallback is not offered (spec §18 Q11).
    Gnome,
    /// Neither layer-shell nor an X display.
    NoDisplay,
}

impl Unavailable {
    /// Every reason (append-only).
    pub const ALL: [Self; 5] = [
        Self::Forbidden,
        Self::Off,
        Self::GamescopeSession,
        Self::Gnome,
        Self::NoDisplay,
    ];

    /// What the settings say (spec §6.4, §9).
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::Forbidden => crate::product_text!("The overlay is turned off for this run of ", "."),
            Self::Off => "The overlay is turned off by the --no-overlay option.",
            Self::GamescopeSession => {
                "The overlay does not work in a gamescope session (Steam Deck Game Mode) yet."
            }
            Self::Gnome => "The overlay is not available on GNOME.",
            Self::NoDisplay => "This desktop offers no way to show a window above a game.",
        }
    }
}

/// An output (a monitor) the back end reported (spec §5.2).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OverlayOutput {
    /// The output's name, as the "Display" setting stores it (`DP-1`, `HDMI-A-1`, a
    /// Windows device name).
    pub name: String,
    /// The output's rectangle on the desktop, in logical pixels.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
